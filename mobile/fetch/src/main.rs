//! `fr-fetch <folder> [--repair] [--mobile-data]`: the phone's download, on a Mac.
use fr_fetch::{Fetcher, Phase};
use std::{process::ExitCode, time::Duration};

struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        eprintln!("[{}] {}", record.level(), record.args());
    }
    fn flush(&self) {}
}

fn main() -> ExitCode {
    let _ = log::set_logger(&Stderr).map(|()| log::set_max_level(log::LevelFilter::Info));
    let (options, folders): (Vec<_>, Vec<_>) = std::env::args().skip(1).partition(|arg| arg.starts_with("--"));
    let [folder] = &folders[..] else {
        eprintln!("fr-fetch <folder> [--repair] [--mobile-data]");
        return ExitCode::from(2);
    };
    let has = |name: &str| options.iter().any(|option| option == name);
    let mut fetcher = match Fetcher::new(folder.as_ref()) {
        Ok(fetcher) => fetcher,
        Err(error) => {
            eprintln!("{folder}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut last = fetcher.status();
    println!("{last:?}");
    fetcher.start(has("--mobile-data"), has("--repair"));
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let status = fetcher.status();
        if status != last {
            println!("{status:?}");
            last = status;
        }
        match status.phase {
            Phase::Ready => {
                println!("{}", fetcher.folder().unwrap_or_default().display());
                fetcher.tidy();
                return ExitCode::SUCCESS;
            }
            Phase::Failed => return ExitCode::FAILURE,
            _ => {}
        }
    }
}
