//! The effects that the server shows, what the player wants of them, and a test screen to look at any
//! of them (`open effects.main`).
//! Other features call `game.cast.effects.play` themselves.
use crate::{
    effects::Handle,
    feature::{Entry, Feature, Game},
    hud::WHITE,
    icons::Icon,
    stage::On,
    ui::{FAINT, GAP, ROW, Ui},
};
use freerealms_net::{
    Event,
    wire::{Op, effects as wire},
};
use glam::{Vec2, Vec3};
use std::collections::HashMap;

/// The screen with the player's choice.
const WISHES: &str = "wishes";

/// (R) More tags than this on all actors together are not kept.
const MOST_TAGS: usize = 1024;

/// `PFX_levelup_big` (R): neither the server nor the client's level-up handler (`0x0093a1e3`) names one.
const LEVEL_UP: i32 = 15117;

/// What an effect that stays belongs to: a tag of the server, the spawn, or a thing worn.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tag {
    Server(i32),
    Spawn(usize),
    Worn(i32),
}

#[derive(Default)]
pub struct Shown {
    tags: HashMap<(u64, Tag), Handle>,
    /// What the player wears that shines, by slot; it goes along to the next place.
    worn: Vec<(i32, i32)>,
    number: String,
    test: Handle,
}

fn on(game: &Game, guid: u64) -> On {
    if guid == game.me() { On::Me } else { On::Actor(guid) }
}

impl Shown {
    fn tag(&mut self, game: &mut Game, guid: u64, tag: Tag, effect: i32) {
        self.untag(game, guid, tag);
        if self.tags.len() >= MOST_TAGS {
            // Those of actors that are not here show nothing.
            let me = game.me();
            self.tags.retain(|(guid, _), _| *guid == me || game.person(*guid).is_some());
        }
        if effect > 0 && self.tags.len() < MOST_TAGS {
            let handle = game.cast.effects.play(effect, on(game, guid));
            self.tags.insert((guid, tag), handle);
        }
    }

    fn untag(&mut self, game: &mut Game, guid: u64, tag: Tag) {
        if let Some(old) = self.tags.remove(&(guid, tag)) {
            game.cast.effects.stop(old);
        }
    }

    fn untag_all(&mut self, game: &mut Game, guid: u64, which: impl Fn(Tag) -> bool) {
        let old: Vec<_> = self.tags.keys().filter(|(one, tag)| *one == guid && which(*tag)).copied().collect();
        for (guid, tag) in old {
            self.untag(game, guid, tag);
        }
    }
}

impl Feature for Shown {
    fn name(&self) -> &'static str {
        "effects"
    }

    fn wants(&self) -> &'static [Op] {
        &[wire::PLAY, wire::ADD, wire::REMOVE, wire::SPAWN, wire::GONE, wire::LEVEL]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if wire::PLAY.matches(packet) {
            if let Some(play) = wire::play(packet).filter(|play| play.effect > 0) {
                let on = play.place.map_or(on(game, play.guid), |place| On::Place(place.into()));
                game.cast.effects.play_timed(play.effect, on, play.delay, play.life);
            }
        } else if wire::ADD.matches(packet) {
            if let Some((guid, tag, effect)) = wire::add(packet) {
                self.tag(game, guid, Tag::Server(tag), effect);
            }
        } else if wire::REMOVE.matches(packet) {
            if let Some((guid, tag)) = wire::remove(packet) {
                self.untag(game, guid, Tag::Server(tag));
            }
        } else if wire::SPAWN.matches(packet) {
            for (guid, i, effect) in
                wire::spawn(packet).into_iter().flat_map(|(guid, all)| (0..).zip(all).map(move |(i, effect)| (guid, i, effect)))
            {
                self.tag(game, guid, Tag::Spawn(i), effect);
            }
        } else if wire::LEVEL.matches(packet) {
            game.cast.effects.play(LEVEL_UP, On::Me);
        } else if let Some((guid, effect, delay)) = wire::gone(packet)
            && let Some(at) = game.person(guid).map(|person| person.feet)
        {
            game.cast.effects.play_timed(effect, On::Place(at), delay, None);
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        match event {
            Event::Zone(_) => {
                self.tags.clear();
                for (slot, effect) in self.worn.clone() {
                    self.tag(game, game.me(), Tag::Worn(slot), effect);
                }
            }
            // A new look: what it wears may shine. The server's own tags stay.
            Event::Own(actor) | Event::Added(actor) => {
                self.untag_all(game, actor.guid, |tag| !matches!(tag, Tag::Server(_)));
                if matches!(event, Event::Own(_)) {
                    self.worn = actor.attachments.iter().map(|worn| (worn.slot, worn.composite_effect_id)).collect();
                }
                for worn in &actor.attachments {
                    self.tag(game, actor.guid, Tag::Worn(worn.slot), worn.composite_effect_id);
                }
            }
            Event::Removed { guid } => self.untag_all(game, *guid, |_| true),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.tags.clear();
        self.worn.clear();
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Effects", icon: Icon::file("icon_abil_wizard_sparkler_64.dds"), screen: WISHES })
    }

    fn screen(&mut self, game: &mut Game, name: &'static str, ui: &mut Ui) {
        if name == WISHES {
            let wishes = &mut game.cast.effects.wishes;
            let on = wishes.fewer_flashes();
            let mut body = ui.window("Effects", Vec2::new(420.0, 220.0));
            let mut row = body.top(ROW);
            body.top(GAP);
            if ui.button(row.right(90.0), if on { "On" } else { "Off" }) {
                wishes.set_fewer_flashes(!on);
            }
            ui.text(row, WHITE, "Fewer flashes");
            ui.paragraph(body, FAINT, "Dims bright effects, lets them appear softly and keeps them from repeating quickly.");
            return;
        }
        let mut body = ui.window("Test effects", Vec2::new(420.0, 250.0));
        ui.field("effects.number", body.top(ROW), &mut self.number, "Number", 8);
        body.top(GAP);
        let id = self.number.trim().parse().unwrap_or(0);
        let title = game.cast.effects.title(id).unwrap_or("no such effect").to_owned();
        ui.paragraph(body, FAINT, &title);
        body.top(ROW);
        let mut row = body.top(ROW);
        let (sin, cos) = game.desk.follow.yaw.sin_cos();
        let ahead = game.player.feet + Vec3::new(cos, 0.0, sin) * 3.0;
        let selected = game.desk.selected;
        for (label, on) in [("On me", Some(On::Me)), ("Ahead", Some(On::Place(ahead))), ("On them", selected.map(On::Actor))] {
            if ui.button_if(on.is_some(), row.left(120.0), label)
                && let Some(on) = on
            {
                game.cast.effects.stop(self.test);
                self.test = game.cast.effects.play(id, on);
                game.close("main");
            }
            row.left(GAP);
        }
        body.top(GAP);
        if ui.button(body.top(ROW).left(120.0), "Stop") {
            game.cast.effects.stop(self.test);
            game.close("main");
        }
    }
}
