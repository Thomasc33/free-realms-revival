//! How the player's ship sails. The original client does this too, with the numbers the server sends
//! for each ship; the server only checks that nobody is too fast.
use freerealms_net::wire::ships::{Course, Ship};
use std::f32::consts::{PI, TAU};

/// (R) From the middle of a ship to its bow, in metres.
pub const BOW: f32 = 11.0;
/// (R) A ship that touches land slides along it, or is pushed back, this fast.
const PUSHED: f32 = 4.0;
/// (R) The ways along the land that a ship slides, from its bow.
const ALONG: [f32; 4] = [0.6, -0.6, 1.2, -1.2];

/// Where the captain wants to go: a heading, and how much sail, up to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Order {
    pub heading: f32,
    pub sail: f32,
}

/// The shortest turn from one heading to another.
pub fn turn(from: f32, to: f32) -> f32 {
    (to - from + PI).rem_euclid(TAU) - PI
}

/// Sail for `dt` seconds. `fast`: with the wind of a power-up. `free` tells how far the way in a
/// direction is free, from the middle of the ship and up to the reach it is asked for.
pub fn sail(course: &mut Course, order: Option<Order>, ship: &Ship, fast: bool, dt: f32, free: impl Fn(f32, f32) -> f32) {
    let toward = |now: f32, goal: f32, by: f32| now + (goal - now).clamp(-by, by);
    let most = if fast { ship.fast } else { ship.speed };
    let sail = order.map_or(0.0, |order| order.sail.clamp(0.0, 1.0));
    let off = order.map_or(0.0, |order| turn(course.heading, order.heading));
    // The nearer the course, the gentler the helm.
    let wanted = (off * 3.0).clamp(-ship.turns.abs(), ship.turns.abs());
    course.turning = toward(course.turning, wanted, ship.turn_accelerates.abs() * dt);
    course.heading += course.turning * dt;
    // No full sail away from where the captain wants to go.
    let goal = most * sail * (1.0 - off.abs() / PI);
    let change = if goal > course.speed { ship.accelerates } else { ship.slows };
    course.speed = toward(course.speed, goal, change.abs() * dt);
    course.throttle = sail;
    let mut way = course.heading;
    let reach = BOW + course.speed * dt;
    if course.speed > 0.0 && free(way, reach) < reach {
        // Along the land, if one side of the bow is free, and else away from it.
        match ALONG.iter().map(|off| way + off).find(|way| free(*way, reach) >= reach) {
            Some(side) => (way, course.speed) = (side, course.speed.min(PUSHED)),
            None => course.speed = -PUSHED.min(course.speed),
        }
    }
    let (x, z) = way.sin_cos();
    course.at[0] += x * course.speed * dt;
    course.at[2] += z * course.speed * dt;
}

/// The side of a ship from which its guns reach a place, if one does: 1 left, 2 right.
pub fn bears(at: [f32; 3], heading: f32, target: [f32; 3], reach: f32) -> Option<u32> {
    /// (R) Balls fly straight out of the side; a hull is wide enough for a little more.
    const ARC: f32 = 0.45;
    let (x, z) = (target[0] - at[0], target[2] - at[2]);
    let off = turn(heading, x.atan2(z));
    let beam = (off.abs() - PI / 2.0).abs() < ARC && x.hypot(z) < reach;
    // Headings grow from +z towards +x, and +x is to the left of a bow at +z.
    beam.then_some(if off > 0.0 { 1 } else { 2 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ship() -> Ship {
        Ship {
            guid: 1,
            slot: 0,
            at: [0.0; 3],
            heading: 0.0,
            actors: Vec::new(),
            health: 100,
            hold: 5,
            guns: 6,
            damage: Vec::new(),
            key: String::new(),
            speed: 22.0,
            fast: 30.0,
            accelerates: 10.0,
            slows: 5.0,
            turns: 1.0,
            turn_accelerates: 3.0,
            colour: String::new(),
            flag: String::new(),
        }
    }

    #[test]
    fn a_ship_gathers_way_turns_to_its_course_and_never_runs_too_fast() {
        let mut course = Course::default();
        let order = Some(Order { heading: PI / 2.0, sail: 1.0 });
        for _ in 0..600 {
            let before = course;
            sail(&mut course, order, &ship(), false, 1.0 / 60.0, |_, reach| reach);
            assert!(course.speed <= 22.0 && (course.heading - before.heading).abs() <= 1.01 / 60.0);
        }
        assert!((course.heading - PI / 2.0).abs() < 0.05 && course.speed > 21.0 && course.at[0] > 100.0);
        for _ in 0..600 {
            sail(&mut course, None, &ship(), false, 1.0 / 60.0, |_, reach| reach);
        }
        assert_eq!(course.speed, 0.0);
    }

    #[test]
    fn land_stops_a_ship_but_does_not_hold_it() {
        let mut course = Course { speed: 20.0, ..Course::default() };
        let land = 40.0;
        for _ in 0..600 {
            let at = course.at[2];
            let order = Some(Order { heading: 0.0, sail: 1.0 });
            sail(&mut course, order, &ship(), false, 1.0 / 60.0, |way, reach| if way.cos() > 0.01 { reach.min((land - at) / way.cos()) } else { reach });
            assert!(course.at[2] <= land - BOW * 1.2_f32.cos() + 0.1);
        }
        assert!(course.at[0].abs() > 10.0, "it slides along the land");
        for _ in 0..600 {
            let order = Some(Order { heading: PI, sail: 1.0 });
            sail(&mut course, order, &ship(), false, 1.0 / 60.0, |_, reach| reach);
        }
        assert!(course.at[2] < -50.0);
    }

    #[test]
    fn guns_bear_to_the_sides_only() {
        let at = [0.0; 3];
        assert_eq!(bears(at, 0.0, [30.0, 0.0, 0.0], 70.0), Some(1));
        assert_eq!(bears(at, 0.0, [-30.0, 0.0, 5.0], 70.0), Some(2));
        assert_eq!((bears(at, 0.0, [0.0, 0.0, 30.0], 70.0), bears(at, 0.0, [90.0, 0.0, 0.0], 70.0)), (None, None));
    }
}
