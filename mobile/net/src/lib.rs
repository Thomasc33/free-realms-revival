//! The non-graphical half of the mobile client: [`Solo`] runs the gateway and the login server on
//! threads of the app, and [`Client`] plays on it or on somebody's realm. See `README.md`.
mod client;
mod creator;
mod looks;
mod packets;
mod solo;
pub mod wire;

pub use client::{Character, CharacterRow, Client, NO_ANSWER, NOT_IN_YET, NOT_LET_IN, Realm, characters, check_name, create, delete, server_identity};
pub use creator::{Choice, Draft, Kind, Offer, Part, Verdict};
pub use looks::{StartingLook, new_character};
pub use osfr_tools::{
    identity::NativeCreation, login::client_key as login_key,
    startup_world::NpcAttachment as Attachment,
};
pub use packets::{Actor, ActorKind, Event, Zone, text};
#[cfg(any(feature = "staff", not(any(target_os = "ios", target_os = "android"))))]
pub use solo::staff_for_tests;
pub use solo::{MAX_CHARACTERS, OLD_SAVE, SILENT, Solo, SoloConfig, StartError, device_key, keep_login_key, kept_login_key};

/// What our server says and the original locale lacks. The PC's launcher writes the same rows into the
/// player's locale; here the file stays as it was downloaded, and they are added in memory.
const ADDITIONS: &str = include_str!("../../../prototype/osfr-tools/data/release/locale-additions.json");

/// Give text ids their words, for actor names and speech: `client` is the folder with the player's
/// own `locale/en_us_data.dat`. The solo server does this itself. Once per process; later calls
/// change nothing.
pub fn load_names(client: &std::path::Path) -> Result<(), String> {
    let file = client.join("locale").join("en_us_data.dat");
    let mut rows = osfr_tools::world_text::locale_rows(&file)
        .map_err(|error| format!("{}: {error}", file.display()))?;
    let additions: serde_json::Value =
        serde_json::from_str(ADDITIONS).map_err(|error| format!("the text in the app: {error}"))?;
    for row in additions["rows"].as_array().into_iter().flatten() {
        if let (Some(hash), Some(text)) = (row["hash"].as_u64(), row["text"].as_str())
            && let Ok(hash) = u32::try_from(hash)
        {
            // A row of the player's own locale always wins, as in the launcher.
            rows.entry(hash).or_insert_with(|| text.into());
        }
    }
    osfr_tools::world_text::install_locale(rows);
    Ok(())
}

#[cfg(test)]
mod tests {
    use osfr_tools::world_text::locale_hash;

    #[test]
    fn our_own_text_joins_the_original_and_never_replaces_it() {
        let rows = serde_json::from_str::<serde_json::Value>(super::ADDITIONS).unwrap();
        let rows = rows["rows"].as_array().unwrap();
        let read_mail = osfr_tools::mail::chat::READ_MAIL_TEXT_ID as i32;
        // One of our ids that this locale has words for already.
        let ours = |id: &i32| rows.iter().any(|row| row["hash"] == locale_hash(*id));
        let taken = (6_200_001..6_201_000).find(ours).unwrap();

        let client = std::env::temp_dir().join(format!("fr-net-names-{}", std::process::id()));
        std::fs::create_dir_all(client.join("locale")).unwrap();
        let file = client.join("locale/en_us_data.dat");
        let original = format!(
            "\u{feff}{}\tucdt\tMail Sorting\r\n{}\tucdt\tThe original words\r\n",
            locale_hash(35_595),
            locale_hash(taken)
        );
        std::fs::write(&file, &original).unwrap();
        super::load_names(&client).unwrap();

        assert_eq!(super::text(read_mail).as_deref(), Some("Read mail"));
        assert_eq!(super::text(35_595).as_deref(), Some("Mail Sorting"));
        assert_eq!(super::text(taken).as_deref(), Some("The original words"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original, "the download stays whole");
        std::fs::remove_dir_all(client).unwrap();
    }
}
