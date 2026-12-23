//! The running game: starting it in the sandbox, and starting it again when it dies on its feet.
//!
//! The 2014 client has a race in its start-up: on a busy PC about half the starts end in an access
//! violation at 0x00D7FB45 within seconds, before any network traffic (measured 2026-12-21; the same
//! without our sandbox or art). The launcher starts FreeRealms.exe itself, with no batch file or
//! `cmd` between them, so it sees that exit code and tries again.
//!
//! The cause: the client's crash reporter (`00d7d4e0`) starts a thread, does not find its uploader
//! program, and clears the pointer (`01bf328c`) that thread is about to read. A file of that name is
//! enough: it only asks whether there is one. Held on one processor the client died in 9 of 10 starts
//! without the file and in none of 4 with it (measured 2026-12-22). The retries stay for a folder
//! that cannot be written.
use crate::{LoginProvider, Result, regular};
use std::{
    fs,
    os::windows::{
        io::{AsRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
};

/// How a launch treats the sandbox (`sandbox.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    /// A stranger's realm: no sandbox, no game. The error starts with [`UNPROTECTED`].
    Required,
    /// A realm on this PC: play without one if it cannot be set up.
    Preferred,
    /// The player chose to do without.
    Off,
}

/// Starts the error of a launch refused because the sandbox could not be set up, so the launcher
/// can ask the player instead.
pub const UNPROTECTED: &str = "Your PC could not put the game in its protective sandbox.";

/// What the client's crash reporter looks for beside `FreeRealms.exe` (`00d7d0c0`).
const UPLOADER: &str = "wws_crashreport_uploader.exe";
const UPLOADER_TEXT: &str = "Not a program. Free Realms looks for a file with this name when it starts, \
and can crash without one. The launcher made it.\r\n";

const CRASHED: u32 = 0xC000_0005;
/// (R) A crash later than this is not the start-up race.
const STARTING: Duration = Duration::from_secs(20);
const MAX_TRIES: u32 = 4;
const PAUSE: Duration = Duration::from_secs(1);
/// The login server forgets an unused session token after 60 s (`login_auth.rs` AUTH_LIFETIME), and
/// the client needs some of that to load. An older one is replaced before another try.
const TOKEN_FRESH: Duration = Duration::from_secs(20);

struct Running {
    process: OwnedHandle,
    job: Option<OwnedHandle>,
}

impl Running {
    /// The exit code once it has ended.
    fn ended(&self) -> std::io::Result<Option<u32>> {
        let (process, mut code) = (self.process.as_raw_handle(), 0);
        // SAFETY: a live process handle this value owns, and a local for the answer.
        match unsafe { WaitForSingleObject(process, 0) } {
            0x102 => Ok(None), // WAIT_TIMEOUT
            0 if unsafe { GetExitCodeProcess(process, &mut code) } != 0 => Ok(Some(code)),
            _ => Err(std::io::Error::last_os_error()),
        }
    }
}

/// Everything one start needs, kept for the next.
pub(crate) struct Start {
    pub root: PathBuf,
    pub arguments: Vec<String>,
    pub protection: Protection,
    pub endpoint: String,
    pub login: Box<dyn LoginProvider + Send>,
    /// When the session token in `arguments` was issued.
    pub issued: Instant,
}

impl Start {
    fn run(&self) -> Result<Running> {
        let executable = regular(&self.root, "FreeRealms.exe")?;
        let uploader = self.root.join(UPLOADER);
        if fs::symlink_metadata(&uploader).is_err()
            && let Err(error) = fs::write(&uploader, UPLOADER_TEXT)
        {
            log::warn!("{UPLOADER}: {error}; the game may need a few tries to start");
        }
        if self.protection != Protection::Off {
            match crate::sandbox::start(&self.root, &self.arguments, &self.root.join(".sandbox")) {
                Ok((process, job)) => {
                    return Ok(Running {
                        process,
                        job: Some(job),
                    });
                }
                Err(error) if self.protection == Protection::Required => {
                    return Err(format!("{UNPROTECTED} ({error})"));
                }
                Err(error) => log::warn!("sandbox: {error}; this PC's own realm starts without"),
            }
        }
        let child = Command::new(executable)
            .args(&self.arguments)
            .current_dir(&self.root)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW; no shell/batch execution.
            .spawn()
            .map_err(|_| "Could not start the supplied client. Prepared files and backups were preserved.")?;
        Ok(Running {
            process: child.into(),
            job: None,
        })
    }

    fn renew_login(&mut self) -> Result<()> {
        if self.issued.elapsed() < TOKEN_FRESH {
            return Ok(()); // unused: the crash comes before the client connects
        }
        let token = self.login.session(&self.endpoint)?;
        for argument in &mut self.arguments {
            if argument.starts_with("SessionId=") {
                *argument = format!("SessionId={}", token.0);
            }
        }
        self.issued = Instant::now();
        Ok(())
    }

    /// Whether the client that started at `since` got as far as its login connection, which is when
    /// it writes this log.
    fn reached_login(&self, since: SystemTime) -> bool {
        fs::metadata(self.root.join("Logs").join("Login.log"))
            .and_then(|log| log.modified())
            .is_ok_and(|written| written >= since)
    }
}

type Again = (Start, SystemTime, Result<Running>);

enum State {
    Running {
        now: Running,
        start: Start,
        since: SystemTime,
        clock: Instant,
    },
    /// Another try is on its way.
    Restarting(mpsc::Receiver<Again>),
    Ended(Ending),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Closed,
    /// It kept crashing as it started, or could not be started again.
    NeverStarted,
}

/// The running game. Dropping it ends a sandboxed one and cancels a pending restart.
pub struct Game {
    state: State,
    tries: u32,
    /// How the client last ended, for a problem report.
    code: Option<u32>,
    dropped: Arc<AtomicBool>,
}

impl Drop for Game {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Relaxed);
    }
}

impl Game {
    pub(crate) fn start(start: Start) -> Result<Self> {
        let (since, clock) = (SystemTime::now(), Instant::now());
        let now = start.run()?;
        Ok(Self {
            state: State::Running {
                now,
                start,
                since,
                clock,
            },
            tries: 1,
            code: None,
            dropped: Arc::default(),
        })
    }

    /// How the game ended, or `None` while it runs. Call it often: it also starts the client again
    /// after a start-up crash, without waiting for it.
    pub fn try_wait(&mut self) -> std::io::Result<Option<Ending>> {
        let next = match &self.state {
            State::Ended(ending) => return Ok(Some(*ending)),
            State::Running { now, .. } => match now.ended()? {
                None => return Ok(None),
                Some(code) => self.after(code),
            },
            State::Restarting(again) => match again.try_recv() {
                Err(TryRecvError::Empty) => return Ok(None),
                Ok((start, since, Ok(now))) => State::Running {
                    now,
                    start,
                    since,
                    clock: Instant::now(),
                },
                Ok((_, _, Err(error))) => {
                    log::warn!("the game could not be started again: {error}");
                    State::Ended(Ending::NeverStarted)
                }
                Err(TryRecvError::Disconnected) => State::Ended(Ending::NeverStarted),
            },
        };
        self.state = next;
        Ok(match self.state {
            State::Ended(ending) => Some(ending),
            _ => None,
        })
    }

    pub fn exit_code(&self) -> Option<u32> {
        self.code
    }

    /// What follows the running client's exit with `code`.
    fn after(&mut self, code: u32) -> State {
        self.code = Some(code);
        let State::Running {
            now,
            mut start,
            since,
            clock,
        } = std::mem::replace(&mut self.state, State::Ended(Ending::Closed))
        else {
            return State::Ended(Ending::Closed);
        };
        drop(now); // with it whatever the crashed client left running in its job
        if code != CRASHED || clock.elapsed() >= STARTING || start.reached_login(since) {
            return State::Ended(Ending::Closed);
        }
        log::warn!("the game crashed as it started (try {} of {MAX_TRIES})", self.tries);
        if self.tries >= MAX_TRIES {
            return State::Ended(Ending::NeverStarted);
        }
        self.tries += 1;
        let (sender, receiver) = mpsc::channel();
        let dropped = self.dropped.clone();
        thread::spawn(move || {
            thread::sleep(PAUSE);
            let renewed = start.renew_login();
            if dropped.load(Ordering::Relaxed) {
                return;
            }
            let since = SystemTime::now();
            let result = renewed.and_then(|()| start.run());
            if let Err(mpsc::SendError((_, _, Ok(unwanted)))) = sender.send((start, since, result))
                && unwanted.job.is_none()
            {
                // The launcher let go of the game meanwhile; a job would have ended it.
                // SAFETY: a live handle of the process started just above.
                unsafe { TerminateProcess(unwanted.process.as_raw_handle(), 1) };
            }
        });
        State::Restarting(receiver)
    }

    #[cfg(test)]
    pub(crate) fn id(&self) -> u32 {
        match &self.state {
            // SAFETY: a live process handle.
            State::Running { now, .. } => unsafe {
                windows_sys::Win32::System::Threading::GetProcessId(now.process.as_raw_handle())
            },
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionToken;

    /// Counts the logins a restart asks for.
    struct Logins(Arc<std::sync::atomic::AtomicU32>);
    impl LoginProvider for Logins {
        fn session(&mut self, _: &str) -> Result<SessionToken> {
            SessionToken::new(format!("fresh{}", self.0.fetch_add(1, Ordering::Relaxed)))
        }
    }

    struct Fake {
        root: PathBuf,
        logins: Arc<std::sync::atomic::AtomicU32>,
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.root.parent().unwrap());
        }
    }
    impl Fake {
        /// cmd.exe under the game's name, running `script`. Each start adds a line with its session
        /// to `Logs/starts`; `%N%` is how many there have been.
        fn new(name: &str, script: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("osfr-game-{name}-{}", std::process::id()))
                .join("client");
            let _ = fs::remove_dir_all(root.parent().unwrap());
            fs::create_dir_all(root.join("Logs")).unwrap();
            let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
            fs::copy(windows.join(r"System32\cmd.exe"), root.join("FreeRealms.exe")).unwrap();
            let count = "@echo off\r\n>>Logs\\starts echo %*\r\nset N=0\r\n\
                         for /f %%a in (Logs\\starts) do set /a N+=1 >nul\r\n";
            fs::write(root.join("fake.bat"), format!("{count}{script}\r\n")).unwrap();
            Self {
                root: root.canonicalize().unwrap(),
                logins: Arc::default(),
            }
        }

        fn start(&self, protection: Protection, issued: Instant) -> Game {
            Game::start(Start {
                root: self.root.clone(),
                arguments: ["/d", "/c", r".\fake.bat", "SessionId=first"].map(str::to_owned).into(),
                protection,
                endpoint: "127.0.0.1:20042".into(),
                login: Box::new(Logins(self.logins.clone())),
                issued,
            })
            .unwrap()
        }

        fn starts(&self) -> Vec<String> {
            let text = fs::read_to_string(self.root.join("Logs/starts")).unwrap_or_default();
            text.lines().map(|line| line.trim().to_owned()).collect()
        }
    }

    fn end(game: &mut Game) -> Ending {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if let Some(ending) = game.try_wait().unwrap() {
                return ending;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("the game never ended");
    }

    const CRASH: &str = "exit -1073741819";

    #[test]
    fn a_start_up_crash_starts_the_same_game_again() {
        for protection in [Protection::Required, Protection::Off] {
            let fake = Fake::new("twice", &format!("if %N% LSS 3 {CRASH}\r\nexit 0"));
            let mut game = fake.start(protection, Instant::now());
            assert_eq!(end(&mut game), Ending::Closed);
            assert_eq!(fake.starts(), ["SessionId=first"; 3], "{protection:?}");
            let uploader = fs::read_to_string(fake.root.join(UPLOADER)).unwrap();
            assert_eq!(uploader, UPLOADER_TEXT, "the crash reporter finds its file");
            assert_eq!(fake.logins.load(Ordering::Relaxed), 0, "the unused token still works");
        }
    }

    #[test]
    fn four_crashes_in_a_row_are_the_end_of_it() {
        let fake = Fake::new("always", CRASH);
        assert_eq!(end(&mut fake.start(Protection::Required, Instant::now())), Ending::NeverStarted);
        assert_eq!(fake.starts().len(), 4);
    }

    #[test]
    fn an_old_token_is_replaced_before_the_next_try() {
        let fake = Fake::new("token", &format!("if %N% LSS 2 {CRASH}\r\nexit 0"));
        let old = Instant::now().checked_sub(TOKEN_FRESH).unwrap();
        assert_eq!(end(&mut fake.start(Protection::Required, old)), Ending::Closed);
        assert_eq!(fake.starts(), ["SessionId=first", "SessionId=fresh0"]);
    }

    #[test]
    fn no_other_ending_starts_it_again() {
        // Another exit code, and a crash after the login connection.
        for (name, script) in [
            ("exit", "exit 27".to_owned()),
            ("other", "exit -1073740791".to_owned()),
            ("login", format!(">Logs\\Login.log echo connected\r\n{CRASH}")),
        ] {
            let fake = Fake::new(name, &script);
            let mut game = fake.start(Protection::Required, Instant::now());
            assert_eq!(end(&mut game), Ending::Closed, "{name}");
            assert_eq!(fake.starts().len(), 1, "{name}");
        }
        // The same crash once the start-up time is over.
        let fake = Fake::new("late", CRASH);
        let mut game = fake.start(Protection::Required, Instant::now());
        if let State::Running { clock, .. } = &mut game.state {
            *clock = clock.checked_sub(STARTING).unwrap();
        }
        assert_eq!(end(&mut game), Ending::Closed);
        assert_eq!(fake.starts().len(), 1);
    }

    #[test]
    fn letting_go_of_the_game_cancels_the_next_try() {
        for protection in [Protection::Required, Protection::Off] {
            let fake = Fake::new("dropped", CRASH);
            let mut game = fake.start(protection, Instant::now());
            while !matches!(game.state, State::Restarting(_)) {
                assert_eq!(game.try_wait().unwrap(), None);
                thread::sleep(Duration::from_millis(20));
            }
            drop(game);
            thread::sleep(PAUSE + Duration::from_millis(500));
            assert_eq!(fake.starts().len(), 1, "{protection:?}");
        }
    }
}
