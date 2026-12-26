//! The last way out of a game. Its own feature shows the Quit button; when that feature has failed and is
//! left out, the app shows "Leave" instead, for as long as the server has the player in the game.
use crate::app::OPEN_WORLD;
use freerealms_net::{
    Event,
    wire::{
        minigame::{self, News, Offer, kind},
        portal,
    },
};

/// (R) Seconds in which the server answers. After them the button is there again.
const ANSWER_S: f32 = 5.0;

#[derive(Default)]
pub struct WayOut {
    /// The features that failed since the game was opened.
    lost: Vec<&'static str>,
    run: Option<Offer>,
    /// The player is on the track of a kart race, which has no [`Offer`].
    race: bool,
    waits: f32,
}

impl WayOut {
    pub fn lost(&mut self, feature: &'static str) {
        self.lost.push(feature);
    }

    pub fn hear(&mut self, event: &Event) {
        match event {
            Event::Zone(zone) => {
                self.race = zone.name.contains("_kt_track");
                // A battle or an arena may be offered before the player is in its place.
                self.run.take_if(|_| zone.id == OPEN_WORLD);
            }
            Event::Packet(packet) => match minigame::news(packet) {
                Some(News::Offer(offer)) if offer.kind != kind::WHEEL => self.run = Some(offer),
                Some(News::Removed(key)) => drop(self.run.take_if(|run| run.key == key)),
                Some(News::BattleEnded) => drop(self.run.take_if(|run| run.battle.is_some())),
                _ => {}
            },
            _ => {}
        }
    }

    /// The connection was lost, and with it whatever was going on.
    pub fn reset(&mut self) {
        *self = Self { lost: std::mem::take(&mut self.lost), ..Self::default() };
    }

    /// Whether the player needs the button now.
    pub fn needed(&mut self, dt: f32) -> bool {
        self.waits = (self.waits - dt).max(0.0);
        let stuck = self.race && self.lost.contains(&"drive") || self.run.is_some() && self.lost.contains(&"movie");
        stuck && self.waits == 0.0
    }

    /// What to send when it is pressed: give up, and close the result that this may lead to.
    pub fn leave(&mut self) -> Vec<Vec<u8>> {
        self.waits = ANSWER_S;
        let run = self.run.iter().flat_map(|run| [minigame::quit(run)].into_iter().chain(minigame::close(run)));
        let race = self.race.then(portal::leave);
        run.chain(race).collect()
    }
}
