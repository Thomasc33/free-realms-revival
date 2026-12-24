//! New pictures for clothes the game has. An `.adr` file of the game lists the pictures its model can
//! wear, each with a name. A look adds a name to the player's own copy of that list, for one game:
//! no mod brings such a file of the game, and the game's packs are never written to.
//!
//! The file is made of records, `kind, length, value`, and most values are records again. Kind 5 is
//! the list of pictures; in one of its rows 3 says what the picture is for, 4 is the name, 5 the
//! file, 6 the skin that is not drawn, and 7 marks the one that is worn when nobody asks.
use crate::Result;

const PICTURES: u8 = 5;
const ROW: u8 = 1;
const COUNT: u8 = 254;
/// What a picture is for: the colours, or the part a dye changes.
const COLOR: [u8; 4] = [0xcd, 0xc7, 0x5f, 0x30];
const TINT: [u8; 4] = [0x0a, 0x24, 0x4b, 0xa1];
/// The game's own black picture: a dye changes nothing.
const NO_TINT: &str = "style_m_slot_model_job-notint-L1_tint.dds";
/// (R) More than any file of the game has.
const MAX_ROWS: usize = 1_000;

type Record<'a> = (u8, &'a [u8]);

fn records(mut bytes: &[u8]) -> Option<Vec<Record<'_>>> {
    let mut out = Vec::new();
    while let [kind, length, rest @ ..] = bytes {
        let (length, rest) = match (*length, rest) {
            (0xff, [a, b, c, d, rest @ ..]) => (u32::from_be_bytes([*a, *b, *c, *d]) as usize, rest),
            (0xff, _) | (0x80.., []) => return None,
            (high @ 0x80.., [low, rest @ ..]) => (usize::from(high & 0x7f) << 8 | usize::from(*low), rest),
            (short, rest) => (short.into(), rest),
        };
        let (value, rest) = rest.split_at_checked(length)?;
        out.push((*kind, value));
        bytes = rest;
    }
    bytes.is_empty().then_some(out)
}

fn put(out: &mut Vec<u8>, kind: u8, value: &[u8]) {
    out.push(kind);
    match value.len() {
        short @ ..0x80 => out.push(short as u8),
        long @ ..0x7f00 => out.extend([0x80 | (long >> 8) as u8, long as u8]),
        huge => {
            out.push(0xff);
            out.extend((huge as u32).to_be_bytes());
        }
    }
    out.extend(value);
}

/// A new name in the list, and the pictures it stands for; `None` is the one usually worn.
pub(super) struct New<'a> {
    pub(super) alias: &'a str,
    /// The picture, the tint mask, and the skin that is not drawn.
    pub(super) wears: Option<(&'a str, Option<&'a str>, Vec<u8>)>,
}

fn find<'a>(row: &[Record<'a>], kind: u8) -> Option<&'a [u8]> {
    row.iter().find(|(k, _)| *k == kind).map(|(_, value)| *value)
}

/// The file with one more name in its list.
pub(super) fn add(actor: &[u8], new: &New) -> Result<Vec<u8>> {
    let odd = || "the game's own file is not as expected.".to_owned();
    let all = records(actor).ok_or_else(odd)?;
    let old = find(&all, PICTURES).ok_or("this model of the game wears no pictures.")?;
    let mut rows = Vec::new();
    for (_, row) in records(old).ok_or_else(odd)?.into_iter().filter(|(kind, _)| *kind == ROW) {
        rows.push((records(row).ok_or_else(odd)?, row));
    }
    let name = [new.alias.as_bytes(), &[0]].concat();
    if rows.iter().any(|(row, _)| find(row, 4).is_some_and(|other| other.eq_ignore_ascii_case(&name))) {
        return Err(format!("the game already has a look called {}.", new.alias));
    }
    let mut more: Vec<Vec<u8>> = Vec::new();
    if let Some((picture, mask, hides)) = &new.wears {
        for (use_, file) in [(TINT, mask.unwrap_or(NO_TINT)), (COLOR, picture)] {
            let mut row = Vec::new();
            put(&mut row, 3, &use_);
            put(&mut row, 4, &name);
            put(&mut row, 5, &[file.as_bytes(), &[0]].concat());
            if !hides.is_empty() {
                put(&mut row, 6, hides);
            }
            more.push(row);
        }
    } else {
        for (row, _) in rows.iter().filter(|(row, _)| find(row, 7).is_some()) {
            let mut copy = Vec::new();
            for (kind, value) in row.iter().filter(|(kind, _)| *kind != 7) {
                put(&mut copy, *kind, if *kind == 4 { &name } else { value });
            }
            more.push(copy);
        }
    }
    let rows: Vec<&[u8]> = rows.iter().map(|(_, row)| *row).chain(more.iter().map(Vec::as_slice)).collect();
    if rows.len() > MAX_ROWS {
        return Err("this model has too many looks.".into());
    }
    let mut list = Vec::new();
    if rows.len() > 1 {
        let count = (rows.len() as u32).to_be_bytes();
        let from = count.iter().take_while(|byte| **byte == 0).count();
        let mut inner = Vec::new();
        put(&mut inner, 1, &count[from..]);
        put(&mut list, COUNT, &inner);
    }
    rows.iter().for_each(|row| put(&mut list, ROW, row));
    let mut out = Vec::with_capacity(actor.len() + 256);
    for (kind, value) in all {
        put(&mut out, kind, if kind == PICTURES { &list } else { value });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_added_and_the_rest_stays() {
        let row = |use_: [u8; 4], file: &str, usual: bool| {
            let mut row = Vec::new();
            put(&mut row, 3, &use_);
            put(&mut row, 4, b"plain\0");
            put(&mut row, 5, format!("{file}\0").as_bytes());
            if usual {
                put(&mut row, 7, &[1]);
            }
            row
        };
        let (mut list, mut actor) = (Vec::new(), Vec::new());
        put(&mut list, COUNT, &[1, 1, 2]);
        put(&mut list, ROW, &row(TINT, "a_tint.dds", true));
        put(&mut list, ROW, &row(COLOR, "a.dds", true));
        put(&mut actor, 2, &[7; 300]);
        put(&mut actor, PICTURES, &list);
        put(&mut actor, 14, b"end");
        let made = add(&actor, &New { alias: "new", wears: Some(("b.dds", None, vec![3, 9])) }).unwrap();
        let made = add(&made, &New { alias: "stand-in", wears: None }).unwrap();
        let all = records(&made).unwrap();
        assert_eq!((all[0], all[2]), ((2, &[7; 300][..]), (14, &b"end"[..])));
        let rows = records(all[1].1).unwrap();
        assert_eq!(rows[0], (COUNT, &[1, 1, 6][..]));
        let row = |at: usize| records(rows[at].1).unwrap();
        assert_eq!(find(&row(4), 5), Some(&b"b.dds\0"[..]));
        assert_eq!(find(&row(4), 6), Some(&[3, 9][..]));
        assert_eq!((find(&row(6), 4), find(&row(6), 5)), (Some(&b"stand-in\0"[..]), Some(&b"a.dds\0"[..])));
        assert_eq!(find(&row(6), 7), None, "only the game's own is worn when nobody asks");
        assert!(add(&made, &New { alias: "NEW", wears: None }).is_err());
        for cut in 0..actor.len() {
            let _ = add(&actor[..cut], &New { alias: "x", wears: None });
        }
    }
}
