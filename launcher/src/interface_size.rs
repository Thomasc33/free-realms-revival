//! The game's interface at a good size on large screens.
//!
//! The 2014 client draws its windows and text at one size in pixels, so on a 4K screen they are tiny. A small
//! addition to the player's own `FreeRealms.exe` (`tools/client-fixes/interface_scale.c`) enlarges them, sharply,
//! and leaves the world at the screen's full resolution. It reads the player's choice from `InterfaceSize.ini`.
//!
//! The patch holds nothing of the game: it is a list of (offset, length, bytes) for exactly one known program.
use crate::{
    Result,
    client_fixes::{Fix, whole_file, write},
    patch,
};
use std::path::Path;

pub const CHOICE_FILE: &str = "InterfaceSize.ini";
const PROGRAM: Fix = Fix {
    path: "FreeRealms.exe",
    original: "26cc1c522a45e71fb57882da515f65bac45c8c8b8c7e740c0cea81c52a733351",
    // `tools/client-fixes/interface_scale.py` prints it.
    fixed: "5454e75de95a6d935ba993b38323edad1dea6b2296ca6c99e15da3d88017babd",
    // Every later patch must list here the `fixed` hash of each one that was released, or players who
    // have that program keep it.
    previous: &[
        "2900bf37ef9948479f963a651a1ed0819a6435e83506ba55e1caae272524bd99",
        "9c5b9584e16d0869ceabacb70b6e44c5c02c810480c8c3dd2108c317bfff4a00",
        "63cd9e49778da900cb3a2a795c8c8afd91d6d790ec61ce1466a2c58e340ff18e",
        "a1419fd0764728e53db0f282cde45468f5d7db3f89163b950fdb5dfbccd760f5",
        "67b57cd471831c45c0ac09770d005f6df99168234d0160287acb6bff9ee47d6f",
        "cf82806717260bdb99a99024826f57d9881ac31ea3f2e018455d94b9dd73a260",
        "c8bcf710af5d9282b49de44db2a9000692f6d7170ddcecb790dfe0d069677ae5",
        "c4cc5055877a01f5de3c71bae14b1872c7a5cb793ed31f360bb831cf86dd3e06",
        "a8b83c5034b1fdd8ff9027055cf88a1892a7a1f8e015a7dc6c348d358b2c6672",
        "a0ab6cb171fb06f9c25da1f054bae48777791a428c2192e1608bc69a84ec839b",
    ],
    make: |program| patched(program, include_bytes!("../../tools/client-fixes/interface_scale.patch")),
};

/// Percent of the original size; 0 follows the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InterfaceSize(u16);

impl InterfaceSize {
    pub const AUTOMATIC: Self = Self(0);
    pub const ORIGINAL: Self = Self(100);
    /// For everybody who has not chosen. To leave Windows as it was until somebody has tried it there:
    /// `if cfg!(windows) { Self::ORIGINAL } else { Self::AUTOMATIC }`.
    pub const DEFAULT: Self = Self::AUTOMATIC;
    pub const STEPS: [(Self, &str); 6] = [
        (Self::AUTOMATIC, "Automatic"),
        (Self::ORIGINAL, "Original"),
        (Self(125), "125%"),
        (Self(150), "150%"),
        (Self(200), "200%"),
        (Self(300), "300%"),
    ];

    /// Saved launcher settings hold the percentage; anything that is not a step is the default.
    pub fn from_saved(percent: Option<u64>) -> Self {
        let step = Self::STEPS.iter().find(|(size, _)| Some(u64::from(size.0)) == percent);
        step.map_or(Self::DEFAULT, |(size, _)| *size)
    }

    pub fn percent(self) -> u16 {
        self.0
    }

    pub fn label(self) -> &'static str {
        Self::STEPS.iter().find(|(size, _)| *size == self).map_or("", |(_, label)| label)
    }
}

/// The original size is the game's own program, untouched.
pub(crate) fn apply(client: &Path, size: InterfaceSize) -> Result<bool> {
    let original = size == InterfaceSize::ORIGINAL;
    let changed = whole_file(client, &PROGRAM, original)?;
    let root = patch::root(client)?;
    if !original && root.join(PROGRAM.path).exists() {
        write(&root, CHOICE_FILE, format!("[Interface]\r\nPercent={}\r\n", size.percent()).as_bytes())?;
    }
    Ok(changed)
}

/// Whether the program in `client` is the one that sizes its interface and its window by the display scale.
pub(crate) fn applied(client: &Path) -> bool {
    std::fs::read(client.join(PROGRAM.path)).is_ok_and(|bytes| patch::sha256(&bytes).is_ok_and(|hash| hash == PROGRAM.fixed))
}

fn patched(program: &[u8], patch: &[u8]) -> Option<Vec<u8>> {
    let mut new = program.to_vec();
    let mut rest = patch;
    while !rest.is_empty() {
        let (head, body) = rest.split_at_checked(8)?;
        let number = |at: usize| Some(u32::from_le_bytes(head[at..at + 4].try_into().ok()?) as usize);
        let (at, length) = (number(0)?, number(4)?);
        let (bytes, next) = body.split_at_checked(length)?;
        if at == new.len() {
            new.extend_from_slice(bytes); // the added code goes behind the program
        } else {
            new.get_mut(at..at.checked_add(length)?)?.copy_from_slice(bytes);
        }
        rest = next;
    }
    Some(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_patch_changes_and_appends_and_a_damaged_one_does_nothing() {
        let edit = |at: u32, bytes: &[u8]| [&at.to_le_bytes(), &(bytes.len() as u32).to_le_bytes(), bytes].concat();
        let patch = [edit(1, b"XY"), edit(5, b"new")].concat();
        assert_eq!(patched(b"abcde", &patch).unwrap(), b"aXYdenew");
        assert!(patched(b"abcde", &patch[..patch.len() - 1]).is_none());
        assert!(patched(b"abcde", &edit(4, b"past the end")).is_none());
        assert!(patched(b"abcde", &edit(u32::MAX, b"x")).is_none());
    }

    /// The patch as (offset in the file, new bytes).
    fn edits() -> std::collections::BTreeMap<u32, &'static [u8]> {
        let mut rest: &[u8] = include_bytes!("../../tools/client-fixes/interface_scale.patch");
        let mut edits = std::collections::BTreeMap::new();
        while !rest.is_empty() {
            let end = 8 + number(rest, 4) as usize;
            edits.insert(number(rest, 0), &rest[8..end]);
            rest = &rest[end..];
        }
        edits
    }

    fn number(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// Orbit's loop (00886f11 to 00886f70) in the file: from its compare up to its jump back, which stays as it is.
    const ORBIT: std::ops::Range<usize> = 0x0048_6f22..0x0048_6f6e;
    const COMPARE: [u8; 3] = [0x3b, 0x4d, 0x10]; // cmp ecx, [ebp+10]

    /// The compare has to be the last thing before the jump. Earlier, an effect can write past its particles and crash the game.
    #[test]
    fn the_orbit_loop_compares_right_before_its_jump() {
        let edits = edits();
        let inside = edits.range(ORBIT.start as u32..ORBIT.end as u32);
        let mut next = ORBIT.start;
        let mut new = Vec::new();
        for (at, bytes) in inside {
            assert_eq!(*at as usize, next);
            next += bytes.len();
            new.extend_from_slice(bytes);
        }
        assert_eq!(next, ORBIT.end);
        assert!(new.ends_with(&COMPARE) && !new.starts_with(&COMPARE));
    }

    /// The call at 0090d442 has to reach our code, and that has to try the render lock (00fc45c0), draw the portraits
    /// (00b50330) and give the lock back (00fc4610), in this order. Without the lock the 3D picture can break for good.
    #[test]
    fn the_portraits_are_drawn_under_the_render_lock() {
        let edits = edits();
        // The program ends at 25,067,520 bytes in the file and at 01ce6000 in memory; there our code begins.
        let code = edits[&25_067_520];
        let target = 0x0090_d447_u32.wrapping_add(number(edits[&0x0050_d443], 0));
        let hook = &code[(target - 0x01ce_6000) as usize..][..96];
        let place = |function: u32| hook.windows(4).position(|bytes| bytes == function.to_le_bytes()).unwrap();
        let (tried, drawn, released) = (place(0x00fc_45c0), place(0x00b5_0330), place(0x00fc_4610));
        assert!(tried < drawn && drawn < released);
    }

    #[test]
    fn saved_sizes_are_steps_and_an_unknown_program_is_left_alone() {
        for (size, label) in InterfaceSize::STEPS {
            assert_eq!(InterfaceSize::from_saved(Some(size.percent().into())), size);
            assert_eq!(size.label(), label);
        }
        for odd in [None, Some(1), Some(65_636)] {
            assert_eq!(InterfaceSize::from_saved(odd), InterfaceSize::DEFAULT);
        }
        let folder = std::env::temp_dir().join(format!("interface-size-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(PROGRAM.path), b"MZ another build").unwrap();
        for size in [InterfaceSize::AUTOMATIC, InterfaceSize::ORIGINAL] {
            assert!(apply(&folder, size).is_err());
        }
        let names: Vec<_> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, [PROGRAM.path]);
        assert_eq!(fs::read(folder.join(PROGRAM.path)).unwrap(), b"MZ another build");
        fs::remove_dir_all(folder).unwrap();
    }

    /// With the game's own program: `OSFR_TEST_CLIENT_EXE=/path/FreeRealms.exe cargo test -- --ignored`.
    /// `OSFR_TEST_OLDER_EXES` may list programs that earlier patches made, one for each `previous`.
    #[test]
    #[ignore = "needs the player's FreeRealms.exe"]
    fn the_real_program_is_enlarged_and_put_back() {
        let program = fs::read(std::env::var_os("OSFR_TEST_CLIENT_EXE").unwrap()).unwrap();
        let folder = std::env::temp_dir().join(format!("interface-size-real-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(PROGRAM.path);
        fs::write(&file, &program).unwrap();
        for (size, changed, hash) in [
            (InterfaceSize::AUTOMATIC, true, PROGRAM.fixed),
            (InterfaceSize(200), false, PROGRAM.fixed),
            (InterfaceSize::ORIGINAL, true, PROGRAM.original),
            (InterfaceSize::ORIGINAL, false, PROGRAM.original),
        ] {
            assert_eq!(apply(&folder, size), Ok(changed));
            assert_eq!(patch::sha256(&fs::read(&file).unwrap()).unwrap(), hash);
        }
        // Orbit's loop holds the same instructions, only the compare went from the front to the end; the jump is the same.
        let (old, new) = (&program[ORBIT], &(PROGRAM.make)(&program).unwrap()[ORBIT.start..ORBIT.end + 2]);
        assert_eq!(new, [&old[3..], &COMPARE, &program[ORBIT.end..ORBIT.end + 2]].concat());
        assert_eq!(old[..3], COMPARE);
        // A program with anything else in that place is not the known one, and stays as it is.
        let mut other = program.clone();
        other[ORBIT.start] ^= 1;
        let elsewhere = folder.join("other");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join(PROGRAM.path), &other).unwrap();
        assert!(apply(&elsewhere, InterfaceSize::AUTOMATIC).is_err());
        assert!(fs::read(elsewhere.join(PROGRAM.path)).unwrap() == other);
        if let Some(older) = std::env::var_os("OSFR_TEST_OLDER_EXES") {
            let mut seen = Vec::new();
            for older in std::env::split_paths(&older).map(|path| fs::read(path).unwrap()) {
                seen.push(patch::sha256(&older).unwrap());
                for (size, hash) in [(InterfaceSize(200), PROGRAM.fixed), (InterfaceSize::ORIGINAL, PROGRAM.original)] {
                    fs::write(&file, &older).unwrap();
                    assert_eq!(apply(&folder, size), Ok(true));
                    assert_eq!(patch::sha256(&fs::read(&file).unwrap()).unwrap(), hash);
                }
            }
            assert_eq!(seen, PROGRAM.previous);
        }
        let choice = fs::read_to_string(folder.join(CHOICE_FILE)).unwrap();
        assert_eq!(choice, "[Interface]\r\nPercent=200\r\n");
        fs::remove_dir_all(folder).unwrap();
    }
}
