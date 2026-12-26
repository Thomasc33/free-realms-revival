//! Fingers, mouse and keys, turned into walking, looking and buttons. Distances on screen are
//! in points, so a thumb covers the same share of a button on every device.
use crate::hud::Rect;
use glam::{Vec2, Vec3};

/// The drawable, in points, with the parts a notch, rounded corners or the home bar cover.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub size: Vec2,
    /// Left, top, right, bottom.
    pub insets: [f32; 4],
    /// Pixels per point.
    pub scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Disc {
    pub center: Vec2,
    pub radius: f32,
}

impl Disc {
    pub fn holds(&self, p: Vec2) -> bool {
        // A little slack: thumbs are not precise.
        self.center.distance(p) <= self.radius * 1.2
    }
}

/// How much larger than the device's own points the interface is, for a screen of this size in those
/// points. Everything in the app is measured in points of the enlarged kind, so this is the one place
/// that keeps text and buttons at the same share of a tablet, a window of any size and an 8K monitor.
/// Wide screens only get more room at the sides.
pub fn zoom(size: Vec2) -> f32 {
    /// (R) A shorter side of more points than this is a large screen, not a small one with fine points.
    const SHORT_SIDE: f32 = 800.0;
    (size.min_element() / SHORT_SIDE).max(1.0)
}

pub const STICK_RADIUS: f32 = 56.0;

impl Screen {
    pub fn stick_rest(&self) -> Disc {
        let [left, _, _, bottom] = self.insets;
        Disc { center: Vec2::new(left + 100.0, self.size.y - bottom - 96.0), radius: STICK_RADIUS }
    }

    pub fn jump(&self) -> Disc {
        let [_, _, right, bottom] = self.insets;
        Disc { center: self.size - Vec2::new(right + 72.0, bottom + 84.0), radius: 38.0 }
    }

    pub fn act(&self) -> Disc {
        let [_, _, right, bottom] = self.insets;
        Disc { center: self.size - Vec2::new(right + 160.0, bottom + 56.0), radius: 30.0 }
    }

    /// Where a finger takes the stick rather than the camera.
    fn takes_stick(&self, p: Vec2) -> bool {
        p.x < self.size.x * 0.42 && p.y > self.size.y * 0.3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    /// The system took the finger away, for a gesture of its own or a call: it lets go and does
    /// nothing else.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Forward,
    Back,
    Left,
    Right,
    Slow,
    Jump,
    Act,
    /// Back out of the open window.
    Close,
    /// 1 to 9.
    Number(u8),
}

/// What the fingers and keys are for. One feature owns it at a time, see `Game::take`. A later one in
/// this list is stronger, see `feature::Modes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Mode {
    /// Stick, camera, jump, action and taps in the world.
    #[default]
    Walk,
    /// As `Walk`; the owner puts its attack buttons on the screen.
    Fight,
    /// The stick is the owner's to read and the player's body stays where the owner puts it.
    Drive,
    /// Every finger belongs to the owner's interface; the world behind stays in view.
    Board,
    /// A window is open and takes every finger.
    Window,
}

/// A finger the interface owns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub id: u64,
    pub phase: Phase,
    pub at: Vec2,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Finger {
    Stick { origin: Vec2, at: Vec2 },
    Look(Vec2),
    Button,
    Interface,
}

struct Held {
    id: u64,
    finger: Finger,
    start: Vec2,
    /// Still where it came down, so that lifting it is a tap.
    still: bool,
}

/// How the device is held, for a feature that steers with it. The shell measures only while `wanted`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tilt {
    /// The device can tell. False on a computer, and where the shell does not measure it yet.
    pub known: bool,
    pub wanted: bool,
    /// Where down is, 1 long: x to the right of the screen, y to its top, z out of it to the player.
    pub down: Option<Vec3>,
}

/// (R) A finger that moves less than this, in points, taps.
const TAP_SLACK: f32 = 10.0;

#[derive(Default)]
pub struct Input {
    fingers: Vec<Held>,
    tap: Option<Vec2>,
    /// A panel is open: jump and action are not on the screen.
    pub panel: bool,
    mode: Mode,
    /// Where the interface took fingers when it was last drawn.
    pub zones: Vec<Rect>,
    /// What happened to the interface's fingers, for it to collect.
    touches: Vec<Touch>,
    /// The fingers were let go: the interface forgets them too, without a tap.
    dropped: bool,
    keys: Vec<Key>,
    pressed: Vec<Key>,
    look: Vec2,
    zoom: f32,
    jump: bool,
    act: bool,
    pub tilt: Tilt,
    /// Whether the last input was a touch, which shows the on-screen controls.
    pub touched: bool,
}

/// The mouse, among the interface's fingers.
const MOUSE: u64 = u64::MAX;

impl Input {
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// A new mode starts with no finger or key held, so nothing of the old one goes on. Only a fight
    /// has the controls of walking: it begins and ends under the player's thumbs.
    pub fn set_mode(&mut self, mode: Mode) {
        let walks = |mode| matches!(mode, Mode::Walk | Mode::Fight);
        if !(walks(self.mode) && walks(mode)) && self.mode != mode {
            self.release();
        }
        self.mode = mode;
    }

    /// Whether jump and action are on the screen.
    pub fn buttons(&self) -> bool {
        !self.panel && matches!(self.mode, Mode::Walk | Mode::Fight)
    }

    fn sticks(&self) -> bool {
        !matches!(self.mode, Mode::Board | Mode::Window)
    }

    /// Whether the interface takes a finger here.
    pub fn covered(&self, at: Vec2) -> bool {
        !self.sticks() || self.zones.iter().any(|zone| zone.holds(at))
    }

    /// The interface's fingers since the last call, and whether to forget the earlier ones.
    pub fn take_touches(&mut self) -> (bool, Vec<Touch>) {
        (std::mem::take(&mut self.dropped), std::mem::take(&mut self.touches))
    }

    /// Keys that went down since the last call.
    pub fn take_pressed(&mut self) -> Vec<Key> {
        std::mem::take(&mut self.pressed)
    }

    /// The left mouse button, while it works the interface. False when it is for the world.
    pub fn mouse(&mut self, phase: Phase, at: Vec2) -> bool {
        let held = self.fingers.iter().any(|f| f.id == MOUSE);
        match phase {
            Phase::Down if self.covered(at) => {
                self.fingers.push(Held { id: MOUSE, finger: Finger::Interface, start: at, still: false });
            }
            Phase::Move | Phase::Up if held => {}
            _ => return false,
        }
        if phase == Phase::Up {
            self.fingers.retain(|f| f.id != MOUSE);
        }
        self.touches.push(Touch { id: MOUSE, phase, at });
        true
    }

    pub fn touch(&mut self, screen: &Screen, id: u64, phase: Phase, at: Vec2) {
        self.touched = true;
        if phase == Phase::Down {
            self.fingers.retain(|f| f.id != id);
            let walking = self.stick().is_some();
            let finger = if self.covered(at) {
                self.touches.push(Touch { id, phase, at });
                Finger::Interface
            } else if self.buttons() && screen.jump().holds(at) {
                self.jump = true;
                Finger::Button
            } else if self.buttons() && screen.act().holds(at) {
                self.act = true;
                Finger::Button
            } else if !walking && screen.takes_stick(at) {
                Finger::Stick { origin: at, at }
            } else {
                Finger::Look(at)
            };
            self.fingers.push(Held { id, finger, start: at, still: !matches!(finger, Finger::Button | Finger::Interface) });
            return;
        }
        if phase == Phase::Cancel {
            let interface = self.fingers.iter().any(|f| f.id == id && f.finger == Finger::Interface);
            self.fingers.retain(|f| f.id != id);
            self.touches.extend(interface.then_some(Touch { id, phase, at }));
            return;
        }
        let spread = |fingers: &[Held]| {
            let mut looks = fingers.iter().filter_map(|f| if let Finger::Look(p) = f.finger { Some(p) } else { None });
            Some(looks.next()?.distance(looks.next()?))
        };
        let before = spread(&self.fingers);
        let Some(held) = self.fingers.iter_mut().find(|f| f.id == id) else { return };
        held.still &= held.start.distance(at) < TAP_SLACK;
        if phase == Phase::Up && held.still {
            self.tap = Some(at);
        }
        let mut moved = Vec2::ZERO;
        match &mut held.finger {
            Finger::Stick { at: old, .. } => *old = at,
            Finger::Look(old) => moved = at - std::mem::replace(old, at),
            Finger::Button => {}
            Finger::Interface => self.touches.push(Touch { id, phase, at }),
        }
        // Two looking fingers pinch, one turns the camera.
        match (before, spread(&self.fingers)) {
            (Some(a), Some(b)) => self.zoom += (a.max(1.0) / b.max(1.0)).ln(),
            _ => self.look += moved,
        }
        if phase == Phase::Up {
            self.fingers.retain(|f| f.id != id);
        }
    }

    /// Forget every finger and key, as when the app loses the screen.
    pub fn release(&mut self) {
        *self = Self {
            touched: self.touched,
            panel: self.panel,
            mode: self.mode,
            zones: std::mem::take(&mut self.zones),
            tilt: Tilt { down: None, ..self.tilt },
            dropped: true,
            ..Self::default()
        };
    }

    pub fn key(&mut self, key: Key, down: bool) {
        self.touched = false;
        let held = self.keys.contains(&key);
        if down && !held {
            self.keys.push(key);
            self.pressed.push(key);
            self.jump |= key == Key::Jump;
            self.act |= key == Key::Act;
        } else if !down {
            self.keys.retain(|k| *k != key);
        }
    }

    /// Turn the camera by a mouse movement, in points.
    pub fn turn(&mut self, by: Vec2) {
        self.look += by;
    }

    /// A click without a drag.
    pub fn click(&mut self, at: Vec2) {
        if self.mouse(Phase::Down, at) {
            self.mouse(Phase::Up, at);
            return;
        }
        self.tap = Some(at);
    }

    pub fn take_tap(&mut self) -> Option<Vec2> {
        self.tap.take()
    }

    /// Zoom out by steps of the mouse wheel.
    pub fn zoom(&mut self, steps: f32) {
        self.zoom += steps * 0.12;
    }

    /// Where the stick is held: its middle and the offset of the thumb, at most [`STICK_RADIUS`].
    pub fn stick(&self) -> Option<(Vec2, Vec2)> {
        self.fingers.iter().find_map(|f| match f.finger {
            Finger::Stick { origin, at } => Some((origin, (at - origin).clamp_length_max(STICK_RADIUS))),
            _ => None,
        })
    }

    /// Walking or steering as (right, forward), up to length 1; nothing over a board or a window.
    pub fn walk(&self) -> Vec2 {
        if let Some((_, offset)) = self.stick() {
            /// Share of the stick that does nothing, so a resting thumb stands still.
            const DEAD: f32 = 0.15;
            let v = Vec2::new(offset.x, -offset.y) / STICK_RADIUS;
            let push = ((v.length() - DEAD) / (1.0 - DEAD)).clamp(0.0, 1.0);
            return v.normalize_or_zero() * push;
        }
        if !self.sticks() {
            return Vec2::ZERO;
        }
        let held = |key| if self.keys.contains(&key) { 1.0 } else { 0.0 };
        let v = Vec2::new(held(Key::Right) - held(Key::Left), held(Key::Forward) - held(Key::Back));
        v.normalize_or_zero() * if self.keys.contains(&Key::Slow) { 0.35 } else { 1.0 }
    }

    pub fn take_look(&mut self) -> Vec2 {
        std::mem::take(&mut self.look)
    }

    /// The factor to multiply the camera distance by.
    pub fn take_zoom(&mut self) -> f32 {
        std::mem::take(&mut self.zoom).exp()
    }

    /// Whether jump and action were pressed since the last call; never over a board or a window.
    pub fn take_buttons(&mut self) -> (bool, bool) {
        let (jump, act) = (std::mem::take(&mut self.jump), std::mem::take(&mut self.act));
        (jump && self.sticks(), act && self.sticks())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: Screen = Screen { size: Vec2::new(852.0, 393.0), insets: [59.0, 0.0, 59.0, 21.0], scale: 3.0 };

    #[test]
    fn walking_looking_and_jumping_at_the_same_time() {
        let mut input = Input::default();
        input.touch(&PHONE, 1, Phase::Down, Vec2::new(150.0, 300.0));
        input.touch(&PHONE, 1, Phase::Move, Vec2::new(150.0, 100.0));
        assert_eq!(input.walk(), Vec2::Y, "past the rim is full speed");
        input.touch(&PHONE, 2, Phase::Down, Vec2::new(500.0, 100.0));
        input.touch(&PHONE, 2, Phase::Move, Vec2::new(520.0, 90.0));
        input.touch(&PHONE, 3, Phase::Down, PHONE.jump().center);
        assert_eq!(input.take_look(), Vec2::new(20.0, -10.0));
        assert_eq!((input.take_buttons(), input.take_buttons()), ((true, false), (false, false)));
        assert_eq!(input.take_zoom(), 1.0);
        input.touch(&PHONE, 1, Phase::Up, Vec2::new(150.0, 100.0));
        assert_eq!(input.walk(), Vec2::ZERO);
    }

    #[test]
    fn a_finger_taps_only_when_it_stays_and_not_on_a_button() {
        let mut input = Input::default();
        let mut stroke = |from: Vec2, to: Vec2| {
            input.touch(&PHONE, 1, Phase::Down, from);
            input.touch(&PHONE, 1, Phase::Move, to);
            input.touch(&PHONE, 1, Phase::Up, from);
            input.take_tap()
        };
        let at = Vec2::new(150.0, 300.0);
        assert_eq!(stroke(at, at + 3.0), Some(at), "also where the stick is");
        assert_eq!(stroke(at, at + 30.0), None);
        assert_eq!(stroke(PHONE.jump().center, PHONE.jump().center), None);
    }

    #[test]
    fn a_finger_the_system_takes_away_only_lets_go() {
        let mut input = Input::default();
        let (stick, sky) = (Vec2::new(150.0, 300.0), Vec2::new(500.0, 100.0));
        for at in [stick, sky] {
            input.touch(&PHONE, 1, Phase::Down, at);
            input.touch(&PHONE, 1, Phase::Cancel, at);
            assert_eq!((input.take_tap(), input.stick()), (None, None));
        }
        input.zones = vec![Rect::new(sky - 20.0, Vec2::splat(40.0))];
        input.touch(&PHONE, 1, Phase::Down, sky);
        input.touch(&PHONE, 1, Phase::Cancel, sky);
        let mut memory = crate::ui::Memory::default();
        memory.begin(input.take_touches());
        assert!(!memory.touched(), "no button of the interface may answer");
    }

    #[test]
    fn two_looking_fingers_pinch_and_do_not_turn() {
        let mut input = Input::default();
        input.touch(&PHONE, 1, Phase::Down, Vec2::new(400.0, 100.0));
        input.touch(&PHONE, 2, Phase::Down, Vec2::new(500.0, 100.0));
        input.touch(&PHONE, 2, Phase::Move, Vec2::new(600.0, 100.0));
        assert!((input.take_zoom() - 0.5).abs() < 1e-5, "spreading comes closer");
        assert_eq!(input.take_look(), Vec2::ZERO);
    }

    #[test]
    fn a_resting_thumb_stands_still_and_lost_focus_lets_go() {
        let mut input = Input::default();
        input.touch(&PHONE, 1, Phase::Down, Vec2::new(150.0, 300.0));
        input.touch(&PHONE, 1, Phase::Move, Vec2::new(155.0, 300.0));
        assert_eq!(input.walk(), Vec2::ZERO);
        input.key(Key::Forward, true);
        input.release();
        assert_eq!(input.walk(), Vec2::ZERO);
        input.touch(&PHONE, 9, Phase::Up, Vec2::ZERO);
    }

    #[test]
    fn a_new_mode_leaves_no_stick_and_no_half_tap_behind() {
        let mut input = Input::default();
        input.touch(&PHONE, 1, Phase::Down, Vec2::new(150.0, 300.0));
        input.touch(&PHONE, 1, Phase::Move, Vec2::new(150.0, 100.0));
        input.key(Key::Forward, true);
        input.set_mode(Mode::Window);
        input.touch(&PHONE, 1, Phase::Move, Vec2::new(150.0, 90.0));
        assert_eq!(input.walk(), Vec2::ZERO);
        // The window's own finger is not walking either, also when the window closes under it.
        input.touch(&PHONE, 2, Phase::Down, Vec2::new(150.0, 300.0));
        assert_eq!(input.take_touches().1.len(), 1);
        input.set_mode(Mode::Walk);
        input.touch(&PHONE, 2, Phase::Move, Vec2::new(150.0, 100.0));
        assert_eq!((input.walk(), input.take_touches()), (Vec2::ZERO, (true, vec![])));
        // Keys work the window and not the player behind it.
        for (mode, walks) in [(Mode::Window, 0.0), (Mode::Board, 0.0), (Mode::Drive, 1.0)] {
            input.set_mode(mode);
            input.key(Key::Forward, true);
            input.key(Key::Jump, true);
            assert_eq!((input.walk(), input.take_buttons().0), (Vec2::Y * walks, walks > 0.0), "{mode:?}");
        }
        input.set_mode(Mode::Walk);
        // Beside the stick a button of the interface keeps its finger.
        input.zones = vec![Rect::new(Vec2::new(100.0, 250.0), Vec2::splat(80.0))];
        input.touch(&PHONE, 3, Phase::Down, Vec2::new(150.0, 300.0));
        input.touch(&PHONE, 4, Phase::Down, Vec2::new(60.0, 200.0));
        assert_eq!((input.take_touches().1.len(), input.stick().is_some()), (1, true));
    }

    #[test]
    fn a_fight_begins_and_ends_under_the_players_thumbs() {
        let mut input = Input::default();
        input.zones = vec![Rect::new(Vec2::new(600.0, 100.0), Vec2::splat(80.0))];
        input.touch(&PHONE, 1, Phase::Down, Vec2::new(150.0, 300.0));
        input.touch(&PHONE, 1, Phase::Move, Vec2::new(150.0, 100.0));
        input.touch(&PHONE, 2, Phase::Down, Vec2::new(640.0, 140.0));
        for mode in [Mode::Fight, Mode::Walk] {
            input.set_mode(mode);
            assert_eq!((input.walk(), input.take_touches().0), (Vec2::Y, false));
        }
        input.set_mode(Mode::Drive);
        assert_eq!((input.walk(), input.take_touches().0), (Vec2::ZERO, true));
    }

    #[test]
    fn large_screens_keep_the_size_of_things_and_phones_their_points() {
        let short = |w: f32, h: f32| Vec2::new(w, h).min_element() / zoom(Vec2::new(w, h));
        assert_eq!([short(874.0, 402.0), short(1133.0, 744.0)], [402.0, 744.0]);
        for (w, h) in [(1376.0, 1032.0), (1032.0, 1376.0), (3840.0, 2160.0), (7680.0, 4320.0), (3440.0, 1440.0)] {
            assert!((short(w, h) - 800.0).abs() < 0.01);
        }
    }

    #[test]
    fn buttons_stay_inside_the_safe_area_and_apart() {
        for screen in [PHONE, Screen { size: Vec2::new(568.0, 320.0), insets: [0.0; 4], scale: 2.0 }] {
            let [left, _, right, bottom] = screen.insets;
            for d in [screen.stick_rest(), screen.jump(), screen.act()] {
                assert!(d.center.x - d.radius >= left && d.center.x + d.radius <= screen.size.x - right);
                assert!(d.center.y + d.radius <= screen.size.y - bottom);
            }
            assert!(screen.jump().center.distance(screen.act().center) > 1.2 * (38.0 + 30.0));
        }
    }
}
