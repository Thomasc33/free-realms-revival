//! From the offer of a game to its end, for every minigame and battle: the start window with goals
//! and prizes, the goals and the Quit button while it runs, and the result with the prize wheel.
//!
//! Another feature draws none of these. It listens to the same packets with
//! `freerealms_net::wire::minigame::news` (`RUNS`, `GOALS` and the `BATTLE_…` ones in its `wants`) to
//! know when its game starts and ends: `News::Offer` tells the kind of game and its key, `Started`
//! that the player pressed Go and the server agreed, `Over` and `Removed` that it is done.
//!
//! Races and derbies have result windows of their own ([`own_result`]): their features show them and
//! send `minigame::close(&offer)` when the player closes them.
use crate::{
    feature::Game,
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    ui::{Edge, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::{
    text,
    wire::minigame::{self, Bundle, News, Offer, Prize, Score, kind},
};
use glam::Vec2;

pub const START: &str = "start";
pub const LEAVE: &str = "leave";
pub const RESULT: &str = "result";

/// (R) A battle's place can take this long to answer a Go.
const START_S: f32 = 12.0;
/// (R) The end of a run comes with its result; without it the result shows anyway.
const END_S: f32 = 3.0;
const SPIN_S: f32 = 3.5;
/// The height of a row of the goals over the world.
const GOAL: f32 = 16.0;

const FULL_STAR: Icon = Icon::Image(505);
const EMPTY_STAR: Icon = Icon::Image(504);
const CHECK: Icon = Icon::Image(300);
const RED: [f32; 4] = [1.0, 0.45, 0.4, 1.0];

/// Ids of `Global.Text`, by their names in `CodeStringMappings.txt`.
const GOALS: i32 = 16375;
const YOU_WIN: i32 = 401578;
const YOU_LOSE: i32 = 401577;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// The start window is open.
    Offered,
    /// Go was pressed, this many seconds ago.
    Asked(f32),
    Playing,
    /// The result came this many seconds ago; the server has yet to take the run away.
    Ending(f32),
    /// The result window is open.
    Result,
    /// The player left it, this many seconds ago. A battle ends with a result even so; it is not shown.
    Left(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Open,
    Met,
    Failed,
}

struct Goal {
    goal: minigame::Goal,
    count: u32,
    mark: Mark,
}

struct Over {
    won: bool,
    stars: i32,
    seconds: i32,
    score: i32,
    rows: Vec<Score>,
}

/// The prize wheel: a light runs over the prizes and stops on the one the server chose.
#[derive(Clone, Copy, PartialEq)]
enum Wheel {
    Still,
    Turning(f32),
    Stopped,
}

struct Run {
    offer: Offer,
    stage: Stage,
    goals: Vec<Goal>,
    over: Option<Over>,
    prize: Option<Bundle>,
    wheel: Wheel,
}

#[derive(Default)]
pub struct Lifecycle {
    run: Option<Run>,
}

/// Games whose features show the result themselves.
pub fn own_result(offer: &Offer) -> bool {
    !offer.results || matches!(offer.kind, kind::RACING | kind::DERBY)
}

/// What stands at the top from a Quit until the server has answered it.
pub fn leaving(ui: &mut Ui) {
    let place = ui.slot(Edge::Top, Vec2::new(300.0, 30.0));
    ui.line(place, Face::Title, 18.0, WHITE, "Leaving the game...", 0.5);
}

/// A text of the game, or these words when it has none.
pub fn words(id: i32, instead: &str) -> String {
    if id > 0 { text(id) } else { None }.unwrap_or_else(|| instead.into())
}

impl Lifecycle {
    /// The key of the run that is going on.
    pub fn playing(&self) -> Option<i32> {
        self.run.as_ref().filter(|run| run.stage == Stage::Playing).map(|run| run.offer.key)
    }

    /// The number of the game that is going on, if a movie plays it.
    pub fn game(&self) -> Option<i32> {
        let run = self.run.as_ref().filter(|run| run.stage == Stage::Playing)?;
        (run.offer.battle.is_none() && !own_result(&run.offer)).then_some(run.offer.game)
    }

    /// Leave the run that is going on.
    pub fn give_up(&mut self, game: &mut Game) {
        game.close(LEAVE);
        if let Some(run) = &mut self.run {
            game.send(&minigame::quit(&run.offer));
            game.desk.given_up = Some(run.offer.key);
            // The server's answer takes it away; without one the player is free all the same.
            run.stage = Stage::Left(0.0);
        }
    }

    /// Whether goals of a run are to be seen, see [`Lifecycle::hud`].
    pub fn has_goals(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.stage == Stage::Playing && !run.goals.is_empty())
    }

    pub fn title(&self) -> String {
        self.run.as_ref().map_or_else(String::new, |run| words(run.offer.name, "Minigame"))
    }

    pub fn hear(&mut self, game: &mut Game, news: News) {
        if let News::Offer(offer) = news {
            return self.offered(game, offer);
        }
        let Some(run) = &mut self.run else { return };
        let mine = |key: i32| key == run.offer.key;
        match news {
            News::Started(key) if mine(key) => {
                if matches!(run.stage, Stage::Offered | Stage::Asked(_)) {
                    run.stage = Stage::Playing;
                    game.close(START);
                }
            }
            News::Rewards(key, reward, prizes) if mine(key) => {
                (run.offer.reward, run.offer.prizes) = (reward, prizes);
            }
            News::GoalOpened { id, .. } => run.goal(id, |goal| (goal.count, goal.mark) = (0, Mark::Open)),
            News::GoalCounted { id, count } => run.goal(id, |goal| goal.count = count),
            News::GoalMet(id) => run.goal(id, |goal| goal.mark = Mark::Met),
            News::GoalFailed(id) => run.goal(id, |goal| goal.mark = Mark::Failed),
            News::Over { key, won, stars, seconds, score } if mine(key) => {
                run.over = Some(Over { won, stars, seconds, score, rows: Vec::new() });
                if !matches!(run.stage, Stage::Left(_)) {
                    run.stage = Stage::Ending(0.0);
                }
                game.close(LEAVE);
            }
            News::Scores(key, rows) if mine(key) => {
                if let Some(over) = &mut run.over {
                    over.rows = rows;
                }
            }
            News::Wheel(key, prize) if mine(key) => run.prize = Some(prize),
            News::Removed(key) if mine(key) => {
                game.send(&minigame::removed(key));
                self.ended(game);
            }
            News::BattleEnded if run.offer.battle.is_some() => self.ended(game),
            _ => {}
        }
    }

    fn offered(&mut self, game: &mut Game, offer: Offer) {
        // `features/games` draws the daily wheel. A run that was left must not close it.
        if offer.kind == kind::WHEEL {
            self.run.take_if(|run| matches!(run.stage, Stage::Left(_)));
            return;
        }
        // A battle tells its goals again when the player is in its place.
        if let Some(run) = self.run.as_mut().filter(|run| run.offer.key == offer.key && offer.running) {
            run.offer = offer;
            if matches!(run.stage, Stage::Offered | Stage::Asked(_)) {
                run.stage = Stage::Playing;
                game.close(START);
            }
            return;
        }
        for screen in [START, LEAVE, RESULT] {
            game.close(screen);
        }
        let goals = offer.goals.iter().map(|goal| Goal { goal: *goal, count: 0, mark: Mark::Open }).collect();
        let stage = if offer.running {
            Stage::Playing
        } else if offer.hidden {
            Stage::Asked(0.0)
        } else if offer.micro {
            game.send(&minigame::start(&offer, game.me()));
            Stage::Asked(0.0)
        } else {
            game.open(START);
            Stage::Offered
        };
        self.run = Some(Run { offer, stage, goals, over: None, prize: None, wheel: Wheel::Still });
    }

    /// The server is done with the run: the result, if there is one to show.
    fn ended(&mut self, game: &mut Game) {
        game.close(START);
        game.close(LEAVE);
        match &mut self.run {
            Some(Run { stage: Stage::Left(_), over: Some(_), offer, .. }) => {
                minigame::close(offer).iter().for_each(|request| game.send(request));
                self.run = None;
            }
            Some(run) if run.over.is_some() && !own_result(&run.offer) => {
                run.stage = Stage::Result;
                game.open(RESULT);
            }
            _ => self.run = None,
        }
    }

    /// Another place. A battle has a place of its own, so its run goes on, and so does a result that
    /// was not read yet. An offer that was not taken is refused. Any other game is over when the player
    /// is taken out of it: the server does not always say so (a derby ends with 26/42 alone).
    pub fn moved(&mut self, game: &mut Game) {
        match &self.run {
            Some(Run { stage: Stage::Offered, offer, .. }) => {
                minigame::close(offer).iter().for_each(|request| game.send(request));
                self.run = None;
            }
            Some(Run { stage: Stage::Result, .. }) => game.open(RESULT),
            Some(Run { stage: Stage::Playing, offer, .. }) if offer.battle.is_none() => {
                game.close(LEAVE);
                self.run = None;
            }
            // Quit, and out of the battle's place.
            Some(Run { stage: Stage::Left(_), over: None, offer, .. }) if offer.battle.is_some() => self.run = None,
            _ => {}
        }
    }

    pub fn update(&mut self, game: &mut Game) {
        let Some(run) = &mut self.run else { return };
        match &mut run.stage {
            Stage::Asked(waited) => {
                *waited += game.dt;
                if *waited > START_S {
                    game.say("The game did not start.");
                    if run.offer.hidden || run.offer.micro {
                        minigame::close(&run.offer).iter().for_each(|request| game.send(request));
                        self.run = None;
                    } else {
                        run.stage = Stage::Offered;
                        game.open(START);
                    }
                }
            }
            Stage::Ending(waited) | Stage::Left(waited) => {
                *waited += game.dt;
                if *waited > END_S {
                    let left = matches!(run.stage, Stage::Left(_));
                    if left && run.over.is_none() && run.offer.battle.is_some() {
                        // Still in the battle's place: the player needs the button again.
                        run.stage = Stage::Playing;
                        game.say("The server did not answer. Press Quit again.");
                    } else {
                        run.unanswered().iter().for_each(|request| game.send(request));
                        self.ended(game);
                    }
                }
            }
            _ => {}
        }
        if let Some(Run { wheel, offer, .. }) = &mut self.run
            && let Wheel::Turning(since) = wheel
        {
            *since += game.dt;
            if *since >= SPIN_S {
                *wheel = Wheel::Stopped;
                game.send(&minigame::wheel_stopped(offer.key));
            }
        }
    }

    /// Goals and Quit over the world, for the games that are played in it.
    pub fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        const WIDE: f32 = 210.0;
        if self.run.as_ref().is_some_and(|run| matches!(run.stage, Stage::Left(_)) && !own_result(&run.offer)) {
            leaving(ui);
        }
        let Some(run) = self.run.as_ref().filter(|run| run.stage == Stage::Playing) else { return };
        let quit = ui.slot(Edge::TopRight, Vec2::new(64.0, ROW));
        if ui.button(quit, "Quit") {
            game.open(LEAVE);
        }
        if !run.goals.is_empty() {
            /// Above the bottom, the buttons of a fight.
            const BUTTONS: f32 = 186.0;
            let room = ui.under_corner() - BUTTONS - 12.0;
            let most = ((room / GOAL) as usize).clamp(3, 10);
            // What is still to be done comes first, where there is no room for all.
            let mut goals: Vec<_> = run.goals.iter().collect();
            goals.sort_by_key(|goal| goal.mark != Mark::Open);
            let rows: Vec<_> = goals.iter().map(|goal| goal.rows(ui, WIDE - 12.0, 12.0)).collect();
            // The last row then tells how many are left out.
            let short = rows.iter().sum::<usize>() > most;
            let mut used = usize::from(short);
            let shown = rows.iter().take_while(|&&rows| used + rows <= most && { used += rows; true }).count();
            let place = ui.slot(Edge::Right, Vec2::new(WIDE, used as f32 * GOAL + 12.0));
            ui.hud.rounded(place, 8.0, [0.04, 0.08, 0.15, 0.55]);
            let mut rest = place.shrink(6.0);
            for (goal, rows) in goals.iter().zip(&rows).take(shown) {
                goal.draw(ui, rest.top(*rows as f32 * GOAL), 12.0, GOAL);
            }
            if short {
                ui.line(rest.top(GOAL), Face::Body, 12.0, FAINT, &format!("+{} more", goals.len() - shown), 1.0);
            }
        }
    }

    /// The goals beside a movie, down a column.
    pub fn goals(&self, ui: &mut Ui, side: &mut Rect) {
        for goal in self.run.iter().flat_map(|run| &run.goals) {
            let high = goal.rows(ui, side.size().x, 12.0) as f32 * GOAL;
            // The start window had them all.
            if high > side.size().y {
                break;
            }
            goal.draw(ui, side.top(high), 12.0, GOAL);
        }
    }

    /// Whether the goals that count are met: some games go on until their clock runs out.
    pub fn met(&self) -> bool {
        // A harvest is won with the second goal's bin full as well.
        let needed = |goal: &&Goal| goal.goal.category == 1 || goal.goal.category == 2 && goal.goal.total > 1;
        let mut asked = self.run.iter().flat_map(|run| &run.goals).filter(needed).peekable();
        let met = |goal: &Goal| goal.mark == Mark::Met || (goal.goal.total > 1 && goal.count >= goal.goal.total);
        asked.peek().is_some() && asked.all(met)
    }

    pub fn screen(&mut self, game: &mut Game, screen: &str, ui: &mut Ui) {
        let Some(run) = &mut self.run else { return game.close(screen) };
        match screen {
            START => run.start(game, ui),
            RESULT => run.result(game, ui),
            _ => {
                let mut body = ui.window("Quit the game?", Vec2::new(420.0, 220.0));
                let mut row = body.bottom(ROW);
                // The server gives each fish as it is caught; elsewhere the reward comes with the end.
                let words = match run.offer.kind {
                    kind::FISHING => "The fish you have caught are yours to keep.",
                    _ => "If this round is not over yet, what you have done in it will be lost.",
                };
                ui.paragraph(body, WHITE, words);
                let half = (row.size().x - GAP) * 0.5;
                if ui.button(row.left(half), "Keep playing") {
                    game.close(LEAVE);
                }
                row.left(GAP);
                if ui.button(row, "Quit now") {
                    self.give_up(game);
                }
            }
        }
    }

    pub fn closed(&mut self, game: &mut Game, screen: &str) {
        let Some(run) = self.run.as_ref().filter(|_| !game.is_open(screen)) else { return };
        if matches!((screen, run.stage), (START, Stage::Offered) | (RESULT, Stage::Result)) {
            if let Wheel::Turning(_) = run.wheel {
                game.send(&minigame::wheel_stopped(run.offer.key));
            }
            minigame::close(&run.offer).iter().for_each(|request| game.send(request));
            self.run = None;
        }
    }
}

impl Goal {
    fn count(&self) -> Option<String> {
        (self.goal.total > 1).then(|| format!("{} / {}", self.count.min(self.goal.total), self.goal.total))
    }

    /// Its name in lines beside the mark and the count.
    fn lines(&self, ui: &Ui, wide: f32, em: f32) -> Vec<String> {
        let count = self.count().map_or(0.0, |count| ui.hud.width(Face::Bold, em, &count) + 8.0);
        ui.hud.wrap(Face::Body, em, &words(self.goal.name, "A goal"), wide - em * 2.0 - count)
    }

    fn rows(&self, ui: &Ui, wide: f32, em: f32) -> usize {
        self.lines(ui, wide, em).len().max(1)
    }

    /// In as many rows of `high` as [`Self::rows`] says.
    fn draw(&self, ui: &mut Ui, mut place: Rect, em: f32, high: f32) {
        let lines = self.lines(ui, place.size().x, em);
        let mut row = place.top(high);
        let side = row.left(em * 1.5).shrink(1.0);
        match self.mark {
            Mark::Met => ui.icon(side, &CHECK),
            Mark::Failed => ui.line(side, Face::Bold, em, RED, "X", 0.5),
            Mark::Open => ui.line(side, Face::Bold, em, FAINT, "-", 0.5),
        }
        row.left(4.0);
        if let Some(count) = self.count() {
            let wide = ui.hud.width(Face::Bold, em, &count) + 4.0;
            ui.line(row.right(wide), Face::Bold, em, GOLD, &count, 1.0);
        }
        let color = if self.mark == Mark::Failed { FAINT } else { WHITE };
        let from = row.min.x;
        for line in lines {
            ui.line(row, Face::Body, em, color, &line, 0.0);
            row = place.top(high);
            row.min.x = from;
        }
    }
}

fn stars(ui: &mut Ui, mut row: Rect, count: i32) {
    for i in 0..5 {
        let side = row.size().y;
        let place = row.left(side);
        ui.icon(place, if i < count { &FULL_STAR } else { &EMPTY_STAR });
    }
}

fn head(ui: &mut Ui, body: &mut Rect, text: &str) {
    ui.line(body.top(22.0), Face::Bold, TEXT, GOLD, text, 0.0);
}

fn time(seconds: i32) -> String {
    let seconds = seconds.max(0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn pays(bundle: &Bundle) -> Option<String> {
    let coins = (bundle.coins > 0).then(|| format!("{} coins", bundle.coins));
    let stars = (bundle.stars > 0).then(|| format!("{} stars", bundle.stars));
    let parts: Vec<_> = coins.into_iter().chain(stars).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

impl Run {
    /// What to send when the server says nothing after a Quit. One that comes when the round has just
    /// ended is ignored, and the server keeps the run until it is closed as a result is. Not together
    /// with the Quit: it closes whatever the server has open then, also what the player started next.
    fn unanswered(&self) -> Vec<Vec<u8>> {
        let left = matches!(self.stage, Stage::Left(_)) && self.over.is_none() && self.offer.battle.is_none();
        if left { minigame::close(&self.offer) } else { Vec::new() }
    }

    fn goal(&mut self, id: u32, change: impl FnOnce(&mut Goal)) {
        if let Some(goal) = self.goals.iter_mut().find(|goal| goal.goal.id == id) {
            change(goal);
        }
    }

    fn start(&mut self, game: &mut Game, ui: &mut Ui) {
        let offer = &self.offer;
        let mut body = ui.window(&words(offer.name, "Minigame"), Vec2::new(680.0, 440.0));
        let mut foot = body.bottom(ROW);
        body.bottom(GAP);
        let asked = matches!(self.stage, Stage::Asked(_));
        let go = foot.right(180.0);
        if ui.button_if(!asked, go, if asked { "Starting..." } else { "Go!" }) {
            game.send(&minigame::start(offer, game.me()));
            self.stage = Stage::Asked(0.0);
        }
        if offer.difficulty > 0 {
            ui.line(foot.left(80.0), Face::Body, TEXT, FAINT, "Difficulty", 0.0);
            stars(ui, foot.shrink(10.0), offer.difficulty);
        }
        let mut left = body.left(body.size().x * 0.45);
        left.right(GAP);
        if offer.icon > 0 {
            // `MiniGameData.txt` names the picture itself, not a set.
            ui.icon(left.top((left.size().y * 0.5).min(150.0)), &Icon::Image(offer.icon));
            left.top(GAP);
        }
        let story = words(offer.description, "");
        let high = ui.measure(left.size().x - 8.0, &story);
        ui.scroll("movie.story", left, high, |ui, content| {
            ui.paragraph(content, WHITE, &story);
        });
        let wide = body.size().x - 8.0;
        // A battle has the same text for a goal's name and what it is about.
        let detail = |goal: &Goal| {
            let text = words(goal.goal.description, "");
            if goal.goal.description == goal.goal.name { String::new() } else { text }
        };
        let details: Vec<_> = self.goals.iter().map(|goal| (goal.rows(ui, wide, TEXT) as f32 * 22.0, detail(goal))).collect();
        let goals: f32 = details.iter().map(|(high, text)| high + ui.measure(wide - 28.0, text) + GAP).sum();
        let prizes = Prizes::new(&offer.prizes);
        let high = goals + 22.0 + prizes.high(wide) + 40.0;
        ui.scroll("movie.goals", body, high, |ui, mut content| {
            if !self.goals.is_empty() {
                head(ui, &mut content, &words(GOALS, "Goals"));
            }
            for (goal, (high, text)) in self.goals.iter().zip(&details) {
                goal.draw(ui, content.top(*high), TEXT, 22.0);
                let mut rest = content;
                rest.left(28.0);
                let used = ui.paragraph(rest, FAINT, text);
                content.top(used + GAP);
            }
            if let Some(reward) = pays(&offer.reward) {
                ui.line(content.top(20.0), Face::Body, TEXT, WHITE, &format!("Reward: {reward}"), 0.0);
            }
            if prizes.any() {
                head(ui, &mut content, "One of these for a win");
                prizes.draw(ui, content, None);
            }
        });
    }

    fn result(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(over) = &self.over else { return game.close(RESULT) };
        let (id, instead) = if over.won { (YOU_WIN, "You win!") } else { (YOU_LOSE, "You lose") };
        let mut body = ui.window(&words(id, instead), Vec2::new(680.0, 440.0));
        let foot = body.bottom(ROW);
        body.bottom(GAP);
        let mut prizes = Prizes::new(&self.offer.prizes);
        let wheel = self.prize.as_ref().filter(|_| over.won).and_then(|prize| prizes.place(prize));
        let mut left = if wheel.is_some() { body.left(body.size().x * 0.45) } else { body };
        left.right(GAP);
        ui.line(left.top(26.0), Face::Bold, 16.0, WHITE, &words(self.offer.name, "Minigame"), 0.0);
        // The server gives none for a battle, a mine or a craft.
        if over.won && over.stars > 0 {
            stars(ui, left.top(36.0), over.stars);
        }
        left.top(GAP);
        let mut rows: Vec<(String, String)> = over.rows.iter().map(score).collect();
        if rows.is_empty() {
            rows.push(("Score".into(), over.score.max(0).to_string()));
        }
        if over.seconds > 0 && !over.rows.iter().any(|row| row.kind == TIME) {
            rows.insert(0, ("Time".into(), time(over.seconds)));
        }
        let wide = left.size().x - 8.0;
        let goals: Vec<_> = self.goals.iter().map(|goal| goal.rows(ui, wide, TEXT) as f32 * 22.0).collect();
        let high = rows.len() as f32 * 24.0 + 22.0 + goals.iter().sum::<f32>();
        ui.scroll("movie.score", left, high, |ui, mut content| {
            for (name, value) in &rows {
                let row = content.top(24.0);
                ui.line(row, Face::Body, TEXT, WHITE, name, 0.0);
                ui.line(row, Face::Bold, TEXT, GOLD, value, 1.0);
            }
            if !self.goals.is_empty() {
                head(ui, &mut content, &words(GOALS, "Goals"));
            }
            for (goal, high) in self.goals.iter().zip(&goals) {
                goal.draw(ui, content.top(*high), TEXT, 22.0);
            }
        });
        let done = "Close";
        let Some(place) = wheel else {
            if ui.button(foot, done) {
                game.close(RESULT);
            }
            return;
        };
        let light = match self.wheel {
            Wheel::Still => None,
            // From fast to slow, some rounds and then the place it was to stop.
            Wheel::Turning(since) => {
                let left = 1.0 - (since / SPIN_S).clamp(0.0, 1.0);
                let steps = (left * left * 4.0 * prizes.0.len() as f32) as usize;
                Some((place + prizes.0.len() * 4 - steps) % prizes.0.len())
            }
            Wheel::Stopped => Some(place),
        };
        let mut said = body.top(24.0);
        match self.wheel {
            Wheel::Stopped => {
                let won = format!("You won: {}", prizes.0[place].1);
                ui.line(said, Face::Bold, TEXT, GOLD, &won, 0.0);
            }
            _ => head(ui, &mut said, "Spin for a prize"),
        }
        let high = prizes.high(body.size().x - 8.0);
        ui.scroll("movie.wheel", body, high, |ui, content| prizes.draw(ui, content, light));
        match self.wheel {
            Wheel::Still if ui.button(foot, "Spin!") => self.wheel = Wheel::Turning(0.0),
            Wheel::Turning(_) => {
                ui.button_if(false, foot, "...");
            }
            Wheel::Stopped if ui.button(foot, done) => game.close(RESULT),
            _ => {}
        }
    }
}

const TIME: i32 = 2;

/// A row of the result, as `CodeStringMappings.txt` names it.
fn score(row: &Score) -> (String, String) {
    let (id, instead) = match row.name.as_str() {
        "scoreEnemiesDefeated" => (117298, "Enemies defeated"),
        "scoreTimeBonus" => (9005, "Time bonus"),
        "scorePlayerKnockouts" => (117309, "Knockouts"),
        "scoreBonusObjectives" => (117302, "Bonus goals"),
        "scoreObjectives" => (GOALS, "Goals"),
        "scoreTotalScore" => (117296, "Total score"),
        other => (0, other),
    };
    let count = match row.kind {
        0 if row.count >= 0 => format!(" ({})", row.count),
        1 if row.count >= 0 => format!(" ({} / {})", row.count, row.most),
        TIME if row.count >= 0 => format!(" ({})", time(row.count)),
        _ => String::new(),
    };
    (words(id, instead) + &count, row.points.to_string())
}

/// The places of the prize wheel: its coins, then its items.
struct Prizes(Vec<(Option<Prize>, String)>);

impl Prizes {
    const SIDE: f32 = 64.0;

    fn new(bundle: &Bundle) -> Self {
        let coins = (bundle.coins > 0).then(|| (None, format!("{} coins", bundle.coins)));
        let items = bundle.items.iter().map(|prize| {
            let name = words(prize.name, "A prize");
            (Some(*prize), if prize.count > 1 { format!("{} {name}", prize.count) } else { name })
        });
        Self(coins.into_iter().chain(items).collect())
    }

    fn any(&self) -> bool {
        !self.0.is_empty()
    }

    fn high(&self, wide: f32) -> f32 {
        let across = (wide / Self::SIDE).floor().max(1.0);
        (self.0.len() as f32 / across).ceil() * Self::SIDE
    }

    /// Which place the server means. A prize that the offer did not name gets a place of its own.
    fn place(&mut self, landed: &Bundle) -> Option<usize> {
        let item = |place: &(Option<Prize>, String)| place.0.map(|prize| prize.item);
        // Items come after the coins, and the wheel stops on one thing.
        let won = Self::new(landed).0.pop()?;
        let same = |place: &(Option<Prize>, String)| item(place) == item(&won) && place.1 == won.1;
        let place = self.0.iter().position(same);
        Some(place.unwrap_or_else(|| {
            self.0.push(won);
            self.0.len() - 1
        }))
    }

    fn draw(&self, ui: &mut Ui, area: Rect, light: Option<usize>) {
        let across = (area.size().x / Self::SIDE).floor().max(1.0) as usize;
        for (i, (prize, name)) in self.0.iter().enumerate() {
            let at = area.min + Vec2::new((i % across) as f32, (i / across) as f32) * Self::SIDE;
            let cell = Rect::new(at, Vec2::splat(Self::SIDE)).shrink(3.0);
            ui.hud.rounded(cell, 8.0, if light == Some(i) { GOLD } else { [1.0, 1.0, 1.0, 0.15] });
            ui.hud.rounded(cell.shrink(2.5), 6.0, [0.05, 0.10, 0.18, 1.0]);
            match prize {
                Some(prize) => {
                    ui.icon(cell.shrink(5.0), &Icon::Set(prize.icon));
                    if prize.count > 1 {
                        ui.count(cell, prize.count as u32);
                    }
                }
                None => ui.line(cell.shrink(4.0), Face::Bold, 12.0, GOLD, name, 0.5),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(stage: Stage, battle: Option<i32>) -> Run {
        let offer = Offer {
            key: 7,
            battle,
            game: 400,
            name: 0,
            icon: 0,
            description: 0,
            difficulty: 1,
            kind: 8,
            goals: Vec::new(),
            reward: Bundle::default(),
            prizes: Bundle::default(),
            hidden: false,
            micro: false,
            results: true,
            running: false,
        };
        Run { offer, stage, goals: Vec::new(), over: None, prize: None, wheel: Wheel::Still }
    }

    #[test]
    fn a_quit_without_an_answer_closes_the_run() {
        let mut left = run(Stage::Left(END_S), None);
        assert_eq!(left.unanswered(), minigame::close(&left.offer));
        assert!(run(Stage::Ending(END_S), None).unanswered().is_empty(), "its result closes it");
        assert!(run(Stage::Left(END_S), Some(3)).unanswered().is_empty(), "a battle has its own way out");
        left.over = Some(Over { won: true, stars: 0, seconds: 0, score: 0, rows: Vec::new() });
        assert!(left.unanswered().is_empty(), "`ended` closes it");
    }

    #[test]
    fn the_wheel_shows_what_the_server_chose() {
        let item = |item| Prize { item, name: 0, icon: 0, count: 1 };
        let mut prizes = Prizes::new(&Bundle { coins: 20, stars: 0, items: vec![item(1), item(2)] });
        let landed = |coins, items| Bundle { coins, stars: 0, items };
        assert_eq!(prizes.place(&landed(20, vec![])), Some(0));
        assert_eq!(prizes.place(&landed(0, vec![item(2)])), Some(2));
        assert_eq!(prizes.place(&landed(0, vec![item(9)])), Some(3), "not in the offer");
        assert_eq!(prizes.place(&landed(50, vec![])), Some(4), "other coins than in the offer");
        assert_eq!(prizes.place(&landed(0, vec![])), None);
    }
}
