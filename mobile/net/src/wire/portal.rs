//! The Games list (167, service 1), why a game cannot be entered (147/2), and the daily wheel, which is
//! a small minigame of its own (143/1, 26/11, 39/x). Layouts: `osfr_tools::{activity_portal,
//! daily_wheel, minigame}`.
use super::{Op, Reader, Writer};

pub const GAMES: Op = Op::Byte(167, 1);
pub const REFUSED: Op = Op::Byte(147, 2);
pub const SPINS: Op = Op::Byte(143, 1);
/// The offer of a run, a line to its movie, and its end.
pub const OFFERED: Op = Op::Byte(39, 16);
pub const LINE: Op = Op::Byte(39, 14);
pub const OVER: Op = Op::Byte(39, 19);

/// The wheel's activity in the Games list, which is also its row of `MiniGameData.txt`.
pub const WHEEL: i32 = 8;

const MOST: u32 = 2048;
const MAX_LINE: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub id: i32,
    /// A row of `ActivityCategories.txt`; 99 shows nowhere.
    pub category: i32,
    pub name: i32,
    pub about: i32,
    /// 1 for the world's activities, 2 for minigames.
    pub entry: i32,
    pub open: bool,
    pub members: bool,
    pub picture: String,
    pub thumb: String,
    pub difficulty: i32,
    /// The row of `MiniGameData.txt` for a minigame.
    pub content: i32,
}

/// The kind of entry this list replaces, and its rows.
pub fn games(message: &[u8]) -> Option<(i32, Vec<Activity>)> {
    let mut r = Reader(message.get(4..).filter(|_| GAMES.matches(message) && message.get(3) == Some(&1))?);
    let entry = r.i32()?;
    let count = r.u32().filter(|count| *count <= MOST)?;
    let row = |_| {
        let id = r.i32()?;
        r.skip(4)?;
        let category = r.i32()?;
        r.skip(8)?;
        let (shown, shown_about, name, about) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
        let entry = r.i32()?;
        let open = r.take(1)?[0] != 0;
        r.skip(4)?;
        let windows = r.u32().filter(|count| *count <= 64)?;
        r.skip(windows as usize * 33 + 4)?;
        let members = r.take(1)?[0] != 0;
        let (picture, thumb) = (r.word()?, r.word()?);
        let (difficulty, content) = (r.i32()?, r.i32()?);
        r.skip(8)?;
        let either = |first: i32, second: i32| if first > 0 { first } else { second };
        // What is shown is one name for all games of a kind, such as "Battle"; the game's own says which.
        let (name, about) = (either(name, shown), either(about, shown_about));
        Some(Activity { id, category, name, about, entry, open, members, picture, thumb, difficulty, content })
    };
    Some((entry, (0..count).map(row).collect::<Option<_>>()?))
}

/// Play a game of the list.
pub fn play(id: i32) -> Vec<u8> {
    Writer::family(167).u8(1).u8(2).i32(id).u32(0).done()
}

/// Ask for the list again.
pub fn refresh() -> Vec<u8> {
    Writer::family(167).u8(1).u8(4).done()
}

/// The text that says why.
pub fn refused(message: &[u8]) -> Option<i32> {
    Reader(message.get(3..).filter(|_| REFUSED.matches(message))?).i32()
}

/// How many spins are left today, and for how many days in a row there was one.
pub fn spins(message: &[u8]) -> Option<(i32, i32)> {
    let mut r = Reader(message.get(3..).filter(|_| SPINS.matches(message))?);
    (r.i32()? == WHEEL).then_some(())?;
    Some((r.i32()?, r.i32()?))
}

pub fn start_wheel() -> Vec<u8> {
    Writer::new(26, 11).done()
}

/// Get out of any game: refuse an offer, give a run up, leave its place or close its result.
pub fn leave() -> Vec<u8> {
    Writer::new(26, 42).done()
}

/// The run and the game a message of family 39 is about.
pub fn run(message: &[u8]) -> Option<(i32, i32)> {
    let mut r = Reader(message.get(3..).filter(|_| Op::Family(39).matches(message))?);
    let run = r.i32()?;
    r.skip(4)?;
    Some((run, r.i32()?))
}

fn header(kind: u8, run: i32) -> Writer {
    Writer::family(39).u8(kind).i32(run).i32(-1).i32(-1)
}

/// Begin an offered run.
pub fn begin(run: i32) -> Vec<u8> {
    header(5, run).done()
}

/// Say a line to the game, as its movie did.
pub fn say(run: i32, line: &str) -> Vec<u8> {
    header(14, run).u32(line.len() as u32 + 1).bytes(line.as_bytes()).u8(0).done()
}

/// A line of the game to its movie: a name, then values, with tabs between.
pub fn line(message: &[u8]) -> Option<&str> {
    (message.len() <= MAX_LINE + 19).then_some(())?;
    osfr_tools::minigame::movie_text(message).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_and_the_wheels_lines_are_read() {
        let row = |w: Writer, windows: u32| {
            let w = [29, 2, 10, 5, 101, 7, 0, 3, 4, 1].into_iter().fold(w, Writer::i32).u8(1).u32(5).u32(windows);
            w.u32(0).u8(0).text("a.dds").text("b.dds").i32(1).i32(29).u64(0)
        };
        let list = |windows| row(row(Writer::family(167).u8(1).u8(1).i32(1).u32(2), 0), windows).done();
        let (entry, rows) = games(&list(0)).unwrap();
        assert_eq!((entry, rows.len(), rows[1].name, rows[1].about, rows[1].open), (1, 2, 3, 4, true));
        assert_eq!((rows[1].category, rows[1].thumb.as_str(), rows[1].content), (10, "b.dds", 29));
        assert_eq!((games(&list(9)), games(&list(u32::MAX))), (None, None));
        assert_eq!(play(8).len(), 12);
        let said = say(62_000_001, "OnWheelStopMsg\t1");
        assert_eq!((run(&said), line(&said)), (Some((62_000_001, -1)), Some("OnWheelStopMsg\t1")));
        assert_eq!((line(&said[..20]), run(&said[..9])), (None, None));
    }
}
