//! The card service's line to the app that runs this server on a thread (`embedded`): what a TCP
//! stream is to the card window of a PC, without a port that others on the device could reach.
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

/// (R) Writes that may wait for the other end to read them. A login makes about eight.
const WAITING: usize = 256;

/// One end of the line. It never waits: reading gives `WouldBlock` while nothing has come and 0
/// once the other end is gone.
pub struct CardLine {
    inbox: Receiver<Vec<u8>>,
    outbox: SyncSender<Vec<u8>>,
    rest: Vec<u8>,
}

/// Both ends of a new line.
pub(super) fn line() -> (CardLine, CardLine) {
    let (to_server, from_app) = sync_channel(WAITING);
    let (to_app, from_server) = sync_channel(WAITING);
    let end = |inbox, outbox| CardLine { inbox, outbox, rest: Vec::new() };
    (end(from_server, to_server), end(from_app, to_app))
}

impl Read for CardLine {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.rest.is_empty() {
            self.rest = match self.inbox.try_recv() {
                Ok(bytes) => bytes,
                Err(TryRecvError::Empty) => return Err(ErrorKind::WouldBlock.into()),
                Err(TryRecvError::Disconnected) => return Ok(0),
            };
        }
        let length = buffer.len().min(self.rest.len());
        for (to, from) in buffer.iter_mut().zip(self.rest.drain(..length)) {
            *to = from;
        }
        Ok(length)
    }
}

impl Write for CardLine {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.outbox.try_send(bytes.to_vec()) {
            Ok(()) => Ok(bytes.len()),
            Err(TrySendError::Full(_)) => Err(ErrorKind::WouldBlock.into()),
            Err(TrySendError::Disconnected(_)) => Err(ErrorKind::BrokenPipe.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What a card connection talks over.
pub(super) enum Stream {
    Port(TcpStream),
    App(CardLine),
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Port(stream) => stream.read(buffer),
            Self::App(line) => line.read(buffer),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Port(stream) => stream.write(bytes),
            Self::App(line) => line.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Port(stream) => stream.flush(),
            Self::App(line) => line.flush(),
        }
    }
}
