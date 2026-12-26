//! The invitation of a group to its battle. The card, the goals, the way out and the result of a battle
//! are the windows that all games share, see `movie::lifecycle`.
use crate::{
    feature::{Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    ui::{GAP, ROW, Ui},
};
use freerealms_net::{
    text,
    wire::{
        Op,
        encounter::{self, Invite},
    },
};
use glam::Vec2;

const INVITE: &str = "invite";
/// (R) No invitation waits longer than this.
const MOST_S: i32 = 120;

#[derive(Default)]
pub struct Encounter {
    /// The invitation, and until when it can be answered.
    invite: Option<(Invite, f32)>,
}

impl Encounter {
    fn answer(&mut self, game: &mut Game, join: bool) {
        if self.invite.take().is_some() {
            game.send(&encounter::answer(game.me(), join));
        }
        game.close(INVITE);
    }
}

impl Feature for Encounter {
    fn name(&self) -> &'static str {
        "encounter"
    }

    fn wants(&self) -> &'static [Op] {
        &[encounter::INVITED]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        let Some(invite) = encounter::read(packet) else { return };
        if invite.countdown > 0 {
            let until = game.time + invite.countdown.min(MOST_S) as f32;
            self.invite = Some((invite, until));
            game.open_beside(INVITE);
        } else {
            self.invite = None;
            game.close(INVITE);
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        if self.invite.as_ref().is_some_and(|(_, until)| game.time > *until) {
            self.invite = None;
            game.close(INVITE);
        }
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        let Some((invite, until)) = &self.invite else { return game.close(INVITE) };
        let battle = text(invite.title_id).unwrap_or_else(|| "a battle".into());
        let who = game.person(invite.inviter).map_or_else(|| "Your group".into(), |person| person.actor.shown());
        let said = format!("{who} asks you to join: {battle}");
        let title = format!("Join the battle? ({:.0})", (until - game.time).max(0.0));
        let safe = ui.safe();
        let frame = Rect::around(safe.center(), Vec2::new(safe.size().x.min(420.0), 150.0));
        ui.panel(frame);
        let mut body = frame.shrink(14.0);
        let mut buttons = body.bottom(ROW);
        ui.line(body.top(28.0), Face::Title, 20.0, GOLD, &title, 0.5);
        ui.line(body, Face::Body, 15.0, WHITE, &said, 0.5);
        let half = (buttons.size().x - GAP) * 0.5;
        if ui.button(buttons.left(half), "Join") {
            self.answer(game, true);
        }
        buttons.left(GAP);
        if ui.button(buttons, "No") {
            self.answer(game, false);
        }
    }

    fn closed(&mut self, game: &mut Game, _: &'static str) {
        if !game.is_open(INVITE) {
            self.answer(game, false);
        }
    }
}
