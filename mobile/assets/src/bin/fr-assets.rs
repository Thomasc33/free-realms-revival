//! Asset survey: `fr-assets coverage <client dir>` says what share of each format reads, and why
//! the rest does not. `fr-assets effects <client dir>` does so for the effects. `fr-assets extract <client dir> <out dir> <name>...` copies files out.
use fr_assets::{Packs, Result, adr, cdt, dds, dme, effects, gr2, reader::latin1, terrain};
use std::{collections::BTreeMap, path::Path, process::ExitCode};

type Check = fn(&[u8]) -> Result<()>;

const FORMATS: &[(&str, Check)] = &[
    (".dme", |b| dme::parse_model(b).map(drop)),
    (".dma", |b| dme::parse_materials(b).map(drop)),
    (".dsk", |b| dme::parse_skeleton(b).map(drop)),
    (".adr", |b| adr::parse_actor(b).map(drop)),
    (".cdt", |b| cdt::parse_collision(b).map(drop)),
    (".gcnk", |b| terrain::parse_chunk(b).map(drop)),
    (".gck2", |b| terrain::parse_baked(b).map(drop)),
    (".gzne", |b| terrain::parse_layers(b).map(drop)),
    (".gr2", |b| gr2::parse_clip(b).map(drop)),
    (".dds", |b| dds::parse_dds(b).map(drop)),
];

fn coverage(packs: &Packs, only: &[&str]) {
    let mut names: Vec<&str> = packs.names().collect();
    names.sort_unstable();
    for (extension, check) in FORMATS.iter().filter(|(e, _)| only.is_empty() || only.contains(e)) {
        let (mut total, mut good) = (0u32, 0u32);
        let mut failures: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for name in names.iter().filter(|n| n.ends_with(extension)) {
            total += 1;
            match packs.read(name).and_then(|bytes| check(&bytes)) {
                Ok(()) => good += 1,
                Err(error) => failures.entry(error.to_string()).or_default().push(name),
            }
        }
        println!("{extension:6} {good}/{total} ({:.2}%)", f64::from(good) * 100.0 / f64::from(total.max(1)));
        for (reason, files) in failures {
            println!("       {:5} {reason}, such as {}", files.len(), files[..files.len().min(3)].join(", "));
        }
    }
}

/// Which effects can play: every particle file, every composite effect, and the rows between them.
fn effects(packs: &Packs) -> Result<()> {
    let percent = |good: usize, total: usize| good as f64 * 100.0 / total.max(1) as f64;
    let print = |unread: effects::Unread| {
        let mut unread: Vec<_> = unread.into_iter().collect();
        unread.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
        for (what, times) in unread {
            println!("       {times:5} not read: {what}");
        }
    };
    let (mut files, mut good, mut emitters, mut controllers) = (0, 0, 0, 0);
    let mut playable = std::collections::HashSet::new();
    let mut unread = effects::Unread::new();
    for name in packs.names().filter(|name| name.to_ascii_lowercase().ends_with(".xml")) {
        let text = latin1(&packs.read(name)?);
        if !effects::is_particles(&text) {
            continue;
        }
        files += 1;
        let known = unread.values().sum::<u32>();
        let Some(file) = effects::parse_particles(&text, &mut unread) else { continue };
        good += usize::from(known == unread.values().sum::<u32>());
        emitters += file.emitters.len();
        controllers += file.emitters.iter().map(|e| e.controllers.len()).sum::<usize>();
        if !file.instances.is_empty() {
            playable.insert(name.to_lowercase());
        }
    }
    println!("particle files {good}/{files} ({:.2}%) in full, {emitters} emitters, {controllers} controllers", percent(good, files));
    print(unread);
    let mut unread = effects::Unread::new();
    let loose = packs.read_loose("Resources/ActorCompositeEffectDefinitions.xml")?;
    let composites = effects::parse_composites(&latin1(&loose), &mut unread);
    println!("composite effects {}", composites.len());
    print(unread);
    for kind in effects::Kind::ALL {
        let rows = packs.read(kind.table()).map(|bytes| effects::parse_rows(&latin1(&bytes))).unwrap_or_default();
        let parts: Vec<_> = composites.values().flat_map(|c| &c.parts).filter(|p| p.kind == kind).collect();
        let whole = |row: &effects::Row| kind != effects::Kind::Particle || playable.contains(&row.file);
        let found = parts.iter().filter(|part| rows.get(&part.id).is_some_and(whole)).count();
        println!("{kind:?}: {} rows; {found}/{} parts find theirs", rows.len(), parts.len());
    }
    Ok(())
}

fn extract(packs: &Packs, out: &str, names: &[&str]) -> Result<()> {
    for name in names {
        let bytes = packs.read(name)?;
        let file = Path::new(name).file_name().unwrap_or_default();
        std::fs::write(Path::new(out).join(file), bytes)
            .map_err(|e| fr_assets::Error::Io(format!("{name}: {e}")))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["coverage", client, ref only @ ..] => Packs::open(Path::new(client)).map(|packs| coverage(&packs, only)),
        ["effects", client] => Packs::open(Path::new(client)).and_then(|packs| effects(&packs)),
        ["extract", client, out, ref names @ ..] => {
            Packs::open(Path::new(client)).and_then(|packs| extract(&packs, out, names))
        }
        _ => {
            eprintln!("usage: fr-assets coverage <client dir> [.extension]\n       fr-assets effects <client dir>\n       fr-assets extract <client dir> <out dir> <name>...");
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fr-assets: {error}");
            ExitCode::FAILURE
        }
    }
}
