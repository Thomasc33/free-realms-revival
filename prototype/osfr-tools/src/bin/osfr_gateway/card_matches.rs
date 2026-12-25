//! Card matches between two players on this server: tells `osfr_tools::card_match` which windows are
//! open and who sits behind them, passes their commands on and sends the answers. Who a player is,
//! their name, decks, friends and ignores and whether the account is a child's all come from the
//! server, never from the window.
use super::{Server, card_listener::CardListener};
use osfr_tools::{
    card_game::{Lobby, StarterCard, collection_with},
    card_match::{Duelist, Matches, Rules},
    card_rules::{play::Duels, script::{self, Scripts}},
    card_service::{CASUAL_GROUP, CardWindow, account_id, random_bytes, starter_deck},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// (R) What all matches together may take of each [`SHARE_MS`]: the world's own tick is that long.
const WORK: Duration = Duration::from_millis(10);
const SHARE_MS: u64 = 50;

#[derive(Default)]
pub(super) struct CardMatches {
    matches: Matches,
    /// The window each player is known to have open.
    here: BTreeMap<i32, CardWindow>,
    /// When the running share of work began, and how much of it is used up.
    share_ms: u64,
    worked: Duration,
}

impl CardMatches {
    pub(super) fn new(lobby: &Lobby) -> Self {
        // Without rules every attempt to make a match is refused with a sentence that says so.
        let named = std::env::var_os(SCRIPTS).map(PathBuf::from);
        let rules = rules(named.as_deref().or(script::client_folder()));
        Self { matches: Matches::new(rules, lobby.matches, CASUAL_GROUP), ..Self::default() }
    }
}

/// The host's setting: a client's `tcg/data/archetypes`. The card rules are the client's own scripts,
/// which the server does not bring. Without it they are taken from the client `--client-locale` names.
const SCRIPTS: &str = "FREEREALMS_CARD_SCRIPTS";

fn rules(folder: Option<&Path>) -> Option<Arc<dyn Rules>> {
    let none = || std::io::Error::other(format!("no game client is known; {SCRIPTS} names its card scripts"));
    match folder.ok_or_else(none).and_then(Scripts::load) {
        Ok(scripts) => {
            println!("{}", json!({"event":"card_rules_loaded","cards":scripts.cards.len()}));
            Some(Arc::new(Duels::new(scripts)))
        }
        Err(error) => {
            println!("{}", json!({"event":"card_rules_unavailable","reason":error.to_string()}));
            None
        }
    }
}

impl Server {
    pub(super) fn poll_card_matches(&mut self, card: &mut CardListener, now_ms: u64) {
        let mut open = BTreeMap::new();
        for window in card.windows() {
            // A window whose session ended or opened another one no longer counts.
            // Its line would keep its place until it had been silent for long.
            if self.card_session(window).is_some() {
                open.insert(account_id(window.character), window);
            } else {
                card.close(window, "session_over");
            }
        }
        let known = std::mem::take(&mut card.matches.here);
        for (account, window) in known {
            if open.get(&account) == Some(&window) {
                card.matches.here.insert(account, window);
            } else {
                card.matches.matches.leave(now_ms, account);
            }
        }
        for (account, window) in open {
            if !card.matches.here.contains_key(&account)
                && let Some(player) = self.duelist(window, card.starter())
            {
                card.matches.here.insert(account, window);
                card.matches.matches.enter(now_ms, player);
            }
        }
        if now_ms.saturating_sub(card.matches.share_ms) >= SHARE_MS {
            (card.matches.share_ms, card.matches.worked) = (now_ms, Duration::ZERO);
        }
        let (began, before) = (Instant::now(), card.matches.worked);
        // At least one in each share, however slow this computer is. The rest waits for the next.
        while before + began.elapsed() < WORK
            && let Some((window, body)) = card.next_match_command()
        {
            let account = account_id(window.character);
            if card.matches.here.get(&account) != Some(&window) {
                continue;
            }
            // Fresh each time: decks, friends and ignores change while the window is open.
            let (Some(player), Ok(seed)) = (self.duelist(window, card.starter()), random_bytes())
            else {
                continue;
            };
            card.matches.matches.enter(now_ms, player);
            card.matches.matches.command(now_ms, account, &body, seed);
        }
        card.matches.worked = before + began.elapsed();
        card.matches.matches.tick(now_ms);
        let unwelcome = card.matches.matches.unwelcome();
        let (said, finished) = card.matches.matches.drain();
        for said in said {
            if let Some(window) = card.matches.here.get(&said.to).copied() {
                card.send(window, &said.body);
            }
        }
        for account in unwelcome {
            if let Some(window) = card.matches.here.get(&account).copied() {
                card.close(window, "too_many_refused_moves");
            }
        }
        for over in finished {
            println!(
                "{}",
                json!({
                    "event":"card_match_over","match":over.match_id,"players":over.players,
                    "winner":over.winner,"loss":over.loss.map(|loss| loss as i32),
                    "broken":over.broken
                })
            );
        }
    }

    /// The player behind a window, or `None` while the server does not know their character.
    fn duelist(&mut self, window: CardWindow, starter: &[StarterCard]) -> Option<Duelist> {
        let session = self.card_session(window)?;
        let underage = session.chat_permissions.is_underage();
        let game = session.gateway.gameplay()?;
        let owned = collection_with(starter, &game.earned_cards());
        let mut decks = game.built_decks();
        decks.retain(|deck| deck.storable(&owned));
        decks.push(starter_deck(starter));
        let social = self.world.social.profile(window.character)?;
        let accounts = |players: Vec<&u64>| players.into_iter().map(|guid| account_id(*guid)).collect();
        Some(Duelist {
            account: account_id(window.character),
            name: social.name.display(),
            underage,
            friends: accounts(social.friends.keys().collect()),
            ignores: accounts(social.ignored.keys().collect()),
            decks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scripts_are_found_in_the_client_the_locale_belongs_to() {
        let client = super::super::tests::test_support::Scratch::new("card-scripts");
        let folder = script::beside(&client.path().join("locale"));
        assert!(folder.starts_with(client.path()) && rules(Some(&folder)).is_none() && rules(None).is_none());
        std::fs::create_dir_all(&folder).unwrap();
        for file in script::FILES {
            // An index with no objects.
            std::fs::write(folder.join(file), if file.ends_with("ndex.dat") { &[0; 2][..] } else { &[] }).unwrap();
        }
        assert!(rules(Some(&folder)).is_some());
    }
}
