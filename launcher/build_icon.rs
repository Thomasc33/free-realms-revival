//! Turns an .ico file into a COFF object with a `.rsrc` section, so the launcher's exe gets its icon
//! on every Windows toolchain (gnu, gnullvm, msvc) without a resource compiler.

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const SUBDIRECTORY: u32 = 0x8000_0000;

/// `None` when `ico` is not an icon file. `arch` is Cargo's name for the processor.
pub fn object(ico: &[u8], arch: &str) -> Option<Vec<u8>> {
    // The machine number, and its relocation for an address relative to the image (ADDR32NB).
    let (machine, relative) = match arch {
        "x86_64" => (0x8664_u16, 3_u16),
        "aarch64" => (0xaa64, 2),
        _ => return None,
    };
    let u16_at = |at: usize| Some(u16::from_le_bytes(ico.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(ico.get(at..at + 4)?.try_into().ok()?) as usize);
    let count = u16_at(4)?;
    if u16_at(0)? != 0 || u16_at(2)? != 1 || count == 0 {
        return None;
    }
    // The group resource is the .ico header with each file offset replaced by a resource id.
    let mut group = ico.get(..6)?.to_vec();
    let mut leaves = Vec::new();
    for id in 1..=count {
        let entry = 6 + (usize::from(id) - 1) * 16;
        group.extend(ico.get(entry..entry + 12)?);
        group.extend(id.to_le_bytes());
        let (size, start) = (u32_at(entry + 8)?, u32_at(entry + 12)?);
        leaves.push((RT_ICON, u32::from(id), ico.get(start..start.checked_add(size)?)?.to_vec()));
    }
    leaves.push((RT_GROUP_ICON, 1, group));

    // Directory tree: type, then id, then language, then one data entry per leaf.
    let icons = u32::from(count);
    let directory = |out: &mut Vec<u8>, entries: &[(u32, u32)]| {
        out.extend([0; 14]);
        out.extend((entries.len() as u16).to_le_bytes());
        for (id, offset) in entries {
            out.extend(id.to_le_bytes());
            out.extend(offset.to_le_bytes());
        }
    };
    let icon_ids = 16 + 2 * 8;
    let group_ids = icon_ids + 16 + icons * 8;
    let languages = group_ids + 16 + 8;
    let entries = languages + (icons + 1) * 24;
    let mut section = Vec::new();
    directory(&mut section, &[(RT_ICON, SUBDIRECTORY | icon_ids), (RT_GROUP_ICON, SUBDIRECTORY | group_ids)]);
    let ids: Vec<_> = (0..icons).map(|i| (i + 1, SUBDIRECTORY | (languages + i * 24))).collect();
    directory(&mut section, &ids);
    directory(&mut section, &[(1, SUBDIRECTORY | (languages + icons * 24))]);
    for i in 0..=icons {
        directory(&mut section, &[(1033, entries + i * 16)]);
    }
    let mut data_at = entries + (icons + 1) * 16;
    let mut relocations = Vec::new();
    for (_, _, data) in &leaves {
        relocations.push(section.len() as u32);
        for value in [data_at, data.len() as u32, 0, 0] {
            section.extend(value.to_le_bytes());
        }
        data_at += (data.len() as u32).next_multiple_of(8);
    }
    for (_, _, data) in &leaves {
        section.extend(data);
        section.resize(section.len().next_multiple_of(8), 0);
    }

    let raw_at = 20 + 40;
    let relocations_at = raw_at + section.len() as u32;
    let symbols_at = relocations_at + relocations.len() as u32 * 10;
    let mut out = Vec::new();
    // File header: one section, one symbol.
    out.extend(machine.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(0_u32.to_le_bytes());
    out.extend(symbols_at.to_le_bytes());
    out.extend(1_u32.to_le_bytes());
    out.extend([0; 4]);
    // Section header: initialized data, readable, 8-byte alignment.
    out.extend(b".rsrc\0\0\0");
    for value in [0, 0, section.len() as u32, raw_at, relocations_at, 0] {
        out.extend(value.to_le_bytes());
    }
    out.extend((relocations.len() as u16).to_le_bytes());
    out.extend(0_u16.to_le_bytes());
    out.extend(0x4040_0040_u32.to_le_bytes());
    out.extend(section);
    // Each data entry holds an address relative to the image.
    for at in relocations {
        out.extend(at.to_le_bytes());
        out.extend(0_u32.to_le_bytes());
        out.extend(relative.to_le_bytes());
    }
    // The section symbol (static, section 1, value 0), then an empty string table.
    out.extend(b".rsrc\0\0\0");
    out.extend(0_u32.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(0_u16.to_le_bytes());
    out.extend([3, 0]);
    out.extend(4_u32.to_le_bytes());
    Some(out)
}
