//! Reading and writing: what is said around the player and in the server's channels.
use super::Tell;
use crate::{
    feature::Game,
    hud::{GOLD, WHITE},
    ui::{Entry, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::wire::{
    server::name_filter::star,
    social::{self, Channel, Name},
};
use glam::Vec2;
use std::collections::VecDeque;

/// (R) Lines that can be read again.
const KEPT: usize = 120;
/// The server drops the same words said again sooner (`social_chat::CHAT_SPEED_DUP_MS`, and a little).
const AGAIN_S: f32 = 1.2;

/// Size of the chat button.
pub const BUTTON: Vec2 = Vec2::new(84.0, ROW);

/// The channels of the server that work, in the order of the tabs. `Area` is missing: no area of the
/// server has a channel. So is `MembersOnly`: nobody is told whether they are one.
const TABS: [(Channel, &str); 7] = [
    (Channel::Say, "Near"),
    (Channel::Yell, "Zone"),
    (Channel::Trade, "Trade"),
    (Channel::LookingForGroup, "Find group"),
    (Channel::Group, "Group"),
    (Channel::Guild, "Guild"),
    (Channel::Tell, "Whisper"),
];

pub struct Line {
    pub channel: Channel,
    pub from: u64,
    pub name: String,
    /// For a whisper.
    pub to: String,
    /// As it came, for a report. What is shown goes through [`star`]: an older server filters nothing.
    pub text: String,
}

#[derive(Default)]
pub struct Chat {
    lines: VecDeque<Line>,
    pub unread: u32,
    tab: usize,
    text: String,
    /// Whom a whisper is for.
    pub to: String,
    said: Option<(String, f32)>,
    /// Channels switched off here.
    off: Vec<Channel>,
}

impl Chat {
    pub fn hear(&mut self, line: Line) {
        self.lines.push_back(line);
        if self.lines.len() > KEPT {
            self.lines.pop_front();
        }
        self.unread += 1;
    }

    pub fn forget(&mut self, from: u64, name: &str) {
        self.lines.retain(|line| line.from != from && !line.name.eq_ignore_ascii_case(name));
    }

    /// The last thing somebody said, for a report.
    pub fn last_of(&self, guid: u64) -> Option<&str> {
        self.lines.iter().rev().find(|line| line.from == guid).map(|line| line.text.as_str())
    }

    pub fn whisper(&mut self, name: &str) {
        self.to = name.into();
        self.tab = TABS.len() - 1;
    }

    fn shows(channel: Channel, line: &Line) -> bool {
        line.channel == channel || channel == Channel::Tell && line.channel == Channel::Whisper
    }

    pub fn screen(&mut self, game: &mut Game, ui: &mut Ui, guild: u64, grouped: bool, tell: &mut Tell) {
        self.unread = 0;
        // Beside the keyboard there is room for the line and for what was said, but not for the tabs.
        let writing = ui.covered() > 0.0;
        let named = TABS[self.tab.min(TABS.len() - 1)].1;
        let mut body = ui.window(&if writing { format!("Chat: {named}") } else { "Chat".into() }, super::GRID);
        if writing {
            body.max.y = body.max.y.min(ui.open_room().max.y);
        } else {
            ui.tabs(body.top(ROW), &TABS.map(|tab| tab.1), &mut self.tab);
            body.top(GAP);
        }
        let channel = TABS[self.tab.min(TABS.len() - 1)].0;
        let mut write = body.bottom(ROW);
        body.bottom(GAP);
        let missing = match channel {
            Channel::Group if !grouped => Some("You are not in a group. Invite somebody under Friends."),
            Channel::Guild if guild == 0 => Some("You are not in a guild."),
            _ => None,
        };
        let send = write.right(90.0);
        write.right(GAP);
        if !writing && matches!(channel, Channel::Trade | Channel::LookingForGroup) {
            let hears = !self.off.contains(&channel);
            if ui.button(write.left(110.0), if hears { "Switch off" } else { "Switch on" }) {
                if hears {
                    self.off.push(channel);
                } else {
                    self.off.retain(|one| *one != channel);
                }
                game.send(&social::hear(channel, !hears).unwrap_or_default());
            }
            write.left(GAP);
        }
        if channel == Channel::Tell {
            ui.entry("social.to", write.left(190.0), &mut self.to, "To: first and last name", 70, (Entry::Word, TEXT));
            write.left(GAP);
        }
        let done = ui.field("social.line", write, &mut self.text, "Write here", 200);
        let ready = missing.is_none()
            && !self.text.trim().is_empty()
            && (channel != Channel::Tell || !self.to.trim().is_empty());
        if writing && ui.button(send, "Done") {
            ui.stop_writing();
        } else if done && ready {
            self.send(game, channel, guild);
            // The next line follows at once. Return on an empty one ends it, as "Done" does.
            ui.ask_with("social.line", &self.text);
        } else if !writing && ui.button_if(ready, send, "Send") {
            self.send(game, channel, guild);
        }
        if let Some(missing) = missing {
            ui.paragraph(body, FAINT, missing);
            return;
        }
        // The newest is at the top: a finger that opens this need not scroll first.
        let wide = body.size().x - 8.0;
        let shown: Vec<&Line> = self.lines.iter().rev().filter(|line| Self::shows(channel, line)).collect();
        if shown.is_empty() {
            ui.paragraph(body, FAINT, "Nothing was said here yet. Never write your real name, your address or a password.");
        }
        let words: Vec<String> = shown.iter().map(|line| line.words(game.me())).collect();
        let highs: Vec<f32> = words.iter().map(|text| ui.measure(wide - 16.0, text).max(TEXT) + 14.0).collect();
        let place = body;
        ui.scroll("social.lines", body, highs.iter().sum(), |ui, mut content| {
            for ((line, words), high) in shown.iter().zip(&words).zip(&highs) {
                let row = content.top(*high);
                // Only what is in view.
                if row.max.y < place.min.y || row.min.y > place.max.y {
                    continue;
                }
                let own = line.from == game.me();
                if !own && line.from != 0 {
                    // A tap on a line is about whoever said it.
                    if ui.item(row, None, "", "") {
                        *tell = Tell::About(line.from, line.name.clone());
                    }
                }
                ui.paragraph(row.shrink(6.0), if own { GOLD } else { WHITE }, words);
            }
        });
    }

    fn send(&mut self, game: &mut Game, channel: Channel, guild: u64) {
        let text = self.text.trim().to_owned();
        if self.said.as_ref().is_some_and(|(said, at)| *said == text && game.time - at < AGAIN_S) {
            return;
        }
        let to = (channel == Channel::Tell).then(|| Name::split(&self.to));
        let guild = if channel == Channel::Guild { guild } else { 0 };
        if let Some(request) = social::say(channel, to.as_ref(), guild, &text) {
            game.send(&request);
            // The server sends a whisper only to the other player.
            if let Some(to) = to {
                self.hear(Line { channel, from: game.me(), name: String::new(), to: to.whole(), text: text.clone() });
            }
            self.said = Some((text, game.time));
            self.text.clear();
        }
    }
}

impl Line {
    /// How it reads: who, to whom, what.
    fn words(&self, me: u64) -> String {
        let whisper = matches!(self.channel, Channel::Tell | Channel::Whisper);
        let (text, name) = (star(&self.text), star(&self.name));
        match (self.from == me, whisper) {
            (true, true) => format!("You to {}: {text}", star(&self.to)),
            (true, false) => format!("You: {text}"),
            (false, true) => format!("{name} to you: {text}"),
            (false, false) => format!("{name}: {text}"),
        }
    }

    /// With its channel, for the lines over the world.
    pub fn over_world(&self, me: u64) -> String {
        let tab = TABS.iter().find(|tab| tab.0 == self.channel && tab.0 != Channel::Say && tab.0 != Channel::Tell);
        match tab {
            Some((_, name)) => format!("[{name}] {}", self.words(me)),
            None => self.words(me),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_player_is_gone_from_the_lines() {
        let mut chat = Chat::default();
        for i in 0..200u64 {
            let line = Line { channel: Channel::Say, from: i % 2, name: format!("P{}", i % 2), to: String::new(), text: i.to_string() };
            chat.hear(line);
        }
        assert_eq!((chat.lines.len(), chat.last_of(1)), (KEPT, Some("199")));
        chat.forget(1, "P1");
        assert!(chat.lines.iter().all(|line| line.from == 0) && chat.last_of(1).is_none());
        assert_eq!(chat.lines[0].over_world(5), "P0: 80");
    }

    #[test]
    fn a_listed_word_is_starred_but_a_report_quotes_it() {
        let mut chat = Chat::default();
        let line = Line { channel: Channel::Say, from: 1, name: "P1".into(), to: String::new(), text: "holy shit, hello".into() };
        assert_eq!(line.over_world(5), "P1: holy ****, hello");
        chat.hear(line);
        assert_eq!(chat.last_of(1), Some("holy shit, hello"));
    }
}
