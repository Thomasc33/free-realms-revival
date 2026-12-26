//! Who sits in a car, and what they do there: the original's `00c5ec60` puts them in, `00c5f0ff` to
//! `00c5f5a2` choose their clip.
use super::vehicle::placement;
use crate::{
    cast::{Playing, Ride},
    feature::Game,
    stage::On,
};
use fr_driving::{car::Pose, spec::Spec};
use glam::{Mat4, Vec3};

/// Rows of `AnimationTypes.xml`, `drv_…`.
const IDLE: i32 = 6501;
const BACK_START: i32 = 6502;
const BACK: i32 = 6503;
const BACK_END: i32 = 6504;
const LEFT: i32 = 6505;
const RIGHT: i32 = 6506;
const BOOST: i32 = 6507;
const FRUSTRATED: i32 = 6703;
const ANGRY: i32 = 6704;
/// How hard a knock is, m/s in a second, with its first clip and their number, the hardest first.
/// (R) The original names the row before the first; one of them by chance.
const KNOCKS: [(f32, i32, i32); 3] = [(1200.0, 6621, 3), (600.0, 6611, 2), (200.0, 6601, 2)];
/// The wheel turns this much of its way in a second, and the clips end before the arms cross.
const WHEEL: f32 = 4.0;
const MOST: f32 = 0.9;
/// (R) A knock is what changes the car's way within this many seconds: the opponents' news come this often.
const KNOCK_S: f32 = 0.05;

/// What a driver feels of the car.
pub struct Felt {
    pub velocity: Vec3,
    /// 1 = right.
    pub steer: f32,
    pub boosting: bool,
    /// Its car is a wreck.
    pub out: bool,
}

pub struct Driver {
    clip: i32,
    /// A clip that the wheel does not interrupt.
    busy: bool,
    /// The hardest knock (3) in the present clip; a weaker one does not begin another.
    hurt: usize,
    /// The wheel as shown, 1 = right.
    wheel: f32,
    /// The way forward and to the side when a knock was last looked for, and the seconds since.
    before: Option<[f32; 2]>,
    since: f32,
    knocks: i32,
}

impl Default for Driver {
    fn default() -> Self {
        Self { clip: IDLE, busy: false, hurt: 0, wheel: 0.0, before: None, since: 0.0, knocks: 0 }
    }
}

impl Driver {
    fn begin(&mut self, clip: i32, hurt: usize) {
        (self.clip, self.busy, self.hurt) = (clip, true, hurt);
    }

    /// The knock since the last look, m/s in a second.
    fn knock(&mut self, dt: f32, ahead: f32, aside: f32) -> f32 {
        self.since += dt;
        if self.since < KNOCK_S && self.before.is_some() {
            return 0.0;
        }
        let since = std::mem::take(&mut self.since).max(KNOCK_S);
        let Some([old_ahead, old_aside]) = self.before.replace([ahead, aside]) else { return 0.0 };
        // To the side counts twice.
        (ahead - old_ahead).abs().max((aside - old_aside).abs() * 2.0) / since
    }

    /// The clip for now. `over`: the last one was played once and is at its end.
    fn choose(&mut self, dt: f32, [ahead, aside]: [f32; 2], felt: &Felt, over: bool) -> (i32, Playing) {
        if self.busy && over && self.clip != BACK {
            match self.clip {
                BACK_START if ahead <= -4.0 => self.begin(BACK, 0),
                BACK_START => self.begin(BACK_END, 0),
                _ if self.hurt == 3 => self.begin(ANGRY, 0),
                _ => (self.clip, self.busy, self.hurt) = (IDLE, false, 0),
            }
        } else if self.clip == BACK && ahead > -4.0 {
            self.begin(BACK_END, 0);
        }
        let knock = self.knock(dt, ahead, aside);
        let row = KNOCKS.iter().position(|(least, ..)| knock > *least);
        if let Some(row) = row.filter(|row| 3 - row > self.hurt) {
            let (_, first, clips) = KNOCKS[row];
            self.knocks += 1;
            self.begin(first + self.knocks % clips, 3 - row);
        }
        if felt.out && self.hurt == 0 {
            self.begin(FRUSTRATED, 1);
        }
        if !self.busy && felt.boosting {
            self.begin(BOOST, 1);
        }
        let step = WHEEL * dt;
        self.wheel = (self.wheel + (felt.steer - self.wheel).clamp(-step, step)).clamp(-MOST, MOST);
        if !self.busy && ahead < -8.0 {
            self.begin(BACK_START, 0);
        }
        if !self.busy {
            return match self.wheel {
                wheel if wheel > 0.0 => (RIGHT, Playing::Held(wheel)),
                wheel if wheel < 0.0 => (LEFT, Playing::Held(-wheel)),
                _ => (IDLE, Playing::Round),
            };
        }
        (self.clip, if self.clip == BACK { Playing::Round } else { Playing::Once })
    }

    /// Sit in the car and do what fits.
    pub fn ride(&mut self, game: &mut Game, who: On, (fairy, scale): (bool, f32), spec: &Spec, pose: &Pose, felt: &Felt) {
        let [side, _, ahead] = pose.basis;
        let ways = [ahead, side].map(|way| felt.velocity.dot(way));
        let over = game.cast.rode(who);
        let (clip, playing) = self.choose(game.dt, ways, felt, over);
        let car = placement(pose);
        let seat = if fairy { spec.looks.fairy_seat } else { spec.looks.seat };
        let place = car * Mat4::from_translation(seat) * Mat4::from_scale(Vec3::splat(scale));
        game.cast.ride(who, Some(Ride { place, effects: Some(car), clip, playing }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_steers_backs_up_and_is_shaken() {
        let calm = Felt { velocity: Vec3::ZERO, steer: 0.0, boosting: false, out: false };
        let right = Felt { steer: 1.0, ..calm };
        let mut driver = Driver::default();
        assert_eq!(driver.choose(0.1, [75.0, 0.0], &calm, true), (IDLE, Playing::Round));
        assert_eq!(driver.choose(0.1, [75.0, 0.0], &right, true), (RIGHT, Playing::Held(0.4)));
        for _ in 0..9 {
            driver.choose(0.1, [75.0, 0.0], &right, true);
        }
        assert_eq!(driver.choose(0.1, [75.0, 0.0], &right, true), (RIGHT, Playing::Held(MOST)));
        // Into a wall, and angry about it afterwards.
        let (clip, playing) = driver.choose(0.01, [0.0, 0.0], &right, false);
        assert_eq!((clip, playing), (RIGHT, Playing::Held(MOST)), "not looked for yet");
        let (clip, playing) = driver.choose(0.05, [0.0, 0.0], &right, false);
        assert!((6621..=6623).contains(&clip) && playing == Playing::Once);
        assert_eq!(driver.choose(0.05, [15.0, 0.0], &right, false).0, clip, "a weaker knock does not begin another");
        assert_eq!(driver.choose(0.1, [0.0, 0.0], &calm, true).0, ANGRY);
        assert_eq!(driver.choose(1.0, [-6.0, 0.0], &calm, true), (IDLE, Playing::Round));
        assert_eq!(driver.choose(1.0, [-9.0, 0.0], &calm, false).0, BACK_START);
        assert_eq!(driver.choose(0.1, [-9.0, 0.0], &calm, true), (BACK, Playing::Round));
        assert_eq!(driver.choose(0.5, [-1.0, 0.0], &calm, false).0, BACK_END);
        // A number that is none does not stay.
        driver.choose(0.1, [f32::NAN, f32::NAN], &calm, true);
        assert_eq!(driver.choose(0.1, [0.0, 0.0], &calm, true), (IDLE, Playing::Round));
    }
}
