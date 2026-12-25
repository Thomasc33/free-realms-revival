//! `freerealms-server mods`: the host's world mods and look packs (`osfr_tools::mods`,
//! docs/Modding.md). A mod is a folder in the server's `mods` folder; `.off` at the end of its name
//! turns it off. Changes count from the next start.
use crate::files::World;
use crate::{Arguments, system};
use osfr_tools::character_store::replace_bytes;
use osfr_tools::mods::{self, Manifest, Pack};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;

fn find(world: &World, id: &str) -> Result<PathBuf, String> {
    if !mods::valid_id(id) {
        return Err("A mod's id has 2 to 40 small letters, digits and dashes.".into());
    }
    [id.to_owned(), format!("{id}.off")]
        .map(|name| world.mods().join(name))
        .into_iter()
        .find(|dir| dir.is_dir())
        .ok_or(format!("There is no mod {id} in {}", world.mods().display()))
}

/// What `pack` and `link` keep about a look pack, outside the mod itself.
fn note(world: &World, id: &str) -> PathBuf {
    world.packs().join(format!("{id}.json"))
}

pub fn enabled(world: &World) -> Result<Vec<PathBuf>, String> {
    mods::folders(&world.mods()).map_err(|error| format!("Cannot read {}: {error}", world.mods().display()))
}

/// Before a start: lay every mod over a trial copy, so a mistake is told in plain words, and write
/// the list of look packs for the login server. Returns the mod folders and that list.
pub fn prepare(world: &World) -> Result<(Vec<PathBuf>, Option<PathBuf>), String> {
    let folders = enabled(world)?;
    let list = world.run().join("look-packs.json");
    let _ = fs::remove_file(&list);
    if folders.is_empty() {
        return Ok((folders, None));
    }
    let trial = world.run().join("mod-check");
    let built = mods::build(&world.content(), &folders, &trial);
    let _ = fs::remove_dir_all(&trial);
    let mut packs = Vec::new();
    for done in built.map_err(|error| format!("A mod has a mistake, so the server did not start.\n  - {error}\nTurn it off with: freerealms-server mods off ID"))? {
        println!("Mod: {} {}", system::clean(&done.manifest.name), system::clean(&done.manifest.version));
        if let Some(pack) = fs::read(note(world, &done.manifest.id)).ok().and_then(|bytes| serde_json::from_slice::<Pack>(&bytes).ok()) {
            if pack.version == done.manifest.version && !pack.url.is_empty() {
                packs.push(pack);
            } else {
                println!("  Players are not offered its look pack: run mods pack and mods link for this version.");
            }
        }
    }
    if packs.is_empty() {
        return Ok((folders, None));
    }
    let bytes = mods::pack_list(&serde_json::to_vec(&packs).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    replace_bytes(&list, &bytes).map_err(|error| format!("Cannot write {}: {error}", list.display()))?;
    Ok((folders, Some(list)))
}

pub fn command(world: &World, args: &Arguments) -> Result<u8, String> {
    world.load_config()?;
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    let later = if world.is_running() { " It counts from the next start." } else { "" };
    match words[..] {
        [] | ["list"] => list(world),
        ["new", id] => {
            if !mods::valid_id(id) {
                return Err("A mod's id has 2 to 40 small letters, digits and dashes.".into());
            }
            if find(world, id).is_ok() {
                return Err(format!("There is already a mod {id}."));
            }
            let dir = world.mods().join(id);
            let made = fs::create_dir_all(dir.join("server")).and_then(|()| fs::create_dir_all(dir.join("client"))).and_then(|()| {
                let manifest = Manifest {
                    // Enough for most, and what the releases that are out can read.
                    format: 2,
                    id: id.to_owned(),
                    name: id.replace('-', " "),
                    version: "0.1.0".into(),
                    author: String::new(),
                    description: String::new(),
                };
                replace_bytes(&dir.join(mods::MANIFEST), &serde_json::to_vec_pretty(&manifest)?)
            });
            made.map_err(|error| format!("Cannot make {}: {error}", dir.display()))?;
            println!("Made {}\nserver takes changes to the world, client takes pictures. The guide: docs/Modding.md", dir.display());
            Ok(0)
        }
        ["on" | "off", id] => {
            let on = words[0] == "on";
            let from = find(world, id)?;
            let to = world.mods().join(if on { id.to_owned() } else { format!("{id}.off") });
            if from != to {
                fs::rename(&from, &to).map_err(|error| format!("Cannot rename {}: {error}", from.display()))?;
            }
            println!("{id} is {}.{later}", words[0]);
            Ok(0)
        }
        ["pack", id] => {
            let folder = find(world, id)?;
            let zip = mods::pack(&folder).map_err(|error| error.to_string())?;
            let manifest = Manifest::load(&folder).map_err(|error| error.to_string())?;
            let hash = crate::api::hex(&Sha256::digest(&zip));
            let file = world.packs().join(format!("{id}-{}.zip", hash.get(..8).unwrap_or_default()));
            let pack = Pack {
                id: manifest.id,
                name: manifest.name,
                version: manifest.version,
                author: manifest.author,
                description: manifest.description,
                sha256: hash,
                size: zip.len() as u64,
                url: String::new(),
            };
            fs::create_dir_all(world.packs())
                .and_then(|()| replace_bytes(&file, &zip))
                .and_then(|()| replace_bytes(&note(world, id), &serde_json::to_vec_pretty(&pack)?))
                .map_err(|error| format!("Cannot write {}: {error}", file.display()))?;
            println!("Made {} ({} KB)", file.display(), zip.len().div_ceil(1024));
            println!("Put this file on the web unchanged, for example on GitHub Pages (a GitHub release does not work). Then: freerealms-server mods link {id} https://...");
            Ok(0)
        }
        ["link", id, url] => {
            find(world, id)?;
            let path = note(world, id);
            let mut pack: Pack = fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .ok_or(format!("First: freerealms-server mods pack {id}"))?;
            pack.url = url.to_owned();
            let bytes = serde_json::to_vec_pretty(&pack).map_err(|error| error.to_string())?;
            mods::pack_list(format!("[{}]", String::from_utf8_lossy(&bytes)).as_bytes()).map_err(|error| error.to_string())?;
            replace_bytes(&path, &bytes).map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
            println!("Players are asked whether they want {}.{later}", system::clean(&pack.name));
            Ok(0)
        }
        _ => Err("mods takes: list, new ID, on ID, off ID, pack ID, or link ID https://...".into()),
    }
}

fn list(world: &World) -> Result<u8, String> {
    let folders = enabled(world)?;
    let off = fs::read_dir(world.mods()).into_iter().flatten().flatten().filter_map(|entry| {
        entry.file_name().to_str().and_then(|name| name.strip_suffix(".off")).map(str::to_owned)
    });
    let trial = world.run().join("mod-list");
    let built = mods::build(&world.content(), &folders, &trial);
    let _ = fs::remove_dir_all(&trial);
    let mut code = 0;
    match built {
        Ok(done) if done.is_empty() => println!("No mods are on. They go in {}\nMake one with: freerealms-server mods new my-first-mod", world.mods().display()),
        Ok(done) => {
            for one in done {
                println!("on   {}  {} {}", one.manifest.id, system::clean(&one.manifest.name), system::clean(&one.manifest.version));
                for file in one.files {
                    println!("       changes {}", system::clean(&file));
                }
            }
        }
        Err(error) => {
            code = 1;
            println!("PROBLEM  {}", system::clean(&error.to_string()));
        }
    }
    for id in off {
        println!("off  {}", system::clean(&id));
    }
    Ok(code)
}
