//! The part of JavaScript's regular expressions that `relay/rules.json` uses, so that the launcher and the
//! relay read one list of rules. Always as with the flags `imu`; case is ignored for ASCII letters only.
//! A wrong pattern is an error when it is read, never a rule that silently does nothing.

/// More than this for one text means a pattern went wrong; the caller then shows none of the text.
const MAX_STEPS: u64 = 40_000_000;

#[derive(Debug)]
enum Node {
    Set { not: bool, ranges: Vec<(char, char)> },
    Start,
    End,
    Word,
    Seq(Vec<Node>),
    Any(Vec<Node>),
    Group(usize, Box<Node>),
    Look { behind: bool, not: bool, node: Box<Node> },
    Repeat { node: Box<Node>, min: usize, max: usize },
}

#[derive(Debug)]
pub struct Pattern(Node);

/// A match: where it is, and its first group.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub group: Option<(usize, usize)>,
}

struct Reader<'a> {
    text: &'a [char],
    at: usize,
    groups: usize,
}

impl Reader<'_> {
    fn take(&mut self, expected: &str) -> bool {
        let wanted: Vec<char> = expected.chars().collect();
        let found = self.text[self.at..].starts_with(&wanted);
        if found {
            self.at += wanted.len();
        }
        found
    }

    fn next(&mut self) -> Result<char, String> {
        self.at += 1;
        self.text.get(self.at - 1).copied().ok_or_else(|| "ends too early".into())
    }

    fn choice(&mut self) -> Result<Node, String> {
        let mut choices = Vec::new();
        loop {
            let mut parts = Vec::new();
            while self.at < self.text.len() && !matches!(self.text[self.at], '|' | ')') {
                let part = self.part()?;
                parts.push(self.repeated(part)?);
            }
            choices.push(Node::Seq(parts));
            if !self.take("|") {
                break;
            }
        }
        Ok(if choices.len() == 1 { choices.remove(0) } else { Node::Any(choices) })
    }

    fn part(&mut self) -> Result<Node, String> {
        Ok(match self.next()? {
            '^' => Node::Start,
            '$' => Node::End,
            '[' => self.set()?,
            '(' => self.group()?,
            '\\' if self.take("b") => Node::Word,
            '\\' => Node::Set { not: false, ranges: self.escaped()? },
            c @ ('.' | '*' | '+' | '?' | '{' | '}' | ']') => return Err(format!("{c} is not supported here")),
            c => Node::Set { not: false, ranges: vec![(c, c)] },
        })
    }

    fn group(&mut self) -> Result<Node, String> {
        let look = [("?=", false, false), ("?!", false, true), ("?<=", true, false), ("?<!", true, true)];
        let look = look.into_iter().find(|(mark, ..)| self.take(mark));
        let number = if look.is_some() || self.take("?:") {
            0
        } else {
            self.groups += 1;
            self.groups
        };
        let node = Box::new(self.choice()?);
        if !self.take(")") {
            return Err("a group is not closed".into());
        }
        Ok(match look {
            Some((_, behind, not)) => Node::Look { behind, not, node },
            None if number == 0 => *node,
            None => Node::Group(number, node),
        })
    }

    fn repeated(&mut self, node: Node) -> Result<Node, String> {
        let (min, max) = if self.take("*") {
            (0, usize::MAX)
        } else if self.take("+") {
            (1, usize::MAX)
        } else if self.take("?") {
            (0, 1)
        } else if self.take("{") {
            let min = self.number()?;
            let max = match self.take(",") {
                false => min,
                true if self.text.get(self.at) == Some(&'}') => usize::MAX,
                true => self.number()?,
            };
            if !self.take("}") {
                return Err("a count is not closed".into());
            }
            (min, max)
        } else {
            return Ok(node);
        };
        if self.text.get(self.at) == Some(&'?') {
            return Err("lazy repeats are not supported".into());
        }
        Ok(Node::Repeat { node: Box::new(node), min, max })
    }

    fn number(&mut self) -> Result<usize, String> {
        let digits: String = self.text[self.at..].iter().take_while(|c| c.is_ascii_digit()).collect();
        self.at += digits.len();
        digits.parse().map_err(|_| "a count is missing".into())
    }

    fn escaped(&mut self) -> Result<Vec<(char, char)>, String> {
        Ok(match self.next()? {
            'n' => vec![('\n', '\n')],
            't' => vec![('\t', '\t')],
            's' => [(9, 13), (32, 32), (0xa0, 0xa0), (0x1680, 0x1680), (0x2000, 0x200a), (0x2028, 0x2029),
                (0x202f, 0x202f), (0x205f, 0x205f), (0x3000, 0x3000), (0xfeff, 0xfeff)]
                .iter()
                .filter_map(|&(a, b)| Some((char::from_u32(a)?, char::from_u32(b)?)))
                .collect(),
            'u' if self.take("{") => {
                let hex: String = self.text[self.at..].iter().take_while(|c| **c != '}').collect();
                self.at += hex.len() + 1;
                let c = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).ok_or("a bad character code")?;
                vec![(c, c)]
            }
            c if c.is_ascii_punctuation() => vec![(c, c)],
            c => return Err(format!("\\{c} is not supported")),
        })
    }

    fn set(&mut self) -> Result<Node, String> {
        let not = self.take("^");
        let mut ranges = Vec::new();
        while !self.take("]") {
            let one = |reader: &mut Self| match reader.next()? {
                '\\' => reader.escaped(),
                c => Ok(vec![(c, c)]),
            };
            let from = one(self)?;
            let range = self.text.get(self.at) == Some(&'-') && self.text.get(self.at + 1) != Some(&']');
            if range {
                self.at += 1;
                match (from.as_slice(), one(self)?.as_slice()) {
                    ([(a, _)], [(b, _)]) if a <= b => ranges.push((*a, *b)),
                    _ => return Err("a bad range".into()),
                }
            } else {
                ranges.extend(from);
            }
        }
        Ok(Node::Set { not, ranges })
    }
}

/// What follows a node: `None` is the end of the pattern.
struct Next<'a> {
    then: Then<'a>,
    after: Option<&'a Next<'a>>,
}

enum Then<'a> {
    Seq(&'a [Node]),
    Close(usize, usize),
    Again { node: &'a Node, min: usize, max: usize, from: usize, needed: bool },
    Until(usize),
}

struct Run<'t> {
    text: &'t [char],
    group: Option<(usize, usize)>,
    steps: u64,
}

fn word(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
}

fn holds(not: bool, ranges: &[(char, char)], c: char) -> bool {
    let inside = |c: char| ranges.iter().any(|&(a, b)| a <= c && c <= b);
    (inside(c) || inside(c.to_ascii_lowercase()) || inside(c.to_ascii_uppercase())) != not
}

impl Run<'_> {
    fn next(&mut self, at: usize, next: Option<&Next>) -> Option<usize> {
        let Some(next) = next else {
            return Some(at);
        };
        match next.then {
            Then::Seq([]) => self.next(at, next.after),
            Then::Seq([node, rest @ ..]) => {
                self.node(node, at, Some(&Next { then: Then::Seq(rest), after: next.after }))
            }
            Then::Close(number, from) => {
                let before = self.group;
                if number == 1 {
                    self.group = Some((from, at));
                }
                let end = self.next(at, next.after);
                if end.is_none() {
                    self.group = before;
                }
                end
            }
            Then::Again { from, needed: false, .. } if from == at => None, // an empty round leads nowhere
            Then::Again { node, min, max, .. } => self.repeat(node, min, max, at, next.after),
            Then::Until(end) => (at == end).then_some(at),
        }
    }

    fn repeat(&mut self, node: &Node, min: usize, max: usize, at: usize, next: Option<&Next>) -> Option<usize> {
        if max > 0 {
            let left = max - usize::from(max != usize::MAX);
            let again = Then::Again { node, min: min.saturating_sub(1), max: left, from: at, needed: min > 0 };
            if let Some(end) = self.node(node, at, Some(&Next { then: again, after: next })) {
                return Some(end);
            }
        }
        if min == 0 { self.next(at, next) } else { None }
    }

    fn node(&mut self, node: &Node, at: usize, next: Option<&Next>) -> Option<usize> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return None;
        }
        match node {
            Node::Set { not, ranges } => {
                let c = *self.text.get(at)?;
                if holds(*not, ranges, c) { self.next(at + 1, next) } else { None }
            }
            Node::Start if at == 0 || self.text[at - 1] == '\n' => self.next(at, next),
            Node::End if self.text.get(at).is_none_or(|c| *c == '\n') => self.next(at, next),
            Node::Word if word(self.text.get(at)) != (at > 0 && word(self.text.get(at - 1))) => self.next(at, next),
            Node::Start | Node::End | Node::Word => None,
            Node::Seq(parts) => self.next(at, Some(&Next { then: Then::Seq(parts), after: next })),
            Node::Any(choices) => choices.iter().find_map(|choice| self.node(choice, at, next)),
            Node::Group(number, node) => {
                self.node(node, at, Some(&Next { then: Then::Close(*number, at), after: next }))
            }
            Node::Look { behind, not, node } => {
                let found = if *behind {
                    // Every look behind in the rules is one character.
                    at > 0 && self.node(node, at - 1, Some(&Next { then: Then::Until(at), after: None })).is_some()
                } else {
                    self.node(node, at, None).is_some()
                };
                if found != *not { self.next(at, next) } else { None }
            }
            // One character at a time needs no recursion, however long the text.
            Node::Repeat { node, min, max } if matches!(**node, Node::Set { .. }) => {
                let Node::Set { not, ranges } = &**node else {
                    return None;
                };
                let most = self.text[at..].iter().take(*max).take_while(|c| holds(*not, ranges, **c)).count();
                self.steps += most as u64;
                (*min..=most).rev().find_map(|count| self.next(at + count, next))
            }
            Node::Repeat { node, min, max } => self.repeat(node, *min, *max, at, next),
        }
    }
}

impl Pattern {
    pub fn new(text: &str) -> Result<Self, String> {
        let text: Vec<char> = text.chars().collect();
        let mut reader = Reader { text: &text, at: 0, groups: 0 };
        let node = reader.choice()?;
        if reader.at != text.len() {
            return Err("a ) too many".into());
        }
        Ok(Self(node))
    }

    /// Every match from left to right, or `None` when it takes too long.
    pub fn all(&self, text: &[char]) -> Option<Vec<Found>> {
        let mut run = Run { text, group: None, steps: 0 };
        let (mut found, mut at) = (Vec::new(), 0);
        while at < text.len() {
            run.group = None;
            match run.node(&self.0, at, None) {
                Some(end) if end > at => {
                    found.push(Found { start: at, end, group: run.group });
                    at = end;
                }
                _ => at += 1,
            }
        }
        (run.steps <= MAX_STEPS).then_some(found)
    }

    pub fn is_in(&self, text: &[char]) -> bool {
        self.all(text).is_none_or(|found| !found.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(pattern: &str, text: &str) -> Option<String> {
        let text: Vec<char> = text.chars().collect();
        let found = Pattern::new(pattern).unwrap().all(&text).unwrap();
        found.first().map(|f| text[f.start..f.end].iter().collect())
    }

    #[test]
    fn it_matches_as_javascript_does() {
        for (pattern, text, expected) in [
            ("a{2,3}", "aaaa", Some("aaa")),
            ("(?:ab|a)(?:c|bcd)", "abcd", Some("abc")),
            ("(?:a|ab){1,3}c", "xababc", Some("ababc")),
            ("^b[^\\n]*$", "a\nbcd\ne", Some("bcd")),
            ("\\bcat\\b", "concat Cat", Some("Cat")),
            ("(?<![0-9])[0-9]{2}(?![0-9])", "123 45", Some("45")),
            ("[a-c-]+", "x-a-B", Some("-a-B")),
            ("(?:a?){3}b", "aab", Some("aab")),
            ("\\u{E9}\\s", "é\u{a0}", Some("é\u{a0}")),
            ("a(?=b)", "ac", None),
        ] {
            assert_eq!(first(pattern, text).as_deref(), expected, "{pattern} in {text}");
        }
        for bad in ["a+?", "(a", "a)", ".", "\\d", "[z-a]", "a{"] {
            assert!(Pattern::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pattern_that_takes_for_ever_is_stopped() {
        let text = vec!['a'; 40];
        assert!(Pattern::new("(?:(?:a|a){1,40}){1,40}b").unwrap().all(&text).is_none());
    }
}
