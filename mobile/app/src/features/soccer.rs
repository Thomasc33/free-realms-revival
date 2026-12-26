//! Soccer: a match of four against four, seen from the side line. The stick runs, one thumb shoots,
//! passes, tackles and dodges. The start, Quit and the result are the common ones
//! (`movie::lifecycle`), and the fields are in the Games list.
//!
//! The server plays the match: it moves the others and the ball, and decides about every kick and
//! tackle. The phone tells it where the player runs and shows the ball between its messages.
use super::{MOST, finger::Finger, fishing::clips::Clips, room};
use crate::{
    feature::{Feature, Game},
    fonts::Face,
    hud::{Color, GOLD, Rect, WHITE},
    input::{Disc, Key, Mode, STICK_RADIUS},
    stage::{On, Shape, Shot},
    ui::{Edge, Ui},
};
use freerealms_net::{
    Event, text,
    wire::{
        Op, minigame,
        soccer::{self, BallTuning, Field, News, State, act, step},
    },
};
use glam::{Vec2, Vec3};
use std::{collections::HashMap, f32::consts::FRAC_PI_2};

/// `open soccer.auto` lets a test play with two fingers of its own.
const AUTO: &str = "auto";
/// The same, but it passes the ball instead of a shot.
const AUTO_PASS: &str = "auto-pass";
const BALL: &str = "sg_soccerball_bbe.adr";
/// The server gives the other team's keeper this guid, which the app keeps for the player's own body
/// while it loads; so the keeper gets another one here.
const KEEPER: u64 = u64::MAX;
const KEEPER_HERE: u64 = 0x50CC << 48;

/// (R) The posts stand this far from the middle, as in the server's `soccer.json`.
const POST: f32 = 8.0;
/// The ball's packets give its middle, this high above the grass (R).
const MIDDLE: f32 = 0.3;
const GRAVITY: f32 = 9.81;
/// The strongest kick, m/s (`max_kick_power`).
const STRONGEST: f32 = 30.0;
/// (R) A full charge takes this long.
const CHARGE_S: f32 = 0.9;
/// The server's pauses between two tackles and two dodges.
const TACKLE_S: f32 = 0.8;
const DODGE_S: f32 = 2.0;

const KICK: &str = "scr_off_run_kick_right";
const PASS: &str = "scr_off_run_kick_instep";
const SLIDE: &str = "scr_def_run_slidetackle_right";
const DODGE: &str = "scr_off_juke_360_right";
const CHEER: &str = "scr_emo_celeb_cheer";
const SAD: &str = "scr_emo_defeat_frustrated";
const CLIPS: [&str; 6] = [KICK, PASS, SLIDE, DODGE, CHEER, SAD];

const OURS: Color = [0.35, 0.7, 1.0, 0.8];
const THEIRS: Color = [1.0, 0.4, 0.35, 0.8];

/// The clip of a player's act, an id of `AnimationTypes.xml`, type Soccer.
fn clip(act: u8) -> Option<i32> {
    Some(match act {
        16 | 19 => 6101,
        17 | 20 => 6102,
        18 | 21 => 6116,
        22 | 23 => 6122,
        24 | 33 => 6106,
        25 | 28 | 34 => 6107,
        26 => 6135,
        27 => 6131,
        29..=32 => 6111,
        act::STEAL => 6204,
        act::SLIDE => 6206,
        37 => 6220,
        38 => 6205,
        39 => 6005,
        40 => 6006,
        41..=43 => 6007,
        48..=50 => 6306,
        51..=54 => 6209,
        55 | 56 => 6213,
        57..=60 => 6215,
        62 => 6219,
        63 => 6102,
        _ => return None,
    })
}

struct Ball {
    /// The lowest point.
    at: Vec3,
    velocity: Vec3,
    holder: Option<u64>,
}

struct Match {
    key: i32,
    state: State,
    field: Field,
    /// The height of the grass.
    floor: f32,
    names: [i32; 2],
    left: f32,
    teams: HashMap<u64, u32>,
    /// Which way the others look, over x and z.
    facing: HashMap<u64, Vec2>,
    ball: Ball,
    pick_ups: Vec<(Vec3, u8)>,
    /// What the player picked up, and for how long it helps.
    boosts: Vec<(u8, f32)>,
    /// Where the server has the player.
    sent: Vec3,
    since: f32,
    charge: Option<f32>,
    tackle: f32,
    dodge: f32,
    acts: u32,
    /// The player's own clip, its age and how long it shows.
    clip: Option<(&'static str, f32, f32)>,
    focus: Vec3,
    banner: Option<(&'static str, f32)>,
}

impl Match {
    fn new(key: i32, feet: Vec3) -> Self {
        Self {
            key,
            state: State::default(),
            field: Field { min: [feet.x - 27.0, feet.z - 17.0], max: [feet.x + 27.0, feet.z + 17.0] },
            floor: feet.y,
            names: [0; 2],
            left: 180.0,
            teams: HashMap::new(),
            facing: HashMap::new(),
            ball: Ball { at: feet, velocity: Vec3::ZERO, holder: None },
            pick_ups: Vec::new(),
            boosts: Vec::new(),
            sent: feet,
            since: 0.0,
            charge: None,
            tackle: 0.0,
            dodge: 0.0,
            acts: 0,
            clip: None,
            focus: feet,
            banner: None,
        }
    }

    fn playing(&self) -> bool {
        self.state.step == step::PLAY
    }

    fn team(&self, me: u64) -> u32 {
        self.teams.get(&me).copied().unwrap_or(0)
    }

    /// The middle of the goal a team attacks.
    fn goal(&self, team: u32) -> Vec3 {
        let Field { min, max } = self.field;
        let x = if (team == 0) == (self.state.half == 0) { min[0] } else { max[0] };
        Vec3::new(x, self.floor, (min[1] + max[1]) * 0.5)
    }

    /// Where a shot goes: to the corner that the stick says, else away from the keeper.
    fn corner(&self, team: u32, side: f32, keeper: Option<Vec3>) -> Vec3 {
        let goal = self.goal(team);
        let side = match keeper {
            _ if side.abs() > 0.3 => side.signum(),
            Some(keeper) if keeper.z > goal.z => -1.0,
            _ => 1.0,
        };
        goal + Vec3::Z * side * POST * 0.7
    }

    /// For a kickoff everybody stands in their own half; the server only puts its own players there.
    fn line_up(&self, team: u32, feet: Vec3) -> Vec3 {
        /// (R) Out of the middle circle.
        const BACK: f32 = 5.0;
        let middle = (self.field.min[0] + self.field.max[0]) * 0.5;
        let ahead = (self.goal(team).x - middle).signum();
        if (feet.x - middle) * ahead <= 0.0 { feet } else { feet.with_x(middle - ahead * BACK) }
    }

    fn clamp(&self, at: Vec3) -> Vec3 {
        const RIM: f32 = 0.2;
        let Field { min, max } = self.field;
        Vec3::new(at.x.clamp(min[0] + RIM, max[0] - RIM), at.y, at.z.clamp(min[1] + RIM, max[1] - RIM))
    }
}

/// The best placed one of `mates` for a pass along `way`, as the server picks it: the nearest to the
/// direction. Gives the guid and the way there.
fn mate(from: Vec3, way: Vec2, mates: impl Iterator<Item = (u64, Vec3)>) -> Option<(u64, Vec2)> {
    let to = |at: Vec3| Vec2::new(at.x - from.x, at.z - from.z);
    let mates = mates.map(|(guid, at)| (guid, to(at))).filter(|(_, to)| to.length() > 0.5);
    mates.max_by(|a, b| a.1.normalize().dot(way).total_cmp(&b.1.normalize().dot(way)))
}

fn here(guid: u64) -> u64 {
    if guid == KEEPER { KEEPER_HERE } else { guid }
}

#[derive(Default)]
pub struct Soccer {
    /// The key of the offer that waits for Go.
    offered: Option<i32>,
    game: Option<Match>,
    clips: Clips,
    auto: Option<[Finger; 2]>,
    /// The test passes, and to whom the last pass went.
    passes: bool,
    passed: Option<u64>,
}

impl Soccer {
    fn hear(&mut self, game: &mut Game, news: News) {
        let me = game.me();
        let Some(on) = &mut self.game else { return };
        match news {
            News::State(state) => {
                let ours = state.team == Some(on.team(me));
                let steps = state.step != on.state.step;
                if steps {
                    match state.step {
                        step::PLAY => game.take(Mode::Fight),
                        step::HALF_TIME => on.banner = Some(("HALF TIME", 3.0)),
                        step::RESULT => on.banner = Some(("FULL TIME", 3.0)),
                        now if step::GOAL.contains(&now) && !step::GOAL.contains(&on.state.step) => {
                            on.banner = Some((if ours { "GOAL!" } else { "They scored" }, 3.0));
                            on.clip = Some((if ours { CHEER } else { SAD }, 0.0, 2.5));
                        }
                        _ => {}
                    }
                    (on.charge, on.ball.holder) = (None, None);
                }
                on.state = state;
                let over = [step::HALF_TIME, step::RESULT].contains(&state.step) || step::GOAL.contains(&state.step);
                if steps && !over {
                    let feet = on.line_up(on.team(me), game.player.feet);
                    if feet != game.player.feet {
                        game.player.put(feet, game.player.yaw);
                    }
                }
            }
            News::Team { player, team } => {
                if room(&on.teams, &here(player)) {
                    on.teams.insert(here(player), team);
                }
            }
            News::Field(field) => on.field = field,
            News::Names(names) => on.names = names,
            News::Ball { at, velocity } => {
                on.ball.at = Vec3::from(at) - Vec3::Y * MIDDLE;
                on.ball.velocity = velocity.into();
            }
            News::Held { by } => {
                on.ball.holder = (by != 0).then_some(here(by));
                if let Some(mate) = self.passed.take_if(|_| by != 0 && by != me) {
                    let ours = on.teams.get(&here(by)) == Some(&on.team(me));
                    let word = match (mate == here(by), ours) {
                        (true, _) => "arrived",
                        (_, true) => "went to another mate",
                        _ => "was lost",
                    };
                    log::info!("soccer: a pass {word}");
                }
            }
            News::Loose { at } => {
                on.ball.holder = None;
                on.ball.at = Vec3::from(at) - Vec3::Y * MIDDLE;
            }
            News::Stands { player, at, facing } => {
                let at = Vec3::from(at);
                if player == me {
                    // The server puts the player somewhere, as before a kickoff.
                    if at.distance(game.player.feet) > 1.0 {
                        game.player.put(at, game.player.yaw);
                    }
                    on.sent = at;
                    return;
                }
                let player = here(player);
                if !room(&on.facing, &player) {
                    return;
                }
                let facing = Vec2::from(facing);
                let facing = if facing == Vec2::ZERO { on.facing.get(&player).copied().unwrap_or(Vec2::X) } else { facing };
                on.facing.insert(player, facing);
                game.cast.moved(player, at.to_array(), facing.x.atan2(facing.y));
            }
            News::Does { player, act } => {
                if let Some(clip) = clip(act).filter(|_| player != me) {
                    game.cast.animated(here(player), clip, false);
                }
            }
            News::Clock(left) => on.left = left,
            News::PickUp { kind, at } => {
                let at = Vec3::from(at);
                on.pick_ups.retain(|(there, _)| there.distance(at) > 0.5);
                if kind != 0 && on.pick_ups.len() < MOST {
                    on.pick_ups.push((at, kind));
                }
            }
            News::PickedUp { kind, player, seconds } => {
                if player == me {
                    on.boosts.retain(|(one, _)| *one != kind);
                    on.boosts.push((kind, seconds.clamp(0.0, 60.0)));
                }
            }
        }
    }

    fn end(&mut self, game: &mut Game) {
        if self.game.take().is_some() {
            game.unmark("ball");
            game.unshoot();
            game.leave();
        }
    }

    /// Tell the server what the player does with the ball.
    fn act(&mut self, game: &mut Game, act: u8, power: f32, way: Vec3) {
        let Some(on) = &mut self.game else { return };
        on.acts += 1;
        game.player.yaw = way.z.atan2(way.x);
        let at = on.clamp(game.player.feet);
        game.send(&soccer::play(game.me(), act, power, on.acts, way.to_array(), at.to_array()));
    }

    fn shoot(&mut self, game: &mut Game, charge: f32) {
        let me = game.me();
        let Some(on) = &mut self.game else { return };
        on.charge = None;
        if on.ball.holder != Some(me) || !on.playing() {
            return;
        }
        let team = on.team(me);
        let goal = on.goal(team);
        let others = on.teams.iter().filter(|(_, side)| **side != team);
        let keeper = others.filter_map(|(guid, _)| game.person(*guid)).map(|person| person.feet);
        let keeper = keeper.min_by(|a, b| a.distance(goal).total_cmp(&b.distance(goal)));
        // Up on the stick is away from the camera, towards -z.
        let corner = on.corner(team, -game.input.walk().y, keeper);
        let flat = (corner - game.player.feet).with_y(0.0).normalize_or(Vec3::X);
        let way = (flat + Vec3::Y * (0.08 + 0.10 * charge)).normalize();
        on.clip = Some((KICK, 0.0, 0.6));
        let kick = if charge >= 1.0 { act::SUPER_KICK } else { act::HIGH_KICK };
        self.act(game, kick, 0.45 + 0.55 * charge, way);
    }

    /// The team-mate a pass would reach now.
    fn receiver(&self, game: &Game) -> Option<(u64, Vec2)> {
        let on = self.game.as_ref()?;
        let me = game.me();
        let stick = game.input.walk();
        let way = if stick.length() > 0.2 {
            Vec2::new(stick.x, -stick.y).normalize()
        } else {
            Vec2::from_angle(game.player.yaw)
        };
        let ours = on.teams.iter().filter(|(guid, team)| **guid != me && **team == on.team(me));
        mate(game.player.feet, way, ours.filter_map(|(guid, _)| Some((*guid, game.person(*guid)?.feet))))
    }

    fn pass(&mut self, game: &mut Game) {
        let Some((mate, to)) = self.receiver(game) else { return };
        let Some(on) = &mut self.game else { return };
        if on.ball.holder != Some(game.me()) || !on.playing() {
            return;
        }
        on.clip = Some((PASS, 0.0, 0.5));
        self.passed = Some(mate);
        // (R) Fast enough to arrive: grass takes about a quarter of the speed in a second.
        let power = (to.length() * 1.1 + 5.0) / STRONGEST;
        self.act(game, act::PASS, power, Vec3::new(to.x, 0.0, to.y).normalize());
    }

    fn tackle(&mut self, game: &mut Game) {
        let Some(on) = &mut self.game else { return };
        if on.tackle > 0.0 || !on.playing() {
            return;
        }
        on.tackle = TACKLE_S;
        on.clip = Some((SLIDE, 0.0, 0.7));
        let to = on.ball.at - game.player.feet;
        let ahead = Vec2::from_angle(game.player.yaw);
        let way = if to.length() < 5.0 { to.with_y(0.0) } else { Vec3::new(ahead.x, 0.0, ahead.y) };
        self.act(game, act::SLIDE, 0.0, way.normalize_or(Vec3::X));
    }

    fn dodge(&mut self, game: &mut Game) {
        let Some(on) = &mut self.game else { return };
        if on.dodge > 0.0 || !on.playing() {
            return;
        }
        on.dodge = DODGE_S;
        on.clip = Some((DODGE, 0.0, 0.8));
        let ahead = Vec2::from_angle(game.player.yaw);
        self.act(game, act::DODGE, 0.0, Vec3::new(ahead.x, 0.0, ahead.y));
    }

    /// Tell the server where the player runs, in steps it takes.
    fn run(&mut self, game: &mut Game) {
        const EVERY_S: f32 = 0.1;
        /// (R) Metres a second, for somebody whom a kickoff put elsewhere. Nobody runs faster (13.4 with food
        /// and a happy pet). The server takes 40, but counts time in steps of 50 ms.
        const CATCH_UP: f32 = 15.0;
        let Some(on) = &mut self.game else { return };
        game.player.feet = on.clamp(game.player.feet);
        on.since = if on.playing() { on.since + game.dt.min(0.25) } else { 0.0 };
        if on.since >= EVERY_S {
            let far = CATCH_UP * std::mem::take(&mut on.since);
            let feet = game.player.feet.with_y(game.player.feet.y.max(on.floor));
            on.sent += (feet - on.sent).clamp_length_max(far);
            game.send(&soccer::stand(game.me(), on.sent.to_array()));
        }
    }

    fn move_ball(&mut self, game: &mut Game) {
        let me = game.me();
        let Some(on) = &mut self.game else { return };
        let feet = |guid: u64| if guid == me { Some(game.player.feet) } else { game.person(guid).map(|p| p.feet) };
        let ball = &mut on.ball;
        if let Some((holder, feet)) = ball.holder.and_then(|holder| Some((holder, feet(holder)?))) {
            let own = Vec2::from_angle(game.player.yaw);
            let facing = if holder == me { own } else { on.facing.get(&holder).copied().unwrap_or(own) };
            let facing = facing.normalize_or(own) * 0.6;
            let to = Vec3::new(feet.x + facing.x, feet.y, feet.z + facing.y);
            ball.at = ball.at.lerp(to, 1.0 - (-18.0 * game.dt).exp());
            ball.velocity = Vec3::ZERO;
        } else {
            let (mut at, mut velocity) = (ball.at.to_array(), ball.velocity.to_array());
            let dt = game.dt.clamp(0.0, 0.1);
            soccer::advance(&mut at, &mut velocity, on.floor, GRAVITY, &BallTuning::default(), dt);
            (ball.at, ball.velocity) = (at.into(), velocity.into());
        }
        let ball = Shape::Model { file: BALL.into(), yaw: game.time * 3.0, scale: 1.25 };
        game.mark("ball", On::Place(on.ball.at), ball);
    }

    /// From the side line, over the ball and the player.
    fn film(&mut self, game: &mut Game) {
        let Some(on) = &mut self.game else { return };
        // Towards the ball, but never so far that the player leaves the picture.
        let lean = ((on.ball.at - game.player.feet) * 0.4).clamp(Vec3::new(-7.0, 0.0, -4.0), Vec3::new(7.0, 0.0, 3.0));
        let middle = (game.player.feet + lean).with_y(on.floor);
        let Field { min, max } = on.field;
        let (near, far) = (min[0] + 9.0, max[0] - 9.0);
        let to = Vec3::new(if near < far { middle.x.clamp(near, far) } else { middle.x }, on.floor, middle.z);
        on.focus = on.focus.lerp(to, 1.0 - (-3.0 * game.dt).exp());
        let eye = on.focus + Vec3::new(0.0, 11.0, 14.5);
        game.shoot(Shot { eye, target: on.focus + Vec3::Y * 0.8, fov_y: 0.8, alone: None });
        // The stick follows the picture: up is away from the camera.
        game.desk.follow.yaw = -FRAC_PI_2;
    }

    /// Who is who, and what lies on the grass.
    fn paint(&mut self, game: &mut Game) {
        let me = game.me();
        let to = self.receiver(game).map(|(guid, _)| guid);
        let Some(on) = &self.game else { return };
        let up = Vec3::Y * 0.06;
        let team = on.team(me);
        let holding = on.ball.holder == Some(me);
        let below = on.ball.at.with_y(on.floor);
        let mut rings = vec![
            (game.player.feet, 0.75, 0.14, GOLD),
            // The ball's shadow, and a light around it: it is small on a phone.
            (below, 0.25, 0.25, [0.0, 0.0, 0.0, 0.5]),
            (below, 0.45 + 0.05 * (game.time * 6.0).sin(), 0.1, WHITE),
        ];
        for (guid, side) in on.teams.iter().filter(|(guid, _)| **guid != me) {
            let Some(person) = game.person(*guid) else { continue };
            let wide = if holding && to == Some(*guid) { 0.3 } else { 0.08 };
            rings.push((person.feet, 0.7, wide, if *side == team { OURS } else { THEIRS }));
        }
        for (at, _) in &on.pick_ups {
            rings.push((at.with_y(on.floor), 0.6 + 0.1 * (game.time * 4.0).sin(), 0.2, [0.5, 1.0, 0.5, 0.9]));
        }
        for (at, radius, wide, color) in rings {
            game.paint().ring(at + up, radius, wide, color);
        }
    }

    fn score(&self, ui: &mut Ui) {
        let Some(on) = &self.game else { return };
        let name = |i: usize, instead: &str| text(on.names[i]).unwrap_or_else(|| instead.into());
        let mut place = ui.slot(Edge::Top, Vec2::new(if ui.compact() { 330.0 } else { 420.0 }, 34.0));
        ui.hud.rounded(place, 10.0, [0.04, 0.08, 0.15, 0.8]);
        place = place.shrink(5.0);
        let left = on.left.max(0.0).ceil() as u32;
        let half = if on.state.half == 0 { "1st" } else { "2nd" };
        ui.line(place.left(34.0), Face::Body, 13.0, WHITE, half, 0.0);
        ui.line(place.right(38.0), Face::Bold, 14.0, WHITE, &format!("{}:{:02}", left / 60, left % 60), 1.0);
        let wide = (place.size().x - 64.0) * 0.5;
        ui.line(place.left(wide), Face::Bold, 13.0, OURS, &name(0, "Home"), 1.0);
        let [home, away] = on.state.score;
        ui.line(place.left(64.0), Face::Title, 20.0, GOLD, &format!("{home} : {away}"), 0.5);
        ui.line(place, Face::Bold, 13.0, THEIRS, &name(1, "Guests"), 0.0);
        for (kind, left) in &on.boosts {
            let what = match kind {
                1 => "Faster",
                2 => "Tougher",
                _ => "Quicker charge",
            };
            let place = ui.slot(Edge::Top, Vec2::new(150.0, 18.0));
            ui.bar(place, left / 20.0, [0.3, 0.7, 0.3, 1.0], what);
        }
        if on.state.step == step::HALF_TIME {
            let place = ui.slot(Edge::Top, Vec2::new(300.0, 122.0));
            ui.panel(place);
            let mut rows = place.shrink(10.0);
            for (what, [ours, theirs]) in ["Shots", "Steals", "Dodges", "Knockdowns"].iter().zip(on.state.stats) {
                let row = rows.top(25.0);
                ui.line(row, Face::Bold, 14.0, OURS, &ours.to_string(), 0.1);
                ui.line(row, Face::Body, 14.0, WHITE, what, 0.5);
                ui.line(row, Face::Bold, 14.0, THEIRS, &theirs.to_string(), 0.9);
            }
        }
    }

    /// Where the ball is when the picture does not show it: a light at the rim.
    fn pointer(&self, game: &Game, ui: &mut Ui) {
        let Some(on) = &self.game else { return };
        let Some(at) = game.view.point(on.ball.at) else { return };
        let rim = Rect { min: Vec2::ZERO, max: ui.screen.size }.shrink(18.0);
        if !rim.holds(at) {
            let center = at.clamp(rim.min, rim.max);
            ui.hud.disc(Disc { center, radius: 11.0 }, WHITE, 0.0);
            ui.hud.disc(Disc { center, radius: 7.0 }, [0.05, 0.12, 0.22, 1.0], 0.0);
        }
    }

    fn banner(&self, ui: &mut Ui) {
        let Some((words, left)) = self.game.as_ref().and_then(|on| on.banner) else { return };
        // Under the statistics of the half.
        let half = self.game.as_ref().is_some_and(|on| on.state.step == step::HALF_TIME);
        let middle = ui.safe().center() + Vec2::Y * if half { 60.0 } else { 0.0 };
        let place = Rect::around(middle, Vec2::new(420.0, 60.0));
        let clear = left.min(1.0);
        ui.line(place, Face::Title, 44.0, [GOLD[0], GOLD[1], GOLD[2], clear], words, 0.5);
    }

    /// Run to the ball and take it, then to the goal and shoot.
    fn play(&mut self, game: &mut Game, ui: &Ui) {
        let (Some([stick, thumb]), Some(on)) = (&mut self.auto, &self.game) else { return };
        let (me, feet) = (game.me(), game.player.feet);
        let holding = on.ball.holder == Some(me);
        let ours = on.ball.holder.and_then(|holder| on.teams.get(&holder)) == Some(&on.team(me));
        let to = if holding { on.goal(on.team(me)) } else { on.ball.at } - feet;
        let way = Vec2::new(to.x, to.z);
        let passes = holding && self.passes;
        let (near, tick) = (passes || way.length() < if holding { 14.0 } else { 2.0 }, (game.time * 2.0).fract() < 0.6);
        let from = Vec2::new(110.0, ui.screen.size.y - 100.0);
        let run = on.playing() && way.length() > 0.5;
        stick.go(game, &ui.screen, from, run.then(|| from + way.normalize() * STICK_RADIUS));
        let button = if passes { ui.screen.act() } else { ui.screen.jump() }.center;
        thumb.go(game, &ui.screen, button, (on.playing() && near && tick && (holding || !ours)).then_some(button));
    }

    fn buttons(&mut self, game: &mut Game, ui: &mut Ui) {
        let me = game.me();
        let Some(on) = &mut self.game else { return };
        let holding = on.ball.holder == Some(me);
        // Over JUMP and the action button; the third above both.
        let (main, second) = (ui.screen.jump(), ui.screen.act());
        let main = Disc { radius: 42.0, ..main };
        let third = Disc { center: main.center + Vec2::new(-78.0, -58.0), radius: 28.0 };
        for disc in [main, second, third] {
            ui.hud.disc(Disc { radius: disc.radius + 1.0, ..disc }, [0.05, 0.12, 0.22, 1.0], 0.0);
        }
        let dodge = on.dodge / DODGE_S;
        if !holding {
            on.charge = None;
            let wait = on.tackle / TACKLE_S;
            if ui.round(main, None, "TACKLE", wait) {
                self.tackle(game);
            }
            // Without the ball there is nothing to pass or to save from a tackle.
            ui.round(second, None, "PASS", 1.0);
            ui.round(third, None, "DODGE", 1.0);
            return;
        }
        // Hold to charge, let go to shoot; a tap is a shot of half the strength.
        let quick = if on.boosts.iter().any(|(kind, _)| *kind == 4) { 2.0 } else { 1.0 };
        let held = ui.held(Rect::around(main.center, Vec2::splat(main.radius * 2.0)));
        let before = on.charge;
        if held && on.playing() {
            on.charge = Some((before.unwrap_or(0.0) + game.dt * quick / CHARGE_S).min(1.0));
        }
        let charge = on.charge.unwrap_or(0.0);
        if charge > 0.0 {
            let color = [1.0, 0.85 - 0.6 * charge, 0.2, 1.0];
            ui.hud.disc(Disc { radius: main.radius + 4.0 + 8.0 * charge, ..main }, color, 3.0 + 3.0 * charge);
        }
        let tapped = ui.round(main, None, "SHOOT", 0.0);
        if let Some(charge) = before.filter(|_| !held) {
            self.shoot(game, charge);
        } else if tapped {
            self.shoot(game, 0.4);
        }
        if ui.round(second, None, "PASS", 0.0) {
            self.pass(game);
        }
        if ui.round(third, None, "DODGE", dodge) {
            self.dodge(game);
        }
    }
}

impl Feature for Soccer {
    fn name(&self) -> &'static str {
        "soccer"
    }

    fn wants(&self) -> &'static [Op] {
        &[soccer::SOCCER, minigame::RUNS]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if soccer::SOCCER.matches(packet) {
            if let Some(news) = soccer::read(packet) {
                self.hear(game, news);
            }
        } else {
            match minigame::news(packet) {
                Some(minigame::News::Offer(offer)) => {
                    self.offered = (offer.kind == minigame::kind::SOCCER).then_some(offer.key);
                }
                Some(minigame::News::Started(key)) if self.offered == Some(key) => {
                    self.offered = None;
                    self.game = Some(Match::new(key, game.player.feet));
                }
                Some(minigame::News::Removed(key)) if self.game.as_ref().is_some_and(|on| on.key == key) => {
                    self.end(game);
                }
                _ => {}
            }
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        match event {
            Event::Zone(_) => self.end(game),
            Event::Added(actor) if actor.guid == KEEPER => {
                game.cast.remove(KEEPER);
                game.cast.add(freerealms_net::Actor { guid: KEEPER_HERE, ..(**actor).clone() });
            }
            Event::Removed { guid } if *guid == KEEPER => game.cast.remove(KEEPER_HERE),
            _ => {}
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        let Some(on) = &mut self.game else { return };
        let dt = game.dt;
        (on.tackle, on.dodge) = ((on.tackle - dt).max(0.0), (on.dodge - dt).max(0.0));
        if on.playing() {
            on.left -= dt;
        }
        on.clip = on.clip.map(|(clip, age, long)| (clip, age + dt, long)).filter(|(_, age, long)| age < long);
        on.banner = on.banner.map(|(words, left)| (words, left - dt)).filter(|(_, left)| *left > 0.0);
        on.boosts.iter_mut().for_each(|(_, left)| *left -= dt);
        on.boosts.retain(|(_, left)| *left > 0.0);
        let holding = on.ball.holder == Some(game.me());
        for key in game.pressed {
            match (key, holding) {
                (Key::Number(1), true) => self.shoot(game, 0.5),
                (Key::Number(1), false) => self.tackle(game),
                (Key::Number(2), true) => self.pass(game),
                (Key::Number(3), true) => self.dodge(game),
                _ => {}
            }
        }
        self.run(game);
        self.move_ball(game);
        self.film(game);
        self.paint(game);
    }

    fn tap(&mut self, _: &mut Game, _: Vec2, _: Option<u64>) -> bool {
        self.game.is_some()
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        if self.game.is_none() {
            return;
        }
        self.score(ui);
        self.banner(ui);
        self.pointer(game, ui);
        self.play(game, ui);
        self.buttons(game, ui);
        self.clips.load(game, &CLIPS);
        if let Some((clip, age, _)) = self.game.as_ref().and_then(|on| on.clip) {
            self.clips.show(game, clip, true, age);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, _: &mut Ui) {
        if (screen == AUTO || screen == AUTO_PASS) && game.desk.testing {
            self.passes = screen == AUTO_PASS;
            self.auto = Some([Finger::new(1), Finger::new(2)]);
        }
        game.close(screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shot_goes_to_the_goal_of_the_half_and_a_pass_to_the_mate_ahead() {
        let mut on = Match::new(1, Vec3::ZERO);
        assert!(on.goal(0).x < 0.0 && on.goal(1).x > 0.0);
        // Away from the keeper, unless the stick says where.
        assert!(on.corner(0, 0.0, Some(Vec3::new(26.0, 0.0, 2.0))).z < 0.0);
        assert!(on.corner(0, 1.0, Some(Vec3::new(26.0, 0.0, 2.0))).z > 0.0);
        on.state.half = 1;
        assert!(on.goal(0).x > 0.0 && on.goal(1).x < 0.0);
        let mates = [(2, Vec3::new(9.0, 0.0, 1.0)), (3, Vec3::new(-4.0, 0.0, 0.0)), (4, Vec3::ZERO)];
        assert_eq!(mate(Vec3::ZERO, Vec2::X, mates.into_iter()).map(|(guid, _)| guid), Some(2));
        assert_eq!(mate(Vec3::ZERO, Vec2::NEG_X, mates.into_iter()).map(|(guid, _)| guid), Some(3));
        // The second half: team 0 attacks towards +x and waits on the other side.
        assert_eq!(on.line_up(0, Vec3::new(9.0, 0.0, 4.0)), Vec3::new(-5.0, 0.0, 4.0));
        assert_eq!(on.line_up(1, Vec3::new(9.0, 0.0, 4.0)), Vec3::new(9.0, 0.0, 4.0));
        // Nobody leaves the pitch.
        assert!(on.clamp(Vec3::splat(99.0)).x < on.field.max[0]);
    }
}
