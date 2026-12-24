//! What the screens say about a character: its active job and that job's level.
use crate::{Character, accounts::Accounts, shown};
use serde_json::Value;
use std::path::Path;

/// `content/job_xp_curve.json`, read as `osfr_tools::profiles::load_curves` reads it; a test holds
/// the two together. Without it every level takes 100 XP, as in the server.
pub struct Curves(Value);

impl Curves {
    pub fn load(content: &Path) -> Self {
        let bytes = std::fs::read(content.join("job_xp_curve.json")).unwrap_or_default();
        Self(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    fn job(&self, id: i64) -> Option<&Value> {
        self.0["jobs"].as_array()?.iter().find(|job| job["profile_id"].as_i64() == Some(id))
    }

    pub fn level(&self, id: i64, xp: u64) -> u32 {
        let shape = self.job(id).and_then(|job| Some((job["total_to_20"].as_u64()? as f64, self.0["exponent"].as_f64()?)));
        let Some((total, exponent)) = shape else { return 1 + (xp / 100).min(19) as u32 };
        let weight = |n: u32| f64::from(n).powf(exponent);
        let sum: f64 = (1..20).map(weight).sum();
        let (mut done, mut needed, mut level) = (0.0, 0u64, 1);
        for n in 1..20 {
            done += weight(n);
            needed = ((total * done / sum).round() as u64).max(needed + 1);
            if xp < needed {
                break;
            }
            level = n + 1;
        }
        level
    }

    pub fn sheet(&self, character: &Character) -> Sheet {
        let job = self.job(character.profile).and_then(|job| job["job"].as_str()).unwrap_or("Adventurer");
        Sheet { name: character.name.clone(), job: shown(job, 40), level: self.level(character.profile, character.xp) }
    }
}

/// A character as a screen shows it, with the names and levels of this device's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sheet {
    pub name: String,
    pub job: String,
    pub level: u32,
}

/// The player's characters as the files say. `save` finds `characters/<guid>.json`; a missing one
/// is a character that never entered the world.
pub fn characters<'a>(accounts: &Accounts, save: impl Fn(&str) -> Option<&'a [u8]>) -> Vec<Character> {
    let character = |(guid, name): (u64, String)| {
        // The server reads no larger save (`game_store::MAX_SNAPSHOT_BYTES`), and parsed it could fill the memory.
        let save = save(&format!("characters/{guid}.json")).filter(|bytes| bytes.len() <= 1 << 20);
        let save: Value = save.and_then(|bytes| serde_json::from_slice(bytes).ok()).unwrap_or_default();
        let profiles = &save["gameplay"]["profiles"];
        let profile = profiles["active"].as_i64().unwrap_or(1);
        let xp = profiles["experience"][profile.to_string()].as_u64().unwrap_or(0);
        Character { name: shown(&name, 80), profile, xp }
    };
    accounts.characters().into_iter().map(character).collect()
}
