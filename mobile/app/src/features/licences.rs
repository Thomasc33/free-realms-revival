//! What the app is made of, and under which terms: the project's own licence and those of everything in it.
use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::WHITE,
    icons::Icon,
    ui::{FAINT, GAP, ROW, Ui},
};
use glam::Vec2;

const SCREEN: &str = "licences";
const SOURCE: &str = "Free software; its source: github.com/Thomasc33/free-realms-revival";
/// The commit, as `android/build.py` and `ios/build.sh` say it, with "-changed" when the files were not those of it.
const COMMIT: Option<&str> = option_env!("FREEREALMS_COMMIT");
/// Written by `packaging/licenses.py phone` from `Cargo.lock`.
const LIBRARIES: &str = include_str!("../../../../packaging/licenses/THIRD-PARTY-LICENSES-phone.txt");
const OURS: [(&str, &str); 3] = [
    ("Free Realms Revival: AGPL 3.0", include_str!("../../../../LICENSE")),
    ("Whose work it builds on", include_str!("../../../../NOTICE")),
    ("Apache License 2.0", include_str!("../../../../LICENSE-Apache-2.0.txt")),
];
/// (R) The letters of a text, small enough that most of its own lines fit, and the height of a line.
const LETTERS: f32 = 12.0;
const LINE: f32 = LETTERS * 1.35;

#[derive(Default)]
pub struct Licences {
    /// Title and text; empty while the screen is closed.
    all: Vec<(&'static str, &'static str)>,
    chosen: usize,
    /// The chosen text in lines, and for which one and what width.
    lines: Vec<String>,
    laid: Option<(usize, f32)>,
}

/// The parts of [`LIBRARIES`]: before each is its title, between two rulers.
fn parts(list: &'static str) -> Vec<(&'static str, &'static str)> {
    let ruler = |line: &str| line.len() > 70 && line.bytes().all(|b| b == b'-');
    let mut starts = Vec::new();
    let mut at = 0;
    // The last three lines: where each begins, and what it says.
    let mut last = [(0, ""); 3];
    for line in list.split_inclusive('\n') {
        last = [last[1], last[2], (at, line.trim_end())];
        at += line.len();
        if ruler(last[0].1) && ruler(last[2].1) && !last[1].1.is_empty() && !ruler(last[1].1) {
            starts.push((last[0].0, last[1].1, at));
        }
    }
    let first = starts.first().map_or(list.len(), |start| start.0);
    let mut parts = vec![("The libraries in the app", &list[..first])];
    for (i, (_, title, from)) in starts.iter().enumerate() {
        let to = starts.get(i + 1).map_or(list.len(), |next| next.0);
        parts.push((title, &list[*from..to]));
    }
    parts
}

/// Which source this very app is made of.
fn version(commit: Option<&str>) -> String {
    let built = match commit.map(|commit| (commit, commit.strip_suffix("-changed"))) {
        None => "development build".into(),
        Some((_, Some(commit))) => format!("built from commit {commit} with changes that are not in it"),
        Some((commit, None)) => format!("built from commit {commit}"),
    };
    format!("Version {}, {built}", env!("CARGO_PKG_VERSION"))
}

impl Feature for Licences {
    fn name(&self) -> &'static str {
        "licences"
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Licences", icon: Icon::file("icon_book_open_64.dds"), screen: SCREEN })
    }

    fn screen(&mut self, _: &mut Game, _: &'static str, ui: &mut Ui) {
        if self.all.is_empty() {
            self.all = OURS.into_iter().chain(parts(LIBRARIES)).collect();
        }
        let mut body = ui.window("Licences", Vec2::new(760.0, 440.0));
        ui.text(body.top(20.0), FAINT, SOURCE);
        ui.text(body.top(20.0), FAINT, &version(COMMIT));
        body.top(GAP);
        let side = body.left(body.size().x * 0.3);
        body.left(GAP);
        ui.list("licences", side, self.all.len(), ROW, |ui, i, rect| {
            if ui.item(rect, None, self.all[i].0, if i == self.chosen { ">" } else { "" }) {
                self.chosen = i;
            }
        });
        // The scroll bar takes some of the width.
        let wide = body.size().x - 8.0;
        if self.laid != Some((self.chosen, wide)) {
            self.laid = Some((self.chosen, wide));
            let (title, text) = self.all[self.chosen];
            self.lines = ui.hud.wrap(Face::Body, LETTERS, &format!("{title}\n\n{}", text.trim()), wide);
        }
        ui.list(&format!("licences.{}", self.chosen), body, self.lines.len(), LINE, |ui, i, rect| {
            ui.line(rect, Face::Body, LETTERS, WHITE, &self.lines[i], 0.0);
        });
    }

    fn closed(&mut self, _: &mut Game, _: &'static str) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_has_its_terms_on_the_screen() {
        let parts = parts(LIBRARIES);
        assert!(parts.len() > 100 && parts.iter().all(|(title, text)| !title.is_empty() && text.len() > 40));
        let titles: String = parts[1..].iter().map(|(title, _)| format!("{title}, ")).collect();
        let list = parts[0].1.lines().filter(|line| line.contains(". https://"));
        let names: Vec<&str> = list.filter_map(|line| line.split(": ").next()).collect();
        assert!(names.len() > 300);
        for name in names {
            assert!(titles.contains(&format!("{name}, ")), "{name}");
        }
        assert!(version(None).ends_with("development build"));
        assert!(version(Some("1a2b")).ends_with("built from commit 1a2b"));
        assert!(version(Some("1a2b-changed")).ends_with("commit 1a2b with changes that are not in it"));
        // The font in the Flash library, and Rust's own.
        for words in ["Noto Sans", "SIL Open Font License", "The Rust standard library"] {
            assert!(LIBRARIES.contains(words), "{words}");
        }
    }
}
