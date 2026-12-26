//! Rules of cards in play that change the rules for creatures: who gets ready, who attacks, who dies. Their
//! sentences and what comes of them.
use super::{
    phrases::noun,
    rules::{Duel, Id},
    words::{Do, FOE, ME, Pick, State, Who},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Law {
    /// They do not get ready in the ready phase.
    Asleep(Who),
    /// They are zapped when they are played.
    Sleepy(Who),
    /// Each side gets only one creature ready in its ready phase.
    OneReady,
    /// With somebody in their way they hunt past, and do not attack.
    OnlyHunt(Who),
    NoAttack(Who),
    /// They are not destroyed in a tie.
    Even(Who),
    /// Their power-ups do nothing.
    Mute(Who),
    /// Their hunts score nothing.
    Barren(Who),
}

pub fn sentence(text: &str) -> Option<Vec<Do>> {
    let law = match text {
        "my foe can't be readied during the ready phase" => Law::Asleep(FOE),
        "my foes are played zapped and can't be readied during the ready phase" => {
            return Some(vec![Do::Law(Law::Sleepy(FOE)), Do::Law(Law::Asleep(FOE))]);
        }
        "your opponent's creatures can't be readied during the ready phase" => Law::Asleep(Who::new(Pick::All, false)),
        "your opponent's creatures are played zapped" => Law::Sleepy(Who::new(Pick::All, false)),
        "each player readies only one creature during his ready phase" => Law::OneReady,
        "each of your creatures can hunt (but not attack) if it has a foe" => Law::OnlyHunt(Who::new(Pick::All, true)),
        "your creature's foes can't attack" => Law::NoAttack(Who { opposite: true, ..Who::new(Pick::All, true) }),
        "your creatures aren't destroyed if they tie in a battle" => Law::Even(Who::new(Pick::All, true)),
        "your battling creature isn't destroyed if it ties in the battle" => Law::Even(noun("your battling creature")?),
        "my foe can't use his power-ups" => Law::Mute(FOE),
        "i don't score any cards when i hunt" => Law::Barren(ME),
        _ => return None,
    };
    Some(vec![Do::Law(law)])
}

impl Duel {
    /// Whether one of the rules in play is about this creature.
    fn under(&self, id: Id, whom: impl Fn(&Law) -> Option<Who>) -> bool {
        self.always().any(|(source, does)| match does {
            Do::Law(law) => whom(law).is_some_and(|who| self.meant(&who, source, id)),
            _ => false,
        })
    }

    pub(super) fn asleep(&self, id: Id) -> bool {
        self.under(id, |law| if let Law::Asleep(who) = law { Some(*who) } else { None })
    }

    pub(super) fn sleepy(&self, id: Id) -> bool {
        self.under(id, |law| if let Law::Sleepy(who) = law { Some(*who) } else { None })
    }

    pub(super) fn mute(&self, id: Id) -> bool {
        self.under(id, |law| if let Law::Mute(who) = law { Some(*who) } else { None })
    }

    pub(super) fn barren(&self, id: Id) -> bool {
        self.under(id, |law| if let Law::Barren(who) = law { Some(*who) } else { None })
    }

    /// Whether a tie leaves this one standing, by a rule in play or a trick.
    pub(super) fn even(&self, id: Id) -> bool {
        self.battle.as_ref().is_some_and(|battle| battle.even.contains(&id))
            || self.under(id, |law| if let Law::Even(who) = law { Some(*who) } else { None })
    }

    /// Whom this one could attack.
    pub fn target(&self, id: Id) -> Option<Id> {
        let never = |law: &Law| if let Law::NoAttack(who) | Law::OnlyHunt(who) = law { Some(*who) } else { None };
        self.guard(id).filter(|_| !self.under(id, never))
    }

    /// Whether nobody keeps this one from hunting.
    pub fn hunts_past(&self, id: Id) -> bool {
        self.guard(id).is_none() || self.under(id, |law| if let Law::OnlyHunt(who) = law { Some(*who) } else { None })
    }

    /// Zapped creatures of the side that are kept from getting ready now; one of them may, if `OneReady` holds.
    pub(super) fn kept_zapped(&self, side: usize) -> (Vec<Id>, Vec<Id>) {
        let zapped = self.creatures(side).filter(|id| self.is(*id, State::Zapped) && !self.is(*id, State::Stunned));
        let (asleep, mut rest): (Vec<Id>, Vec<Id>) = zapped.partition(|id| self.asleep(*id));
        let one = self.always().any(|(_, does)| *does == Do::Law(Law::OneReady));
        if !one || rest.len() < 2 {
            rest.clear();
        }
        (asleep, rest)
    }
}

/// The three moments of `zap me >> while i'm zapped, <rule>. when you ready me, turn me face down`.
pub fn as_long_as_zapped(line: &str) -> Option<(&str, &str, &str)> {
    let (action, rest) = line.split_once(" >> while i'm zapped, ")?;
    let (rule, end) = rest.split_once(". when ")?;
    Some((action, rule, end))
}
