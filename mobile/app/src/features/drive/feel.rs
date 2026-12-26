//! What a race or a match sounds and glows like. The effect numbers are those that a car's definition
//! names (33/11 and 34/10, +40 to +4c0), the sounds those at its end and the client's `Vehicle_…` ones.
use crate::{feature::Game, stage::On};
use fr_driving::{
    car::{Car, Event},
    rival::Rival,
    spec::Spec,
};
use freerealms_net::wire::{kart::Item, server::derby::PickupKind};
use fr_sound::{At, Handle};
use glam::Vec3;
use std::sync::Arc;

/// 16594 to 16640 in `ActorCompositeEffectDefinitions.xml`.
const BOOST: i32 = 16594;
const TYRE_TRAIL: i32 = 16622;
const SHIELD: i32 = 16599;
const MORE_DAMAGE: i32 = 16598;
const ULTIMATE: i32 = 16601;
const REPAIRED: i32 = 16602;
const BOOST_TANK: i32 = 16600;
const IMPACTS: [i32; 3] = [16595, 16596, 16597];
const CRASHES: [&str; 3] = ["Vehicle_Crash_Small", "Vehicle_Crash_Medium", "Vehicle_Crash_Large"];
pub const DEATH: i32 = 16603;
pub const SPAWN: i32 = 16610;
const MINE_BLAST: i32 = 16634;
const MISSILE_BLAST: i32 = 16638;
/// A derby car's effect up to this much health, from the steps in its definition.
const DAMAGE: [(u32, i32); 5] = [(1, 16607), (16, 16606), (31, 16605), (51, 16608), (76, 16609)];

/// Sounds and effects that last as long as something is so.
#[derive(Default)]
pub struct Feel {
    sounds: Vec<(u64, &'static str, Handle)>,
    effects: Vec<(u64, i32, crate::effects::Handle)>,
}

impl Feel {
    /// Play this sound at `who` for as long as `on` is said every frame.
    fn hum(&mut self, game: &mut Game, who: u64, name: &'static str, on: bool) {
        let place = self.sounds.iter().position(|one| (one.0, one.1) == (who, name));
        match (place, on) {
            (None, true) => {
                let handle = game.cast.sound.play_named(name, At::Actor(who));
                self.sounds.extend(handle.map(|handle| (who, name, handle)));
            }
            (Some(i), false) => game.cast.sound.stop(self.sounds.swap_remove(i).2),
            _ => {}
        }
    }

    /// The same for an effect at a car. One with an end of its own begins again.
    fn glow(&mut self, game: &mut Game, who: u64, id: i32, on: bool) {
        let place = self.effects.iter().position(|one| (one.0, one.1) == (who, id));
        let at = on_car(game, who);
        match (place, on) {
            (None, true) => self.effects.push((who, id, game.cast.effects.play(id, at))),
            (Some(i), true) if !game.cast.effects.is_playing(self.effects[i].2) => {
                self.effects[i].2 = game.cast.effects.play(id, at);
            }
            (Some(i), false) => game.cast.effects.stop(self.effects.swap_remove(i).2),
            _ => {}
        }
    }

    /// The smoke of a derby car, by its health.
    fn damage(&mut self, game: &mut Game, who: u64, health: Option<u32>) {
        let health = health.filter(|health| *health > 0);
        let step = health.and_then(|health| DAMAGE.iter().find(|(most, _)| health <= *most));
        for (_, effect) in DAMAGE {
            self.glow(game, who, effect, step.is_some_and(|step| step.1 == effect));
        }
    }

    /// The player's own car. `power_ups` are those that work now; `health` is a derby car's.
    pub fn own(&mut self, game: &mut Game, car: &Car, power_ups: &[PickupKind], health: Option<u32>) {
        let me = game.me();
        let grounded = car.look().on_ground.contains(&true);
        // (R) Slower than this it idles.
        let rolls = car.velocity().length() > 3.0;
        self.hum(game, me, "Vehicle_Idle", !rolls);
        self.hum(game, me, "Vehicle_Drive", rolls);
        self.hum(game, me, "Vehicle_Boost", car.boosting());
        // (R) The original chooses the sound by the ground.
        self.hum(game, me, "Vehicle_Skid_Stone", car.sliding() && grounded);
        self.hum(game, me, "Vehicle_Drafting", car.drafting());
        self.glow(game, me, BOOST, car.boosting());
        self.glow(game, me, TYRE_TRAIL, car.sliding() && grounded);
        for (kind, effect, name) in [
            (PickupKind::Shield, SHIELD, "Vehicle_Shield_Active"),
            (PickupKind::AttackUp, MORE_DAMAGE, "Vehicle_Attackup_Active"),
            (PickupKind::Ultimate, ULTIMATE, "Vehicle_Ultimate_Active"),
        ] {
            let on = power_ups.contains(&kind);
            self.glow(game, me, effect, on);
            self.hum(game, me, name, on);
        }
        self.damage(game, me, health);
    }

    /// Another car. Of its power-ups the server says nothing.
    pub fn rival(&mut self, game: &mut Game, rival: &Rival, health: Option<u32>) {
        // (R) Going this fast to the side, m/s, it slides.
        const SLIDES: f32 = 4.0;
        let (guid, pose) = (rival.guid, rival.pose());
        game.cast.sound.locate(guid, pose.position);
        self.hum(game, guid, "Vehicle_Drive", true);
        self.glow(game, guid, BOOST, rival.boosting);
        self.glow(game, guid, TYRE_TRAIL, rival.velocity().dot(pose.basis[0]).abs() > SLIDES);
        self.damage(game, guid, health);
    }

    /// End everything of the cars that are not in `there`, the player's included.
    pub fn only(&mut self, game: &mut Game, there: &[u64]) {
        self.sounds.retain(|(who, _, handle)| {
            let stays = there.contains(who);
            if !stays {
                game.cast.sound.stop(*handle);
            }
            stays
        });
        self.effects.retain(|(who, _, effect)| {
            let stays = there.contains(who);
            if !stays {
                game.cast.effects.stop(*effect);
            }
            stays
        });
    }
}

fn on_car(game: &Game, who: u64) -> On {
    if who == game.me() { On::Me } else { On::Actor(who) }
}

/// A sound at the player, once.
pub fn say(game: &mut Game, name: &str) {
    let me = game.me();
    game.cast.sound.play_named(name, At::Actor(me));
}

pub fn count(game: &mut Game, count: u32) {
    say(game, if count == 0 { "Vehicle_Countdown_Go" } else { "Vehicle_Countdown_Beep" });
}

pub fn used(game: &mut Game, item: Item) {
    say(game, match item {
        Item::Missile => "Vehicle_Missile_Launched",
        Item::Mine => "Vehicle_Mine_Deployed",
        Item::Shield => "Vehicle_Shield_Activated",
        Item::Boost => "Vehicle_Boost_Fired",
    });
}

pub fn power_up(game: &mut Game, kind: PickupKind) {
    let (name, effect) = match kind {
        PickupKind::Health => ("Vehicle_Health_Collected", Some(REPAIRED)),
        PickupKind::Boost => ("Vehicle_Boost_Collected", Some(BOOST_TANK)),
        // These glow for as long as they work.
        PickupKind::Shield => ("Vehicle_Shield_Activated", None),
        PickupKind::AttackUp => ("Vehicle_AttackUp_Activated", None),
        PickupKind::Ultimate => ("Vehicle_Ultimate_Activated", None),
    };
    say(game, name);
    if let Some(effect) = effect {
        game.cast.effects.play(effect, On::Me);
    }
}

/// A sound and an effect at a car.
pub fn glow_once(game: &mut Game, who: u64, effect: i32, name: &str) {
    game.cast.sound.play_named(name, At::Actor(who));
    let at = on_car(game, who);
    game.cast.effects.play(effect, at);
}

pub fn car(game: &mut Game, here: Option<&(Vec3, Arc<Spec>)>, event: Event) {
    let Some((at, spec)) = here else { return };
    match event {
        Event::Hit { impact: hard, .. } => impact(game, *at, &spec.knock_at, hard),
        Event::Wall(speed) => wall(game, speed),
        _ => {}
    }
}

/// Two cars met this hard, N·s. `steps` are the definition's (`Spec::knock_at`).
fn impact(game: &mut Game, at: Vec3, steps: &[f32], impact: f32) {
    // (R) Softer than this nobody notices.
    const LEAST: f32 = 400.0;
    if impact < LEAST {
        return;
    }
    let size = steps.iter().filter(|step| **step > 0.0 && impact >= **step).count().min(2);
    game.cast.effects.play(IMPACTS[size], On::Place(at));
    say(game, CRASHES[size]);
}

/// Into a wall, m/s.
fn wall(game: &mut Game, speed: f32) {
    // (R) Both steps.
    if speed > 4.0 {
        say(game, CRASHES[usize::from(speed > 14.0)]);
    }
}

pub fn blast(game: &mut Game, mine: bool, at: Vec3) {
    let (effect, name) =
        if mine { (MINE_BLAST, "Vehicle_Mine_Explosion") } else { (MISSILE_BLAST, "Vehicle_Missile_Explosion") };
    game.cast.effects.play(effect, On::Place(at));
    game.cast.sound.play_named(name, At::Point(at.to_array()));
}
