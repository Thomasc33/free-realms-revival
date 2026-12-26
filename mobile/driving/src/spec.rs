//! A car's own numbers, from the vehicle definition the server sends (33/11, 34/10, 139/2). The
//! layout is the reader's at `FreeRealms.exe` 009d7b50, field by field; the hexadecimal names in
//! the comments are the offsets it stores them at. Speeds are km/h, as in the file.
use glam::Vec3;
use std::collections::BTreeMap;

/// Wheels 0 and 1 are the front ones, 2 and 3 the rear ones.
pub const WHEELS: usize = 4;
pub const GEARS: usize = 6;

/// How much of the load on the road a tyre turns into force, on one kind of ground.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Grip {
    pub side: f32,
    pub side_sliding: f32,
    pub forward: f32,
    pub forward_sliding: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gear {
    /// Faster than this, the next gear is taken.
    pub up_at: f32,
    pub drive: f32,
    pub brake: f32,
}

/// Help for a kart that is this many metres behind the leader, the second number of its 33/14 row
/// (00ba78a2 hands it to 00fed4c0, which picks the range).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tier {
    pub from: f32,
    pub to: f32,
    /// Added to the speed a boost allows.
    pub boost_top: f32,
    /// Boost meter per second, added while drafting and while sliding.
    pub draft_gain: f32,
    pub slide_gain: f32,
}

/// A model of the car, `.adr`, in the car's own axes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub model: String,
    pub at: Vec3,
}

/// How the car looks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looks {
    /// Names of the paint, the decal and the badge among the models' aliases.
    pub paint: Vec<String>,
    pub parts: Vec<Part>,
    /// The tyres, in the order of `Spec::wheels`.
    pub tyres: Vec<String>,
    /// Where the driver's feet are, in the car's own axes (`00c5ec60`: +678), and a fairy's (+684).
    pub seat: Vec3,
    pub fairy_seat: Vec3,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec {
    pub looks: Looks,
    pub body: String,
    pub mass: f32,
    /// Where the model's origin is, seen from the centre of mass (+28).
    pub origin: Vec3,
    /// Half the size of the box other cars run into (+34).
    pub half: Vec3,
    /// Greatest impulse of the rolling resistance in one step, N·s (+4c8).
    pub coasting: f32,
    /// How far the front wheels turn, for drawing (+4d0).
    pub wheel_angle: f32,
    pub front_radius: f32,
    pub rear_radius: f32,
    pub grips: BTreeMap<u32, Grip>,
    pub wheels: [Vec3; WHEELS],
    /// The probe under the middle that carries the engine and the tyres' grip.
    pub probe: Vec3,
    pub stiffness: f32,
    /// Damping while a spring lets go and while it is pressed.
    pub relax: f32,
    pub compress: f32,
    pub rest: f32,
    pub probe_rest: f32,
    /// Metres a spring moves either way.
    pub travel: f32,
    pub top_speed: f32,
    pub boost_top: f32,
    pub absolute_top: f32,
    /// Turning rates, radians a second: on the road, in the air, and the extra between two speeds.
    pub turn: f32,
    pub air_turn: f32,
    pub fast_turn: f32,
    pub fast_turn_to: f32,
    pub fast_turn_from: f32,
    pub gravity: f32,
    pub righting: f32,
    /// Karts collect a meter and boost from items; derby cars boost from a meter while it is held.
    pub collects_boost: bool,
    pub boost_force: f32,
    /// km/h the allowed speed falls by a second when a boost ends; negative.
    pub boost_fade: f32,
    pub boost_gain: f32,
    pub boost_drain: f32,
    pub slide_gain: f32,
    pub draft_gain: f32,
    pub draft_min_speed: f32,
    pub draft_angle: f32,
    pub draft_reach: f32,
    pub car_push: f32,
    pub wall_push: f32,
    pub gears: [Gear; GEARS],
    pub tiers: Vec<Tier>,
    /// Hits hard enough for each upward push, and the pushes, newtons (derby).
    pub knock_at: Vec<f32>,
    pub knock_up: Vec<f32>,
    /// A derby car rights itself only when it lies still: this slow for this long.
    pub rights_when_still: bool,
    pub still_time: f32,
    pub still_speed: f32,
    pub missile: Hit,
    pub mine: Hit,
    /// Seconds between two changes of the tier (+b1c).
    pub tier_time: f32,
}

/// What a weapon does to the car.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hit {
    /// Upward speed, km/h.
    pub up: f32,
    /// Radians a second about the car's own up axis.
    pub spin: f32,
    /// The part of the forward speed that is lost.
    pub slowed: f32,
}

struct Reader<'a> {
    rest: &'a [u8],
}

/// No list of a real definition is longer than a few dozen.
const MOST: usize = 4096;

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(n)?;
        self.rest = rest;
        Some(head)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    /// The original accepts any float; one that is no number, or beyond 1,000,000, would poison the
    /// whole model. The captured cars stay below, but for the greatest float, which says "no limit".
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.u32()?)).filter(|f| f.abs() <= 1e6 || *f == f32::MAX)
    }
    fn vec3(&mut self) -> Option<Vec3> {
        Some(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    fn bool(&mut self) -> Option<bool> {
        Some(self.take(1)?[0] != 0)
    }
    fn count(&mut self) -> Option<usize> {
        usize::try_from(self.u32()?).ok().filter(|&n| n <= MOST)
    }
    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        (0..self.count()?).map(|_| one(self)).collect()
    }
    fn text(&mut self) -> Option<&'a [u8]> {
        let n = self.count()?;
        self.take(n)
    }
    fn name(&mut self) -> Option<String> {
        self.text().map(|name| String::from_utf8_lossy(name).into_owned())
    }
    /// A place that only the picture needs; one that is no number is the middle of the car.
    fn place(&mut self) -> Option<Vec3> {
        let place = Vec3::from([self.u32()?, self.u32()?, self.u32()?].map(f32::from_bits));
        Some(if place.is_finite() && place.length() < 100.0 { place } else { Vec3::ZERO })
    }
    fn texts(&mut self, n: usize) -> Option<()> {
        (0..n).try_for_each(|_| self.text().map(drop))
    }
    fn skip(&mut self, words: usize) -> Option<()> {
        self.take(words * 4).map(drop)
    }
    fn grips(&mut self) -> Option<BTreeMap<u32, Grip>> {
        let one = |r: &mut Self| {
            let id = r.u32()?;
            let [side, side_sliding, forward, forward_sliding] = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            Some((id, Grip { side, side_sliding, forward, forward_sliding }))
        };
        Some(self.list(one)?.into_iter().collect())
    }
}

impl Spec {
    /// The definition at the start of `bytes`, and what follows it.
    pub fn read(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let mut r = Reader { rest: bytes };
        let r = &mut r;
        let mut s = Self { body: String::from_utf8_lossy(r.text()?).into_owned(), ..Self::default() };
        s.mass = r.f32()?;
        s.origin = r.vec3()?;
        s.half = r.vec3()?;
        // Models, attachments, effects and sounds: +40 to +4c0.
        r.skip(1)?;
        s.looks.paint = (0..3).map(|_| r.name()).collect::<Option<_>>()?;
        // The body; the tyres; two sorts of spare parts; the axles; a derby car's panels, whole and
        // broken.
        let mut lists = Vec::new();
        for _ in 0..6 {
            lists.push(r.list(Reader::name)?);
        }
        let singles = (0..13).map(|_| r.name()).collect::<Option<Vec<_>>>()?;
        r.skip(15)?;
        r.list(Reader::u32)?;
        r.texts(1)?;
        r.skip(6)?;
        r.list(Reader::u32)?;
        r.texts(3)?;
        r.skip(12 + 3 + 9)?;
        r.list(|r| r.skip(18))?;
        r.texts(1)?;
        r.skip(2)?;
        s.coasting = r.f32()?;
        r.skip(1)?;
        s.wheel_angle = r.f32()?;
        s.front_radius = r.f32()?;
        s.rear_radius = r.f32()?;
        r.skip(2)?;
        s.grips = r.grips()?;
        r.skip(1)?;
        let points = r.list(Reader::vec3)?;
        s.wheels = points.get(..WHEELS)?.try_into().ok()?;
        s.probe = *points.get(WHEELS)?;
        let axles = r.list(Reader::vec3)?;
        r.list(|r| r.skip(1))?;
        r.list(|r| r.skip(1))?;
        r.list(|r| r.skip(3))?;
        // Places of the engine's parts and the driver: +64c to +6d8. Some are not numbers.
        r.skip(1)?;
        let first: [Vec3; 3] = [r.place()?, r.place()?, r.place()?];
        r.skip(1)?;
        let second = (0..8).map(|_| r.place()).collect::<Option<Vec<_>>>()?;
        (s.looks.seat, s.looks.fairy_seat) = (second[0], second[1]);
        let tyres = std::mem::take(&mut lists[1]);
        let whole = lists[0].iter().chain(&lists[4]).chain(&singles[1..3]).map(|name| (name, Vec3::ZERO));
        // (R) Which place belongs to which part, from where the parts end up on the car.
        let engine = [second[7], first[0], second[2], first[2], first[1], second[3]];
        let parts = whole.chain(lists[3].iter().zip(axles)).chain(singles[3..9].iter().zip(engine));
        let named = parts.filter(|(name, _)| !name.is_empty());
        s.looks.parts = named.map(|(name, at)| Part { model: name.clone(), at }).collect();
        s.looks.tyres = tyres;
        r.bool()?;
        r.skip(1)?;
        [s.stiffness, s.relax, s.compress, s.rest, s.probe_rest] =
            [r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        s.travel = r.f32()? * 0.01;
        r.skip(3)?;
        [s.top_speed, s.boost_top, s.absolute_top] = [r.f32()?, r.f32()?, r.f32()?];
        [s.turn, s.air_turn, s.fast_turn, s.fast_turn_to, s.fast_turn_from] =
            [r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        [s.gravity, s.righting] = [r.f32()?, r.f32()?];
        s.collects_boost = r.u32()? != 0;
        s.boost_force = r.f32()?;
        r.skip(2)?;
        s.boost_fade = r.f32()?;
        [s.boost_gain, s.boost_drain, s.slide_gain, s.draft_gain] = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        r.skip(1)?;
        [s.draft_min_speed, s.draft_angle, s.draft_reach] = [r.f32()?, r.f32()?, r.f32()?];
        r.skip(3)?;
        [s.car_push, s.wall_push] = [r.f32()?, r.f32()?];
        r.skip(1)?;
        let gears = r.list(|r| Some(Gear { up_at: r.f32()?, drive: r.f32()?, brake: r.f32()? }))?;
        s.gears = gears.get(..GEARS)?.try_into().ok()?;
        r.skip(4)?;
        s.tiers = r.list(|r| {
            let mut tier = Tier { from: r.f32()?, to: r.f32()?, boost_top: r.f32()?, ..Tier::default() };
            r.list(Reader::u32)?;
            [tier.draft_gain, tier.slide_gain] = [r.f32()?, r.f32()?];
            r.grips()?;
            Some(tier)
        })?;
        r.list(|r| {
            r.skip(4)?;
            r.list(|r| {
                r.skip(17)?;
                r.list(|r| r.skip(17)).map(drop)
            })
        })?;
        r.skip(3)?;
        r.list(Reader::u32)?;
        s.knock_at = r.list(Reader::f32)?;
        r.list(Reader::u32)?;
        r.list(Reader::u32)?;
        s.knock_up = r.list(Reader::f32)?;
        r.list(Reader::u32)?;
        r.skip(10)?;
        [s.still_time, s.still_speed] = [r.f32()?, r.f32()?];
        s.rights_when_still = r.bool()?;
        for hit in [&mut s.missile, &mut s.mine] {
            hit.up = r.f32()?;
            r.skip(1)?;
            [hit.spin, hit.slowed] = [r.f32()?, r.f32()?];
        }
        r.skip(1)?;
        s.tier_time = r.f32()?;
        // The engine's sound and its files: +b20 to the end.
        r.skip(46)?;
        r.texts(4)?;
        r.skip(9)?;
        r.texts(3)?;
        r.list(|r| {
            r.skip(1)?;
            r.texts(1)?;
            r.skip(1)
        })?;
        s.sound().then_some((s, r.rest))
    }

    /// Numbers the model can run on. The bounds are far outside every real car's.
    pub(crate) fn sound(&self) -> bool {
        let within = |value: f32, least: f32, most: f32| (least..=most).contains(&value);
        within(self.mass, 1.0, 1e5)
            && within(self.gravity, 0.0, 1e3)
            && within(self.stiffness, 0.0, 1e4)
            && self.half.min_element() > 0.01
            && self.half.max_element() < 100.0
            && within(self.absolute_top, 1.0, 1e3)
            && within(self.front_radius, 0.01, 10.0)
            && within(self.rear_radius, 0.01, 10.0)
            && within(self.rest, 0.0, 10.0)
            && within(self.probe_rest, 0.0, 10.0)
            && within(self.travel, 0.0, 10.0)
            && within(self.coasting, 0.0, 1e6)
            && self.wheels.iter().chain([&self.origin, &self.probe]).all(|p| p.length() < 100.0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The captured cars the server itself sends.
    pub(crate) fn definitions() -> BTreeMap<String, Vec<u8>> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../prototype/osfr-tools/data/content/vehicle_looks.json");
        let file: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        serde_json::from_value(file["definitions"].clone()).unwrap()
    }

    #[test]
    fn every_captured_car_reads_to_its_last_byte() {
        let cars = definitions();
        assert_eq!(cars.len(), 14);
        for (name, bytes) in &cars {
            let (spec, rest) = Spec::read(bytes).unwrap_or_else(|| panic!("{name}"));
            assert!(rest.is_empty(), "{name}: {} bytes left", rest.len());
            assert_eq!((spec.mass, spec.grips.len()), (400.0, 22), "{name}");
            for cut in (0..bytes.len()).step_by(97) {
                assert!(Spec::read(&bytes[..cut]).is_none(), "{name} cut at {cut}");
            }
        }
        let (kart, _) = Spec::read(&cars["kt_kart08"]).unwrap();
        assert_eq!((kart.top_speed.round(), kart.gears[1].drive, kart.tiers.len()), (146.0, 17500.0, 5));
        assert_eq!((kart.looks.paint[0].as_str(), kart.looks.parts.len(), kart.looks.tyres.len()), ("bluestripe", 1, 4));
        assert!((kart.grips[&211].side_sliding - 0.1345).abs() < 1e-6);
        let (crusher, _) = Spec::read(&cars["dm_crusher_claw"]).unwrap();
        assert_eq!((crusher.collects_boost, crusher.gravity, crusher.knock_up[0]), (false, 34.4, 50000.0));
    }
}
