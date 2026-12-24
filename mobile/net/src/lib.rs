//! The non-graphical half of the mobile client: [`Solo`] runs the gateway and the login server on
//! threads of the app, and [`Client`] plays on it or on somebody's realm. See `README.md`.
mod client;
mod looks;
mod packets;
mod solo;

pub use client::{Character, CharacterRow, Client, Realm, characters, server_identity};
pub use looks::{StartingLook, new_character};
pub use osfr_tools::{
    identity::NativeCreation, login::client_key as login_key,
    npc_interaction::{
        GOODBYE_CHOICE_RESPONSE as GOODBYE_CHOICE, QUEST_CHOICE_RESPONSE as QUEST_CHOICE,
    },
    startup_world::NpcAttachment as Attachment,
};
pub use packets::{Actor, ActorKind, Choice, Dialogue, Event, Menu, QuestOffer, Zone, text};
pub use solo::{Solo, SoloConfig, StartError, device_key};

/// Give text ids their words, for actor names and speech: `client` is the folder with the player's
/// own `locale/en_us_data.dat`. The solo server does this itself. Once per process; later calls
/// change nothing.
pub fn load_names(client: &std::path::Path) -> Result<(), String> {
    let file = client.join("locale").join("en_us_data.dat");
    let rows = osfr_tools::world_text::locale_rows(&file)
        .map_err(|error| format!("{}: {error}", file.display()))?;
    osfr_tools::world_text::install_locale(rows);
    Ok(())
}
