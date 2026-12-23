//! Where the gateway's startup base comes from: the validated capture folder (`--reference`, lab
//! use) or the repo's own `<content>/startup/` files, which need no capture.
//!
//! `startup/manifest.json` holds the client version and the initial character, `self_data.json`
//! the typed defaults of the self-data message (opcode 12, `startup_selfdata::SelfData`) and
//! `snapshot.json` the typed snapshot behind the other 45 messages. Nothing is replayed bytes.

use super::{
    Gateway, MAX_REFERENCE, invalid, load_profile_rank_offsets, load_reference, read_bounded,
};
use crate::character_store::CharacterState;
use crate::content_cache;
use crate::gameplay::{Gameplay, GameplayState};
use crate::startup_selfdata::{self, SelfData};
use crate::startup_snapshot::{StartupSnapshot, configured_path};
use serde::Deserialize;
use std::io;
use std::path::Path;
use std::sync::Arc;

/// What `Gateway::load_internal` takes from either source.
#[derive(Clone)]
pub(super) struct Base {
    pub version: String,
    pub initial_state: CharacterState,
    pub self_data: Arc<SelfData>,
}

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    /// A capture folder, validated in full by `load_reference`.
    Reference(&'a Path),
    /// A content directory holding `startup/`.
    Content(&'a Path),
}

/// A plain reference folder, as every `Gateway::load*` takes it.
impl<'a> From<&'a Path> for Source<'a> {
    fn from(directory: &'a Path) -> Self {
        Source::Reference(directory)
    }
}

/// Unknown keys (the file's `provenance` notes) are ignored.
#[derive(Deserialize)]
struct ContentManifest {
    schema_version: u32,
    client_version: String,
    initial_state: CharacterState,
}

/// The client version and the initial character from `<content>/startup/manifest.json`.
pub(super) fn content_manifest(content: &Path) -> io::Result<(String, CharacterState)> {
    let bytes = read_bounded(&content.join("startup/manifest.json"), 65_536)?;
    let manifest: ContentManifest = serde_json::from_slice(&bytes)
        .map_err(|error| invalid(&format!("invalid startup manifest JSON: {error}")))?;
    manifest.initial_state.validate()?;
    if manifest.schema_version != 1
        || manifest.client_version.is_empty()
        || manifest.client_version.len() > 64
    {
        return Err(invalid("unsupported startup manifest"));
    }
    Ok((manifest.client_version, manifest.initial_state))
}

impl Source<'_> {
    pub(super) fn base(self) -> io::Result<Base> {
        match self {
            Source::Reference(directory) => {
                let (manifest, self_bytes) = load_reference(directory)?;
                let self_data = startup_selfdata::try_parse_self(&self_bytes).map_err(|error| {
                    invalid(&format!(
                        "invalid typed self-data reference template: {error}"
                    ))
                })?;
                Ok(Base {
                    version: manifest.client_version,
                    initial_state: manifest.initial_state,
                    self_data: Arc::new(self_data),
                })
            }
            Source::Content(content) => content_cache::cloned(content, "startup_base", || {
                let (version, initial_state) = content_manifest(content)?;
                let bytes = read_bounded(&content.join("startup/self_data.json"), MAX_REFERENCE)?;
                let self_data: SelfData = serde_json::from_slice(&bytes).map_err(|error| {
                    invalid(&format!("invalid startup self-data JSON: {error}"))
                })?;
                // A hand-edited file must fail here, not at the first login.
                startup_selfdata::try_build_self(&self_data).map_err(|error| {
                    invalid(&format!("startup self-data cannot be serialized: {error}"))
                })?;
                Ok(Base {
                    version,
                    initial_state,
                    self_data: Arc::new(self_data),
                })
            }),
        }
    }

    /// The typed startup snapshot. Content mode never reads `OSFR_GATEWAY_STARTUP_SNAPSHOT`.
    pub(super) fn snapshot(self) -> io::Result<Arc<StartupSnapshot>> {
        match self {
            Source::Reference(directory) => {
                StartupSnapshot::load(&configured_path(directory)?).map(Arc::new)
            }
            Source::Content(content) => content_cache::cloned(content, "startup_snapshot", || {
                StartupSnapshot::load(&content.join("startup/snapshot.json")).map(Arc::new)
            }),
        }
    }
}

/// The constructors for a run without a `--reference` folder.
impl Gateway {
    /// The initial character from the repo's startup content.
    pub fn content_state(content: &Path) -> io::Result<CharacterState> {
        Ok(content_manifest(content)?.1)
    }

    /// `load`, with every startup message built from `<content>/startup/`.
    pub fn load_from_content(content: &Path, state: CharacterState) -> io::Result<Self> {
        Self::load_internal(Source::Content(content), state, None, None, Arc::default())
    }

    /// `load_gameplay`, with every startup message built from `<content>/startup/`.
    pub fn load_gameplay_from_content(
        state: CharacterState,
        content: &Path,
        saved: Option<GameplayState>,
    ) -> io::Result<Self> {
        Self::load_with_gameplay(Source::Content(content), state, content, saved)
    }

    /// `load_gameplay` for a live player: a click opens straight on the quest window. The flag
    /// goes on before `load_internal`, as a `Gateway` is too large to move around in a debug build.
    pub fn load_live(
        reference: Option<&Path>,
        state: CharacterState,
        content: &Path,
        saved: Option<GameplayState>,
    ) -> io::Result<Self> {
        match reference {
            Some(reference) => Self::build_gameplay(reference, state, content, saved, true),
            None => Self::build_gameplay(Source::Content(content), state, content, saved, true),
        }
    }

    /// Gameplay from `content`, startup from `source`: the one body of both gameplay loads.
    pub(super) fn load_with_gameplay<'a>(
        source: impl Into<Source<'a>>,
        state: CharacterState,
        content: &Path,
        saved: Option<GameplayState>,
    ) -> io::Result<Self> {
        Self::build_gameplay(source, state, content, saved, false)
    }

    fn build_gameplay<'a>(
        source: impl Into<Source<'a>>,
        state: CharacterState,
        content: &Path,
        saved: Option<GameplayState>,
        live: bool,
    ) -> io::Result<Self> {
        let _pass = content_cache::pass(content);
        let mut gameplay = Gameplay::load(content, saved)?;
        gameplay.bind_npc_quest_catalogue(content, state.guid)?;
        if live {
            gameplay.open_quests_directly();
        }
        let offsets = content_cache::cloned(content, "rank_offsets", || {
            load_profile_rank_offsets(content).map(Arc::new)
        })?;
        Self::load_internal(source, state, Some(gameplay), None, offsets)
    }
}
