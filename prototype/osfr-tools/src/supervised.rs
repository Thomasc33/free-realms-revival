//! A clean stop for a server that another program runs (`freerealms-server`), the same on every
//! system: with `--stop-with-stdin` the parent holds the write end of our standard input, and its
//! end means "save and stop". It also ends us when the parent is killed, so no server is left
//! behind. What arrives on the pipe is never read as a command.
use std::io::{ErrorKind, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The flag that turns true once standard input ends (or fails).
pub fn stop_with_stdin() -> std::io::Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::Builder::new()
        .name("stop-with-stdin".into())
        .spawn(move || {
            wait_for_end(std::io::stdin().lock());
            flag.store(true, Ordering::Relaxed);
        })?;
    Ok(stop)
}

fn wait_for_end(mut input: impl Read) {
    let mut ignored = [0u8; 256];
    loop {
        match input.read(&mut ignored) {
            Ok(0) => return,
            Err(error) if error.kind() != ErrorKind::Interrupted => return,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_end_of_the_input_stops_the_server() {
        let mut input = std::io::Cursor::new(b"stop\nquit\n".repeat(100));
        super::wait_for_end(&mut input);
        assert_eq!(input.position(), 1000);
    }
}
