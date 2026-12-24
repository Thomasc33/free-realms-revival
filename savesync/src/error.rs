//! What can go wrong, worded for the player.
use crate::Version;
use std::{fmt, io, path::Path};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// A server runs on this world.
    Running,
    /// A trade or a gift claim was cut off; the server repairs it at its next start.
    Unfinished,
    /// The folder belongs to `freerealms-server`: solo worlds never go into it.
    HostedServer,
    NoWorld,
    /// The world has no player with the local handle.
    NoLocalPlayer,
    /// This character is still listed and had a save once, but nobody in that world has one now: it is
    /// half deleted. If others still have theirs, the world can be used: see [`crate::World::without`].
    SaveMissing(String),
    /// A state file this version does not know: refusing beats leaving progress behind.
    UnknownFile(String),
    /// The other world was saved by a newer server than this device has.
    NewerServer { theirs: Version, mine: Version },
    /// The save file itself is of a newer kind.
    NewerFormat(u32),
    Damaged(&'static str),
    /// The app's own check of the staged world refused it.
    Refused(String),
    /// Both sides have progress the other lacks.
    NeedsChoice,
    /// The world changed between looking and acting.
    Changed,
    BadCode,
    /// The earlier worlds kept here take this many MB. None is deleted without the player.
    BackupsFull(u64),
    /// The player at the device that shows the code did not want the other world.
    Declined,
    /// One code carries one world to the device that shows it.
    OneWorld,
    /// The code expired, was used already, or is not this PC's.
    OfferClosed,
    WrongKey,
    TimedOut,
    Stopped,
    /// The other device's own words.
    Remote(String),
    /// There is a world on the other device, but it cannot be read there, and this is why. Its player
    /// may still take one in its place.
    UnreadableThere(String),
    NoRandomness,
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Running => f.write_str("This world is being played. Close the game first."),
            Self::Unfinished => f.write_str("The last game was cut off while saving. Start this world once, close it, then try again."),
            Self::HostedServer => f.write_str("That folder is a hosted server. A solo world cannot be copied into it."),
            Self::NoWorld => f.write_str("There is no world here yet."),
            Self::NoLocalPlayer => f.write_str("This world has no player that belongs to this app."),
            Self::SaveMissing(name) => write!(f, "The save of {name} is missing from that world, and there is no other in it, so it cannot be used."),
            Self::UnknownFile(name) => write!(f, "This world has a file this version cannot carry ({name}). Update the app, then try again."),
            Self::NewerServer { theirs, mine } => write!(f, "That world was played with game version {theirs}, and this device has {mine}. Update this device first. Nothing was changed."),
            Self::NewerFormat(_) => f.write_str("That world was saved by a newer app. Update this device first. Nothing was changed."),
            Self::Damaged(what) => write!(f, "That copy of the world is damaged ({what}). Nothing was changed."),
            Self::Refused(why) => write!(f, "That copy of the world cannot be used: {why}. Nothing was changed."),
            Self::NeedsChoice => f.write_str("Both devices have progress the other does not. Choose which one to continue."),
            Self::Changed => f.write_str("The world changed in the meantime. Look again."),
            Self::BackupsFull(size) => write!(f, "The earlier worlds kept on this device take up {size} MB. Delete some of them first. Nothing was changed."),
            Self::Declined => f.write_str("The other world was not accepted. Nothing was changed."),
            Self::OneWorld => f.write_str("This code has already brought a world. Show a new code."),
            Self::BadCode => f.write_str("That is not a Free Realms code."),
            Self::OfferClosed => f.write_str("That code no longer works. Show a new one on the other device."),
            Self::WrongKey => f.write_str("The saved worlds in this folder cannot be opened. Check the sync code; if it is right, wait until the folder has finished downloading."),
            Self::TimedOut => f.write_str("The other device stopped answering."),
            Self::Stopped => f.write_str("Stopped."),
            Self::Remote(why) => write!(f, "The other device says: {why}"),
            Self::UnreadableThere(why) => write!(f, "The world on the other device cannot be read. It says: {why}"),
            Self::NoRandomness => f.write_str("This device gave no secure random numbers."),
            Self::Io(error) => write!(f, "A file or connection failed: {error}"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// For the other device: without the folder this one keeps its worlds in, which often has the
    /// player's name in it. A path inside `root` stays.
    pub(crate) fn for_others(&self, root: &Path) -> String {
        let plain = match self {
            Self::Io(error) => format!("A file or connection failed: {}", error.kind()),
            Self::Refused(_) => "That copy of the world cannot be used. Nothing was changed.".into(),
            // Fixed words, names and paths inside `state/`.
            other => return other.to_string(),
        };
        let root = root.to_string_lossy();
        let slash = ['/', '\\'];
        let words = slash.iter().fold(self.to_string(), |words, end| words.replace(&format!("{root}{end}"), ""));
        // Another folder, or this one written differently or cut off. Both messages begin with a letter.
        let elsewhere = words.chars().zip(words.chars().skip(1)).any(|(before, c)| slash.contains(&c) && !before.is_alphanumeric());
        if elsewhere { plain } else { words }
    }

    /// The world itself is the trouble, so its player may give it up for another. Not a running game, a
    /// hosted server or a failing disk: those pass, and the world is as good as before. Nor a world of
    /// a newer app: it could not come back from the backups before the update that also repairs this.
    pub(crate) fn unreadable(&self) -> bool {
        matches!(self, Self::Unfinished | Self::Damaged(_) | Self::NoLocalPlayer | Self::SaveMissing(_) | Self::UnknownFile(_))
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::TimedOut,
            _ => Self::Io(error),
        }
    }
}
