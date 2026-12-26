//! The client in Wine (`wine.rs`), on macOS and Linux.
use super::{CRASHED, HUNG};
use crate::{Result, wine::Wine};
use std::{
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Child, Command, ExitStatus},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

/// (R) A game that starts works all the time. One that used no processor for this long may be waiting for
/// a stuck Wine server (`wine::run`); then Wine itself is asked.
const QUIET: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 15 });
/// (R) Whoever got this far has started.
const WATCHED: Duration = Duration::from_secs(120);

/// Who has the last word on this game: the watch, or the game's own end.
const PLAYS: u8 = 0;
const ENDED: u8 = 1;
const UNSTICKING: u8 = 2;
const FREE: u8 = 3;

pub(super) struct Running {
    child: Child,
    state: Arc<AtomicU8>,
}

impl Running {
    /// Always refused, so a stranger's realm asks the player first, as in Windows without a sandbox.
    pub fn sandboxed(_: &Path, _: &[String]) -> Result<Self> {
        Err("There is no sandbox for Windows programs on this system: a game in Wine can read and change your files".into())
    }

    pub fn plain(executable: &Path, root: &Path, arguments: &[String]) -> Result<Self> {
        let wine = crate::wine::find()?;
        let game = wine.game(executable, root, arguments).and_then(|game| Self::watched(wine, game));
        game.map_err(|error| format!("Wine did not start: {error}. Prepared files and backups were preserved."))
    }

    /// Start `game` and see for its first two minutes that it does not wait for a stuck server.
    fn watched(wine: Wine, mut game: Command) -> std::io::Result<Self> {
        let child = game.spawn()?;
        let (process, state) = (child.id(), Arc::new(AtomicU8::new(PLAYS)));
        let watch = state.clone();
        thread::spawn(move || {
            let begun = Instant::now();
            let (mut used, mut worked) = (processor_time(process), begun);
            while begun.elapsed() < WATCHED {
                thread::sleep(Duration::from_secs(1));
                if watch.load(SeqCst) != PLAYS {
                    return;
                }
                let now = processor_time(process);
                if now.is_none() || now != used {
                    (used, worked) = (now, Instant::now());
                }
                if worked.elapsed() < QUIET {
                    continue;
                }
                // Quiet, but Wine answers: a message of its own, perhaps. That is the player's to read. Or
                // something else in the folder works, such as another game.
                if wine.answers() {
                    return;
                }
                if processor_time(process) != used {
                    continue; // it works after all: never end that one
                }
                if watch.compare_exchange(PLAYS, UNSTICKING, SeqCst, SeqCst).is_err() {
                    return; // it ended by itself
                }
                log::warn!("the game waits for a stuck Wine server");
                wine.unstick();
                wine.answers(); // an update of the folder happens here, unseen, and not in the next start
                return watch.store(FREE, SeqCst);
            }
        });
        Ok(Self { child, state })
    }

    /// The exit code once it has ended.
    pub fn ended(&mut self) -> std::io::Result<Option<u32>> {
        match self.state.load(SeqCst) {
            UNSTICKING => return Ok(None), // the next try must not meet the old server
            FREE => {
                self.child.kill()?;
                self.child.wait()?;
                return Ok(Some(HUNG));
            }
            _ => (),
        }
        let Some(status) = self.child.try_wait()? else { return Ok(None) };
        let own = self.state.compare_exchange(PLAYS, ENDED, SeqCst, SeqCst);
        Ok((own != Err(UNSTICKING) && own != Err(FREE)).then(|| code(status)))
    }

    /// End a game nobody waits for any more.
    pub fn end(mut self) {
        self.state.store(ENDED, SeqCst);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The processor time a process has used, as `ps` writes it. `None`: it cannot tell.
fn processor_time(process: u32) -> Option<String> {
    let out = Command::new("ps").args(["-o", "time=", "-p", &process.to_string()]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|time| !time.is_empty())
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

    fn ending(game: &mut Running) -> u32 {
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(90) {
            if let Some(code) = game.ended().unwrap() {
                return code;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("the game never ended");
    }

    /// The game is quiet in both; only the one whose Wine is stuck is ended, and the next start works.
    #[test]
    fn a_game_behind_a_stuck_server_is_ended_and_a_quiet_one_is_not() {
        let wine = crate::wine::tests::stuck_stand_in("stuck-game");
        let quiet = |wine: &Wine| {
            let mut game = Command::new("/bin/sleep");
            game.arg("20");
            Running::watched(wine.clone(), game).unwrap()
        };
        assert_eq!(ending(&mut quiet(&wine)), HUNG);
        assert!(wine.answers(), "the stuck server is gone");
        assert_eq!(ending(&mut quiet(&wine)), 0);
        wine.forget();
    }
}
