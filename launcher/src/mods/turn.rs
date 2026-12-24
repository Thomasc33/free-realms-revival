//! One launcher at a time changes the game's own files: a second window that started in between put
//! the originals back while the first one was still writing, and half of each was left.
use crate::{Result, client_text, io_error, platform};
use std::{
    ffi::OsString,
    fs::{self, File, TryLockError},
    path::Path,
    time::{Duration, Instant},
};

/// (R) A start puts everything in within a second or two.
const WAIT: Duration = Duration::from_secs(8);

/// Needed for [`super::undress`] and [`super::dress`], and kept from the start of the one to the end
/// of the other. The system lets go of the file with the launcher, however that ends.
pub struct Turn(Option<File>);

impl Turn {
    pub fn take(client: &Path) -> Result<Self> {
        Self::within(client, WAIT)
    }

    pub(crate) fn within(client: &Path, wait: Duration) -> Result<Self> {
        let client = client.canonicalize().map_err(io_error)?;
        let mut name = OsString::from(client.file_name().unwrap_or_default());
        name.push(".lock");
        let open = |path: &Path| {
            platform::make_writable(path); // a copied folder may have it read-only
            // Windows does not lock a file that is open for adding alone.
            File::options().create(true).read(true).append(true).open(path)
        };
        // A folder beside which we may not write has it inside. So has every launcher of this player.
        let Ok(file) = open(&client.with_file_name(name)).or_else(|_| open(&client.join("osfr-mods.lock"))) else {
            return Ok(Self(None));
        };
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if started.elapsed() < wait => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err("Another launcher window is getting the game ready right now. Wait until it is done, then try again.".into());
                }
                // A disk without locks must not stop the game.
                Err(TryLockError::Error(_)) => return Ok(Self(None)),
            }
        }
        // Nobody else writes now, so what is still here is of a launcher that was cut off.
        for folder in ["locale", "Resources", "Resources/Images"] {
            for entry in fs::read_dir(client.join(folder)).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().ends_with(client_text::STAGED) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(Self(Some(file)))
    }
}

/// Closing the file alone would not do: a program that starts at that moment still has a copy of it.
impl Drop for Turn {
    fn drop(&mut self) {
        let _ = self.0.as_ref().map(File::unlock);
    }
}
