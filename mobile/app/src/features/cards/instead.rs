//! Cards that step in when something is about to happen to a creature: their sentences, and the moment in which
//! they are asked. What is about to happen waits as a job of its own until each of them has had its say.
use super::{
    effects::asks,
    phrases::noun,
    rules::{Ask, Duel, Id, Job},
    words::{Ability, Cost, Do, ME, Pick, Sort, State, When, Who, sentences},
};

/// What is about to happen to a creature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before {
    Destroyed,
    Stunned,
    Attacked,
    /// Another of its side takes its place.
    Chased,
}

/// The same with all that is needed to let it happen after all.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fate {
    Destroyed(usize),
    Stunned(usize),
    /// By this one, whom that zaps or not.
    Attack(usize, bool),
    /// This one is played into a column; it is destroyed at the end of the turn or not.
    Enter(usize, usize, bool),
}

/// `one of your creatures is about to be destroyed, you may turn me face down. if you do, ...`, after its "when".
pub fn before(line: &str) -> Option<Ability> {
    let (what, then) = line.split_once(", ")?;
    let (before, who) = match what {
        "you're about to chase me" => (Before::Chased, ME),
        "you're about to chase a creature" => (Before::Chased, Who::new(Pick::One, true)),
        what => {
            let (whom, verb) = what.split_once(" about to be ")?;
            let before = match verb {
                "destroyed" => Before::Destroyed,
                "stunned" => Before::Stunned,
                "attacked" => Before::Attacked,
                _ => return None,
            };
            let who = if whom == "i'm" { ME } else { noun(whom.strip_suffix(" is")?)? };
            // "Your attacking creature" is that one, "your creature" any.
            (before, who)
        }
    };
    let (only, then) = match then.strip_prefix("if i'm not stunned, ") {
        Some(rest) => (vec![Who { awake: true, ..ME }], rest),
        None => (Vec::new(), then),
    };
    // It is said of all but the attack that this happens "instead".
    if then.contains("instead") == (before == Before::Attacked) {
        return None;
    }
    let then = then.replace(" instead", "");
    let then = [("stun it", "stun that creature"), ("destroy it", "destroy that creature"), ("zap it", "zap that creature")]
        .iter()
        .fold(then, |then, (it, that)| if then.ends_with(it) { then.replace(it, that) } else { then });
    let does = sentences(&then, ME)?;
    (does.len() == 1).then(|| Ability { only, ..Ability::new(When::Before(before, who), does) })
}

impl Duel {
    /// To whom it is about to happen.
    fn victim(&self, fate: Fate) -> Option<(Before, Id)> {
        match fate {
            Fate::Destroyed(id) => Some((Before::Destroyed, id)),
            Fate::Stunned(id) => Some((Before::Stunned, id)),
            Fate::Attack(by, _) => Some((Before::Attacked, self.target(by)?)),
            Fate::Enter(by, column, _) => Some((Before::Chased, self.sides[self.things[by].owner].field[column]?)),
        }
    }

    /// The cards that can step in now, and what they do.
    fn helpers(&mut self, what: Before, id: Id, asked: &[Id]) -> Vec<(Id, Do)> {
        let was = self.about.replace(id);
        let mut found = Vec::new();
        for source in self.in_play() {
            for ability in &self.known(source).abilities {
                if let When::Before(before, who) = &ability.when
                    && *before == what
                    && !asked.contains(&source)
                    && self.meant(who, source, id)
                    && self.holds(ability, source)
                    && ability.only.iter().all(|who| self.there(who, source))
                    && let Some(does) = ability.does.first()
                    && self.can_step_in(does, source)
                {
                    found.push((source, does.clone()));
                }
            }
        }
        self.about = was;
        found
    }

    fn can_step_in(&self, does: &Do, source: Id) -> bool {
        let side = self.things[source].owner;
        let Do::May(price, then) = does else { return true };
        self.payable(price, source, side).is_some() && then.iter().all(|does| self.matters(does, source, side))
    }

    /// It happens, unless some card can step in: then that is seen to first.
    pub(super) fn befalls(&mut self, fate: Fate) {
        let Some((what, id)) = self.victim(fate) else { return self.happen(fate) };
        if self.helpers(what, id, &[]).is_empty() {
            return self.happen(fate);
        }
        let side = self.things[id].owner;
        let place = self.column(id);
        self.jobs.push_front(Job { does: Do::Befall(fate), source: id, side, about: Some(id), stood: place, place, done: Vec::new() });
    }

    fn happen(&mut self, fate: Fate) {
        match fate {
            Fate::Destroyed(id) => self.destroyed(id),
            Fate::Stunned(id) => self.stunned(id),
            Fate::Attack(by, zaps) => self.start(by, zaps),
            Fate::Enter(by, column, doomed) => {
                self.entered(by, column);
                if doomed {
                    self.doomed.push(by);
                }
            }
        }
    }

    /// The next card that can step in does, or its side is asked. `job.done` are those that were asked.
    pub(super) fn before(&mut self, fate: Fate, job: &Job) {
        let gone = matches!(fate, Fate::Destroyed(id) | Fate::Stunned(id) if self.column(id).is_none());
        if gone {
            return;
        }
        let next = self.victim(fate).and_then(|(what, id)| Some((id, self.helpers(what, id, &job.done).into_iter().next()?)));
        let Some((id, (source, does))) = next else { return self.happen(fate) };
        let side = self.things[source].owner;
        let place = self.column(id);
        let stood = self.column(source);
        let job = Job { does: does.clone(), source, side, about: Some(id), stood, place, done: job.done.clone() };
        let Do::May(price, then) = does else {
            return self.first(&[does], &job);
        };
        let what = match fate {
            Fate::Destroyed(_) => "is about to be destroyed",
            Fate::Stunned(_) => "is about to be stunned",
            Fate::Attack(..) => "is about to be attacked",
            Fate::Enter(..) => "is about to be chased",
        };
        let Some(from) = self.payable(&price, source, side) else { return };
        let offer = if price.is_empty() { self.offers(&then, &job).into() } else { asks(&price) };
        let what = format!("{} {what}. {offer}", self.known(id).card.title);
        self.ask = Some(Ask { side, from, what: what.into(), optional: true, job: Job { does: Do::Instead(fate, price, then), ..job } });
    }

    /// The side has answered: `None` is no.
    pub(super) fn step_in(&mut self, job: &Job, id: Option<Id>) {
        let Do::Instead(fate, price, then) = &job.does else { return };
        let mut done = job.done.clone();
        done.push(job.source);
        let goes_on = Job { does: Do::Befall(*fate), done, ..job.clone() };
        let Some(id) = id else { return self.jobs.push_front(goes_on) };
        // Whoever stands there then is attacked, and the new one comes all the same.
        if matches!(fate, Fate::Attack(..) | Fate::Enter(..)) {
            self.jobs.push_front(goes_on);
        }
        self.first(then, job);
        price.iter().for_each(|cost| self.pay(cost, job.source, job.side, id));
    }

    pub(super) fn stun(&mut self, id: Id) {
        if self.known(id).cannot_be_stunned {
            return;
        }
        if self.is(id, State::Stunned) { self.stunned(id) } else { self.befalls(Fate::Stunned(id)) }
    }
}

/// Prices that only these cards name.
pub fn cost(text: &str) -> Option<Cost> {
    Some(match text {
        "destroy a card in my score pile" => Cost::Unscore,
        "destroy one of your other resources" => Cost::BreakResource,
        "destroy a card beneath me" => Cost::Unstack(ME),
        "destroy a card from beneath one of your stackers" => Cost::Unstack(Who { sort: Some(Sort::Stacker), ..Who::new(Pick::One, true) }),
        _ => return None,
    })
}
