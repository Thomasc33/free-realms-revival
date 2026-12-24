//! The client in Wine (`wine.rs`), on macOS and Linux.
use super::CRASHED;
use crate::Result;
use std::{
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Child, ExitStatus},
};

pub(super) struct Running(Child);

impl Running {
    /// Always refused, so a stranger's realm asks the player first, as in Windows without a sandbox.
    pub fn sandboxed(_: &Path, _: &[String]) -> Result<Self> {
        Err("There is no sandbox for Windows programs on this system: a game in Wine can read and change your files".into())
    }

    pub fn plain(executable: &Path, root: &Path, arguments: &[String]) -> Result<Self> {
        let child = crate::wine::find()?.game(executable, root, arguments).and_then(|mut game| game.spawn());
        child.map(Self).map_err(|error| format!("Wine did not start: {error}. Prepared files and backups were preserved."))
    }

    /// The exit code once it has ended.
    pub fn ended(&mut self) -> std::io::Result<Option<u32>> {
        Ok(self.0.try_wait()?.map(code))
    }

    /// End a game nobody waits for any more.
    pub fn end(mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Unix keeps the last byte of a Windows exit code: Wine ends with 5 for the access violation
/// 0xC0000005 (checked with Mach9 0.8.1). (R) The client is not known to end with a 5 of its own.
fn code(status: ExitStatus) -> u32 {
    match (status.code(), status.signal()) {
        (Some(5), _) => CRASHED,
        (Some(code), _) => code as u32,
        (None, signal) => 128 + signal.unwrap_or(0) as u32, // as shells write it
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_crash_is_recognised_by_its_last_byte() {
        let exit = |code: i32| ExitStatus::from_raw(code << 8);
        assert_eq!(code(exit((CRASHED & 0xff) as i32)), CRASHED);
        assert_eq!((code(exit(0)), code(exit(27))), (0, 27));
        assert_eq!(code(ExitStatus::from_raw(libc::SIGKILL)), 137);
    }
}
