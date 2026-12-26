//! Friends, the group, who is near, and whom the player does not want to hear.
use super::{Sure, Tell};
use crate::{
    feature::Game,
    ui::{Entry, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::wire::{
    server::name_filter::star,
    social::{self, Friend, Mate, Name, News},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Circle {
    pub friends: Vec<Friend>,
    /// The first one leads (R).
    pub group: Vec<Mate>,
    /// The server keeps these: their lines, whispers and invitations do not come.
    pub ignored: BTreeMap<u64, String>,
    /// These only this device hides, in one world: a lost connection must not end it.
    pub muted: BTreeMap<u64, String>,
    /// The identity of that world.
    world: Option<[u8; 32]>,
    /// The players in sight.
    pub near: BTreeSet<u64>,
    tab: usize,
    name: String,
}

impl Circle {
    pub fn friend(&self, guid: u64) -> Option<&Friend> {
        self.friends.iter().find(|friend| friend.guid == guid)
    }

    pub fn grouped(&self) -> bool {
        self.group.len() > 1
    }

    pub fn leads(&self, guid: u64) -> bool {
        self.grouped() && self.group[0].guid == guid
    }

    pub fn in_group(&self, guid: u64) -> bool {
        self.grouped() && self.group.iter().any(|mate| mate.guid == guid)
    }

    pub fn hides(&self, guid: u64) -> bool {
        self.muted.contains_key(&guid) || self.ignored.contains_key(&guid)
    }

    /// The connection is gone. Only what the server does not know stays.
    pub fn reset(&mut self) {
        *self = Self { muted: std::mem::take(&mut self.muted), world: self.world, ..Self::default() };
    }

    /// The player is in this world now. In another one, then true, the same number is somebody else.
    pub fn arrive(&mut self, world: [u8; 32]) -> bool {
        let other = self.world.replace(world) != Some(world);
        if other {
            self.muted.clear();
        }
        other
    }

    /// Take in what the server said. Gives words for the player.
    pub fn hear(&mut self, news: &News, me: u64) -> Option<String> {
        match news {
            News::Friends(friends) => self.friends.clone_from(friends),
            News::FriendAdded(friend) => {
                let known = self.friend(friend.guid).is_some();
                self.friends.retain(|one| one.guid != friend.guid);
                self.friends.push(friend.clone());
                // Both hear this one; the result goes only to the one who asked.
                return (!known).then(|| format!("You and {} are friends now.", friend.name.shown()));
            }
            News::FriendRemoved(guid) => self.friends.retain(|one| one.guid != *guid),
            News::FriendOnline(guid) | News::FriendOffline(guid) => {
                let online = matches!(news, News::FriendOnline(_));
                let friend = self.friends.iter_mut().find(|one| one.guid == *guid)?;
                if std::mem::replace(&mut friend.online, online) != online {
                    let what = if online { "is here now." } else { "has left." };
                    return Some(format!("Your friend {} {what}", friend.name.shown()));
                }
            }
            News::FriendResult { code, name } => {
                let name = name.shown();
                return Some(match code {
                    2 => format!("{name} does not want to be friends."),
                    3 => format!("{name} did not answer."),
                    5 => format!("You asked {name} to be your friend."),
                    6 => format!("{name} is not here now."),
                    8 => format!("You already asked {name}. Wait for the answer."),
                    _ => return None,
                });
            }
            News::Ignored(rows) => self.ignored = rows.iter().cloned().collect(),
            News::IgnoreAdded(guid, name) => {
                self.ignored.insert(*guid, name.clone());
                return Some(format!("You ignore {} now.", star(name)));
            }
            News::IgnoreRemoved(guid) => {
                let name = self.ignored.remove(guid)?;
                return Some(format!("You hear {} again.", star(&name)));
            }
            News::Group(mates) => self.group.clone_from(mates),
            News::GroupLeft(mate) | News::GroupRemoved(mate) => {
                let was = self.grouped();
                let left = matches!(news, News::GroupLeft(_));
                if mate.guid == me {
                    self.group.clear();
                    let words = if left { "You left the group." } else { "You were taken out of the group." };
                    return was.then(|| words.into());
                }
                self.group.retain(|one| one.guid != mate.guid);
                return Some(format!("{} is no longer in the group.", mate.name.shown()));
            }
            News::GroupAnswer { name, yes } => {
                let what = if *yes { "joined the group." } else { "does not want to join the group." };
                return Some(format!("{} {what}", name.shown()));
            }
            News::GroupResult { kind, code } => {
                let words = match (kind, code) {
                    (2, 0) => "The invitation is on its way.",
                    (2, 1) => "There is nobody of this name here now.",
                    (2, 2) => "This player cannot be invited.",
                    (2, 3) => "This player is in a group already.",
                    (2, 4) => "Somebody else has just invited this player.",
                    (2, 5) => "Only the leader of the group can invite.",
                    (2, 6) => "You already invited this player.",
                    (2, 7) | (5, 2) => "The group is full.",
                    (5, 1) => "This group is not there any more.",
                    (5, 3) => "The invitation has run out.",
                    (7, 1) => "You are not in a group.",
                    (7, 2) => "Only the leader can take somebody out.",
                    (7, 3) => "This player is not in your group.",
                    _ => return None,
                };
                return Some(words.into());
            }
            _ => {}
        }
        None
    }

    pub fn screen(&mut self, game: &mut Game, ui: &mut Ui, tell: &mut Tell) {
        let mut body = ui.window("Friends", super::GRID);
        ui.tabs(body.top(ROW), &["Near", "Friends", "Group", "Not heard"], &mut self.tab);
        body.top(GAP);
        let mut foot = body.bottom(ROW);
        body.bottom(GAP);
        // A name, a word about them, their guid.
        let mut rows: Vec<(u64, String, &str)> = Vec::new();
        let empty = match self.tab {
            0 => {
                let near = self.near.iter().filter_map(|guid| game.person(*guid));
                let mut near: Vec<_> = near.map(|one| (one.feet.distance(game.player.feet), one)).collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                rows.extend(near.iter().map(|(_, one)| (one.actor.guid, one.actor.name.clone(), "near")));
                "No other player is near you."
            }
            1 => {
                rows.extend(self.friends.iter().map(|one| (one.guid, one.name.whole(), if one.online { "here" } else { "away" })));
                rows.sort_by(|a, b| (b.2, &a.1).cmp(&(a.2, &b.1)));
                "You have no friends in this world yet. Write a name below, or tap a player."
            }
            2 => {
                if self.grouped() {
                    let mates = self.group.iter().enumerate();
                    rows.extend(mates.map(|(i, one)| (one.guid, one.name.whole(), if i == 0 { "leads" } else { "" })));
                }
                "You are not in a group. Write a name below to invite somebody."
            }
            _ => {
                rows.extend(self.ignored.iter().map(|(guid, name)| (*guid, name.clone(), "ignored")));
                let muted = self.muted.iter().filter(|(guid, _)| !self.ignored.contains_key(guid));
                rows.extend(muted.map(|(guid, name)| (*guid, name.clone(), "muted")));
                "You hear everybody. Tap a player to mute or ignore them."
            }
        };
        if rows.is_empty() {
            ui.paragraph(body, FAINT, empty);
        }
        ui.list("social.people", body, rows.len(), ROW + 2.0, |ui, i, row| {
            let (guid, name, what) = &rows[i];
            if ui.item(row, None, &star(name), what) && *guid != game.me() {
                *tell = Tell::About(*guid, name.clone());
            }
        });
        if !matches!(self.tab, 1 | 2) {
            return;
        }
        let me = game.me();
        if self.tab == 2 && self.grouped() {
            if ui.button(foot.left(140.0), "Leave the group") {
                *tell = Tell::Sure(Sure::new("Leave the group?", "The others stay in it.", "Leave", social::leave_group(me)));
            }
            foot.left(GAP);
            if !self.leads(me) {
                ui.text(foot, FAINT, "Only the leader can invite.");
                return;
            }
        }
        let ask = foot.right(150.0);
        foot.right(GAP);
        let done = ui.entry("social.name", foot, &mut self.name, "First and last name", 70, (Entry::Word, TEXT));
        let ready = !self.name.trim().is_empty();
        let label = if self.tab == 1 { "Ask to be friends" } else { "Invite" };
        if ui.button_if(ready, ask, label) || done && ready {
            let name = std::mem::take(&mut self.name);
            game.send(&if self.tab == 1 {
                social::add_friend(name.trim())
            } else {
                social::invite_to_group(&Name::split(&name))
            });
        }
    }

    /// Words for the screen about one player.
    pub fn standing(&self, guid: u64) -> String {
        let mut words = Vec::new();
        if let Some(friend) = self.friend(guid) {
            words.push(if friend.online { "your friend, here now" } else { "your friend, away" });
        }
        if self.in_group(guid) {
            words.push("in your group");
        }
        if self.ignored.contains_key(&guid) {
            words.push("ignored");
        } else if self.muted.contains_key(&guid) {
            words.push("muted");
        }
        words.join(", ")
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friends_and_groups_follow_the_server() {
        let mut circle = Circle::default();
        let name = Name::split("Rowan Fern");
        circle.hear(&News::FriendAdded(Friend { guid: 7, name: name.clone(), online: false }), 1);
        assert!(circle.hear(&News::FriendOnline(7), 1).unwrap().contains("Rowan Fern is here"));
        assert_eq!(circle.hear(&News::FriendOnline(7), 1), None, "said once");
        let mates = [1, 7, 9].map(|guid| Mate { guid, name: name.clone() }).to_vec();
        circle.hear(&News::Group(mates.clone()), 1);
        assert!(circle.leads(1) && circle.in_group(7) && circle.standing(7).contains("group"));
        circle.hear(&News::GroupLeft(mates[1].clone()), 1);
        assert!(!circle.in_group(7));
        circle.hear(&News::GroupRemoved(mates[0].clone()), 1);
        assert!(!circle.grouped());
        circle.hear(&News::Group(mates[..1].to_vec()), 1);
        assert!(!circle.grouped(), "alone is no group");
    }

    #[test]
    fn mute_outlives_a_lost_connection_but_not_the_world() {
        let mut circle = Circle::default();
        circle.arrive([1; 32]);
        circle.muted.insert(7, "Rowan Fern".into());
        circle.reset();
        circle.arrive([1; 32]);
        assert!(circle.hides(7));
        circle.reset();
        circle.arrive([2; 32]);
        assert!(!circle.hides(7));
    }
}
