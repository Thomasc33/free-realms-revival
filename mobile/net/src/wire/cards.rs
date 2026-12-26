//! The card service behind Card Duelist: what the PC's separate card window asks of it, over the
//! app's own line to the solo server (`solo::card_line`). It knows the player's cards and decks and
//! pays for won duels; the duel itself is played here, as the PC's window plays it.
//!
//! The way in: a run of [`super::minigame::kind::CARD_GAME`] is offered, [`ticket_request`] is
//! answered with a ticket, and [`Service::connect`] logs in with it. A run cannot start before a
//! ticket was asked for. Layouts: `osfr_tools::card_service`.
use super::{Op, Reader, Writer, server::card_service as wire};
use std::{
    collections::BTreeMap,
    io::{ErrorKind, Read, Write},
    time::{Duration, Instant},
};

/// The answer to [`ticket_request`] is in this family, which the runs of all games share.
pub const TICKET: Op = Op::Family(39);
/// The deck everybody has. It cannot be changed or removed.
pub const STARTER: &str = "Starter Deck";
/// The server's bounds for a deck (`card_game.rs`).
pub const LEAST_CARDS: usize = 40;
pub const MOST_CARDS: usize = 200;
pub const MOST_COPIES: i32 = 3;
pub const MOST_DECKS: usize = 32;
pub const LONGEST_NAME: usize = 64;

/// The service forgets who is silent for two minutes.
const PING: Duration = Duration::from_secs(10);
/// (R) How long the login may take. The server answers in a few of its steps.
const PATIENCE: Duration = Duration::from_secs(10);
/// (R) The longest frame taken: a collection of ten thousand cards is a third of it.
const MAX_FRAME: usize = 1 << 20;
const MOST_ROWS: usize = 20_000;
/// Three of its words lead every frame of a client; the service reads none.
const ROUTING: [u32; 3] = [1_000_000_000, 0, 0];

/// Ask for a run's ticket. Asked again later in the run, it gives a new one for a new login.
pub fn ticket_request(run: i32) -> Vec<u8> {
    Writer::family(39).u8(37).i32(run).i32(-1).i32(-1).done()
}

/// The ticket of [`ticket_request`]'s answer (39/40).
pub fn ticket(message: &[u8]) -> Option<u64> {
    let mut r = Reader(message);
    if (r.u16()?, r.take(1)?[0]) != (39, 40) {
        return None;
    }
    r.skip(12)?;
    Some(u64::from(r.u32()?) | u64::from(r.u32()?) << 32)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Deck {
    pub name: String,
    /// One entry per copy.
    pub cards: Vec<i32>,
}

/// A pack for in-game coins; `name` is an id for `text`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pack {
    pub item: i32,
    pub name: i32,
    pub coins: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The lesson, which only the practice run counts.
    Practice = 1,
    /// Against the opponent the run is for.
    Challenge = 2,
    Skirmish = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// Logged in, and everything the player has is known.
    Ready,
    /// Cards that came since, after a win or a purchase.
    Won(BTreeMap<i32, i32>),
    /// The answer to [`Service::buy`].
    Bought(bool),
    /// The answer to [`Service::end`] with a win: the coins it paid, or `None` if it does not count.
    Settled(Option<u32>),
    /// The answer to [`Service::save`] and [`Service::remove`]: whether it is so in the player's save.
    /// [`Service::decks`] has what is.
    Kept(bool),
    /// The new deck is kept, but the one it was to replace could not be removed: both are there.
    Both,
    /// The line is gone, and why, for the player.
    Lost(String),
}

pub struct Service {
    line: Box<dyn Line>,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    account: Option<i32>,
    opened: Instant,
    pinged: Instant,
    ready: bool,
    lost: bool,
    /// The first deck is the starter deck.
    pub decks: Vec<Deck>,
    /// How many of each card the player has.
    pub cards: BTreeMap<i32, i32>,
    pub packs: Vec<Pack>,
    /// The opponent of a run that is for one, by its number in the game's card files.
    pub opponent: Option<i32>,
    /// Counts the duels, and names them in the records.
    started: i32,
    /// The deck that goes once the one that takes its place is kept.
    replaces: Option<String>,
    /// That one is being removed.
    replaced: bool,
}

trait Line: Read + Write + Send {}
impl<T: Read + Write + Send> Line for T {}

impl Service {
    /// Log in to the solo server of this app.
    pub fn connect(ticket: u64) -> Result<Self, String> {
        Ok(Self::over(Box::new(crate::solo::card_line()?), ticket))
    }

    fn over(line: Box<dyn Line>, ticket: u64) -> Self {
        let now = Instant::now();
        let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let mut service = Self {
            line,
            inbox: Vec::new(),
            outbox: Vec::new(),
            account: None,
            opened: now,
            pinged: now,
            ready: false,
            lost: false,
            decks: Vec::new(),
            cards: BTreeMap::new(),
            packs: Vec::new(),
            opponent: None,
            // It must differ between any two duels of a character, over restarts too.
            started: clock.map_or(1, |now| (now.as_secs() & 0x3FFF_FFFF) as i32),
            replaces: None,
            replaced: false,
        };
        let mut body = Vec::new();
        wire::put_headers(&mut body, wire::SEND_SESSION_ID, 8);
        wire::put_string(&mut body, "");
        wire::put_int(&mut body, 0);
        for text in ["", ""] {
            wire::put_string(&mut body, text);
        }
        wire::put_int(&mut body, 0);
        for text in ["phone", "en_US", "", "", &ticket.to_string(), ""] {
            wire::put_string(&mut body, text);
        }
        service.send(&body);
        service
    }

    /// Whether [`News::Ready`] has been and the line still holds.
    pub fn ready(&self) -> bool {
        self.ready && !self.lost
    }

    /// Say that a duel begins. A win pays only a minute of the server's time after this.
    pub fn begin(&mut self, kind: Kind) {
        self.started = self.started.wrapping_add(1).max(1);
        self.record(1, kind, 0);
    }

    /// Say how it ended; [`News::Settled`] answers a win. After a new login the server knows no duel
    /// of the one before, so a line that was lost in a duel never pays it.
    pub fn end(&mut self, kind: Kind, won: bool) {
        self.record(2, kind, if won { 1 } else { 2 });
    }

    fn record(&mut self, phase: i32, kind: Kind, result: i32) {
        let Some(account) = self.account else { return };
        let mut body = Vec::new();
        for value in [wire::RECORD_SINGLE_PLAYER_GAME, 1, wire::RECORD_SINGLE_PLAYER_GAME, 1, account] {
            wire::put_int(&mut body, value);
        }
        for value in [phase, kind as i32, result, 0, self.started] {
            wire::put_int(&mut body, value);
        }
        let name = self.opponent.filter(|_| kind == Kind::Challenge);
        wire::put_string(&mut body, &name.map_or("Skirmish".into(), |id| format!("MMOScenario_{id}")));
        self.send(&body);
    }

    /// Why a deck cannot be kept, for the player; the server refuses the same without a word here.
    pub fn check(&self, deck: &Deck, was: Option<&str>) -> Result<(), String> {
        let name = deck.name.trim();
        if name.is_empty() || name.len() > LONGEST_NAME || name.contains('\0') {
            return Err("Give the deck a shorter name.".into());
        }
        let taken = |other: &Deck| other.name == name && was != Some(name);
        if name == STARTER || self.decks.iter().any(taken) {
            return Err("Another deck has this name.".into());
        }
        // A new name needs a place too: the old deck goes only when the new one is safe.
        if was != Some(name) && self.decks.len() > MOST_DECKS {
            return Err(format!("You have {MOST_DECKS} decks. Remove one first."));
        }
        if deck.cards.len() < LEAST_CARDS {
            return Err(format!("A deck needs {LEAST_CARDS} cards. This one has {}.", deck.cards.len()));
        }
        if deck.cards.len() > MOST_CARDS {
            return Err(format!("A deck has at most {MOST_CARDS} cards."));
        }
        let mut used = BTreeMap::<i32, i32>::new();
        deck.cards.iter().for_each(|card| *used.entry(*card).or_default() += 1);
        let have = |card: &i32| self.cards.get(card).copied().unwrap_or(0).min(MOST_COPIES);
        if used.iter().any(|(card, used)| *used > have(card)) {
            return Err(format!("A deck has at most {MOST_COPIES} of a card, and no more than you own."));
        }
        Ok(())
    }

    /// Keep a deck, instead of the one called `was`. [`News::Kept`] answers.
    pub fn save(&mut self, mut deck: Deck, was: Option<&str>) -> Result<(), String> {
        self.check(&deck, was)?;
        deck.name = deck.name.trim().into();
        // The service knows a deck by its first name too, so a renamed one is made anew.
        self.replaces = was.filter(|was| *was != deck.name).map(str::to_owned);
        let mut inner = Vec::new();
        for value in [0, 90_002, 6, 90_002, 6] {
            wire::put_int(&mut inner, value);
        }
        for text in [&deck.name, "", &deck.name, ""] {
            wire::put_string(&mut inner, text);
        }
        wire::put_int(&mut inner, 0);
        wire::put_int(&mut inner, deck.cards.len() as i32);
        for card in &deck.cards {
            wire::put_int(&mut inner, *card);
            wire::put_int(&mut inner, 0);
        }
        for _ in 0..6 {
            wire::put_int(&mut inner, 0);
        }
        let mut body = Vec::new();
        wire::put_headers(&mut body, wire::ADD_ONLINE_DECK, 1);
        wire::put_int(&mut body, inner.len() as i32);
        body.extend(inner);
        wire::put_int(&mut body, 0);
        self.send(&body);
        Ok(())
    }

    /// [`News::Kept`] answers.
    pub fn remove(&mut self, name: &str) {
        if name == STARTER {
            return;
        }
        let mut body = Vec::new();
        wire::put_headers(&mut body, wire::DELETE_ONLINE_DECK, 1);
        wire::put_string(&mut body, name);
        self.send(&body);
    }

    /// Buy one of [`Self::packs`]; [`News::Bought`] answers, then [`News::Won`] with its cards.
    pub fn buy(&mut self, item: i32) {
        self.send(&wire::buy_pack(item));
    }

    fn send(&mut self, body: &[u8]) {
        self.outbox.extend((body.len() as u32 + 12).to_be_bytes());
        self.outbox.extend(ROUTING.iter().flat_map(|word| word.to_be_bytes()));
        self.outbox.extend(body);
    }

    /// Send and read what there is, without waiting. Call it every frame.
    pub fn poll(&mut self) -> Vec<News> {
        let mut news = Vec::new();
        if self.lost {
            return news;
        }
        if let Err(why) = self.serve(&mut news) {
            self.lost = true;
            news.push(News::Lost(why.into()));
        }
        news
    }

    fn serve(&mut self, news: &mut Vec<News>) -> Result<(), &'static str> {
        const GONE: &str = "The card game's server is gone.";
        const BROKEN: &str = "The card game's server said something that cannot be read.";
        let now = Instant::now();
        if self.account.is_some() && now - self.pinged > PING {
            self.pinged = now;
            let mut body = Vec::new();
            for value in [wire::PING, 1, 0] {
                wire::put_int(&mut body, value);
            }
            self.send(&body);
        }
        while !self.outbox.is_empty() {
            match self.line.write(&self.outbox) {
                Ok(0) => return Err(GONE),
                Ok(count) => drop(self.outbox.drain(..count)),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return Err(GONE),
            }
        }
        let mut chunk = [0; 4096];
        let mut open = true;
        while self.inbox.len() <= MAX_FRAME + 4 {
            match self.line.read(&mut chunk) {
                Ok(0) => {
                    open = false;
                    break;
                }
                Ok(count) => self.inbox.extend_from_slice(&chunk[..count]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return Err(GONE),
            }
        }
        while let Some(length) = self.inbox.first_chunk::<4>() {
            let length = u32::from_be_bytes(*length) as usize;
            if length > MAX_FRAME {
                return Err(BROKEN);
            }
            let Some(body) = self.inbox.get(4..4 + length) else { break };
            let body = body.to_vec();
            self.inbox.drain(..4 + length);
            if let Some(refused) = self.read(&body, news).ok_or(BROKEN)? {
                return Err(refused);
            }
        }
        if !open {
            return Err(GONE);
        }
        if !self.ready && now - self.opened > PATIENCE {
            return Err("The card game's server does not answer.");
        }
        Ok(())
    }

    /// `None` for what cannot be read, and a word for the player when the login was refused.
    fn read(&mut self, body: &[u8], news: &mut Vec<News>) -> Option<Option<&'static str>> {
        let class = wire::class_id(body).ok()?;
        let mut r = wire::Reader::new(body);
        match class {
            wire::LOGIN_RESULTS => {
                r.headers(class).ok()?;
                let (accepted, _, account) = (r.int().ok()? != 0, r.int().ok()?, r.int().ok()?);
                if !accepted {
                    return Some(Some("The card game did not let you in. Leave it and come again."));
                }
                self.account = Some(account);
            }
            wire::INITIATE_CHALLENGE => {
                for _ in 0..4 {
                    r.int().ok()?;
                    r.int().ok()?;
                }
                r.int().ok()?;
                r.int().ok()?;
                self.opponent = Some(r.int().ok()?);
            }
            wire::POPULATE_ONLINE_DECKS => {
                r.headers(class).ok()?;
                let count = amount(&mut r, MOST_DECKS + 1)?;
                self.decks = (0..count).map(|_| deck(&mut r)).collect::<Option<_>>()?;
            }
            wire::SYNC_START | wire::SYNC_START_INSTANCES => {
                let mut answer = Vec::new();
                wire::put_headers(&mut answer, wire::SYNC_UPDATE, 1);
                self.send(&answer);
            }
            wire::SYNC_SEND_INSTANCES => {
                r.headers(class).ok()?;
                r.int().ok()?;
                r.int().ok()?;
                let count = amount(&mut r, MOST_ROWS)?;
                let mut cards = BTreeMap::new();
                for _ in 0..count {
                    let mut row = [0; 5];
                    for value in &mut row {
                        *value = r.int().ok()?;
                    }
                    *cards.entry(row[2]).or_insert(0) += 1;
                }
                let before = std::mem::replace(&mut self.cards, cards);
                let more = |(card, count): (&i32, &i32)| {
                    let more = count - before.get(card).copied().unwrap_or(0);
                    (more > 0).then_some((*card, more))
                };
                let won: BTreeMap<_, _> = self.cards.iter().filter_map(more).collect();
                news.push(if std::mem::replace(&mut self.ready, true) { News::Won(won) } else { News::Ready });
                let mut answer = Vec::new();
                wire::put_headers(&mut answer, wire::SYNC_UPDATE, 1);
                self.send(&answer);
            }
            wire::PACK_OFFERS => {
                r.headers(class).ok()?;
                let count = amount(&mut r, 256)?;
                let pack = |_| Some(Pack { item: r.int().ok()?, name: r.int().ok()?, coins: r.int().ok()? });
                self.packs = (0..count).map(pack).collect::<Option<_>>()?;
            }
            wire::BUY_PACK => {
                r.headers(class).ok()?;
                news.push(News::Bought(r.int().ok()? != 0));
            }
            wire::DUEL_SETTLED => {
                r.headers(class).ok()?;
                let (started, coins) = (r.int().ok()?, r.int().ok()?);
                if started == self.started {
                    news.push(News::Settled(u32::try_from(coins).ok()));
                }
            }
            wire::DECKS_KEPT => {
                r.headers(class).ok()?;
                let kept = r.int().ok()? != 0;
                match self.replaces.take().filter(|_| kept) {
                    Some(was) => {
                        self.remove(&was);
                        self.replaced = true;
                    }
                    None => {
                        let replaced = std::mem::take(&mut self.replaced);
                        news.push(if replaced && !kept { News::Both } else { News::Kept(kept) });
                    }
                }
            }
            // The lobby of the PC's window, and the echo of a ping.
            _ => {}
        }
        Some(None)
    }
}

fn amount(r: &mut wire::Reader, most: usize) -> Option<usize> {
    usize::try_from(r.int().ok()?).ok().filter(|count| *count <= most)
}

fn deck(r: &mut wire::Reader) -> Option<Deck> {
    for _ in 0..5 {
        r.int().ok()?;
    }
    r.string().ok()?;
    r.string().ok()?;
    let name = r.string().ok()?;
    r.string().ok()?;
    r.int().ok()?;
    let count = amount(r, MOST_CARDS)?;
    let mut cards = Vec::new();
    for _ in 0..count {
        cards.push(r.int().ok()?);
        r.int().ok()?;
    }
    for _ in 0..6 {
        r.int().ok()?;
    }
    Some(Deck { name, cards })
}

#[cfg(test)]
mod tests {
    use super::{super::server::card_game::{BuiltDeck, StarterCard}, *};
    use std::{io, sync::mpsc};

    /// The other end is the test.
    struct Wire(mpsc::Receiver<Vec<u8>>, mpsc::Sender<Vec<u8>>);

    impl Read for Wire {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let bytes = self.0.try_recv().map_err(|_| ErrorKind::WouldBlock)?;
            buffer[..bytes.len()].copy_from_slice(&bytes);
            Ok(bytes.len())
        }
    }

    impl Write for Wire {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.1.send(bytes.to_vec()).map_err(|_| ErrorKind::BrokenPipe)?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn service() -> (Service, mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>) {
        let ((to_app, inbox), (outbox, from_app)) = (mpsc::channel(), mpsc::channel());
        (Service::over(Box::new(Wire(inbox, outbox)), 77), to_app, from_app)
    }

    fn tell(service: &mut Service, line: &mpsc::Sender<Vec<u8>>, body: Vec<u8>) -> Vec<News> {
        // Cut in two, as a line may.
        let frame = wire::server_frame(&body);
        for part in frame.chunks(frame.len().min(4096).div_ceil(2)) {
            line.send(part.to_vec()).unwrap();
        }
        service.poll()
    }

    fn sent(line: &mpsc::Receiver<Vec<u8>>) -> Vec<Vec<u8>> {
        let mut bytes: Vec<u8> = line.try_iter().flatten().collect();
        let mut bodies = Vec::new();
        while let Some((used, frame)) = wire::client_frame(&bytes).unwrap() {
            bodies.push(frame.body.to_vec());
            bytes.drain(..used);
        }
        bodies
    }

    #[test]
    fn the_ticket_is_read_and_the_service_reads_what_is_sent() {
        let mut message = vec![39, 0, 40];
        message.extend([0; 12]);
        message.extend([1, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(ticket(&message), Some(1 | 2 << 32));
        assert_eq!(ticket(&message[..20]), None);

        let (mut service, line, from_app) = service();
        assert!(service.poll().is_empty());
        let login = wire::SessionLogin::decode(&sent(&from_app)[0]).unwrap();
        assert_eq!((login.version, login.ticket.as_str()), (8, "77"));
        let cards: Vec<_> = (1..=20).map(|archetype_id| StarterCard { archetype_id, copies: 3 }).collect();
        let built = BuiltDeck { id: "x".into(), name: "Mine".into(), cards: (1..=20).flat_map(|c| [c, c]).collect() };
        assert!(tell(&mut service, &line, wire::login_results(true, 0, 9, "")).is_empty());
        tell(&mut service, &line, wire::initiate_challenge(9, 6));
        tell(&mut service, &line, wire::online_decks(&cards, &[built.clone()]));
        tell(&mut service, &line, wire::pack_offers(&[(55340, 150025, 250)]));
        tell(&mut service, &line, wire::sync_start(9, &cards));
        assert_eq!(tell(&mut service, &line, wire::sync_send_instances(&cards)), [News::Ready]);
        assert_eq!((service.opponent, service.cards[&7], service.packs[0].coins), (Some(6), 3, 250));
        assert_eq!((service.decks[0].name.as_str(), service.decks[1].cards.len()), (STARTER, 40));
        let more = [cards.clone(), vec![StarterCard { archetype_id: 99, copies: 1 }]].concat();
        let news = tell(&mut service, &line, wire::sync_send_instances(&more));
        assert_eq!(news, [News::Won(BTreeMap::from([(99, 1)]))]);

        // What goes back is read by the server's own readers.
        service.poll();
        sent(&from_app);
        service.begin(Kind::Challenge);
        service.end(Kind::Challenge, true);
        let mut deck = Deck { name: " New ".into(), cards: built.cards.clone() };
        service.save(deck.clone(), Some("Mine")).unwrap();
        service.buy(55340);
        service.poll();
        let bodies = sent(&from_app);
        // The old deck goes only when the new one is kept, and never after a save that failed.
        assert_eq!(tell(&mut service, &line, wire::decks_kept(true)), []);
        service.poll();
        assert_eq!(wire::delete_online_deck(&sent(&from_app)[0]).unwrap(), "Mine");
        let both = [built.clone(), BuiltDeck { name: "New".into(), ..built.clone() }];
        tell(&mut service, &line, wire::online_decks(&cards, &both[1..]));
        assert_eq!(tell(&mut service, &line, wire::decks_kept(true)), [News::Kept(true)]);
        assert_eq!(service.decks[1].name, "New");
        let newer = Deck { name: "Newer".into(), ..deck.clone() };
        service.save(newer.clone(), Some("New")).unwrap();
        assert_eq!(tell(&mut service, &line, wire::decks_kept(false)), [News::Kept(false)]);
        service.poll();
        let bodies_after = sent(&from_app);
        assert!(bodies_after.len() == 1 && wire::add_online_deck(&bodies_after[0]).is_ok(), "nothing is removed");
        // The second half of a rename fails: that is not the same as nothing saved.
        service.save(newer, Some("New")).unwrap();
        assert_eq!(tell(&mut service, &line, wire::decks_kept(true)), []);
        assert_eq!(tell(&mut service, &line, wire::decks_kept(false)), [News::Both]);
        service.remove("New");
        assert_eq!(tell(&mut service, &line, wire::decks_kept(false)), [News::Kept(false)]);
        let [start, end] = [0, 1].map(|at| wire::SinglePlayerRecord::decode(&bodies[at]).unwrap());
        assert_eq!((start.account, start.phase, start.scenario), (9, 1, Some(6)));
        assert_eq!((end.phase, end.result, end.started), (2, 1, start.started));
        for (paid, coins) in [(Some(25), Some(25)), (None, None)] {
            assert_eq!(tell(&mut service, &line, wire::duel_settled(start.started, paid)), [News::Settled(coins)]);
        }
        assert_eq!(tell(&mut service, &line, wire::duel_settled(start.started - 1, Some(25))), [], "another duel");
        let saved = wire::add_online_deck(&bodies[2]).unwrap();
        assert!(saved.name == "New" && saved.cards == deck.cards && saved.storable(&cards));
        assert_eq!(wire::buy_pack_request(&bodies[3]).unwrap(), 55340);
        deck.cards.truncate(39);
        assert!(service.save(deck.clone(), Some("New")).is_err(), "too small");
        deck.cards.extend([1, 1]);
        assert!(service.save(deck, Some("New")).is_err(), "four of a card");
    }

    #[test]
    fn broken_answers_end_the_line_with_a_word() {
        for body in [vec![0xFF; 40], wire::login_results(false, 1, 0, ""), {
            let mut body = Vec::new();
            wire::put_headers(&mut body, wire::POPULATE_ONLINE_DECKS, 1);
            wire::put_int(&mut body, i32::MAX);
            body
        }] {
            let (mut service, line, _from_app) = service();
            assert!(matches!(tell(&mut service, &line, body)[..], [News::Lost(_)]));
            assert!(service.poll().is_empty() && !service.ready());
        }
        let (mut service, line, _from_app) = service();
        line.send(vec![0xFF; 8]).unwrap();
        assert!(matches!(service.poll()[..], [News::Lost(_)]), "a frame of four gigabytes");
    }
}
