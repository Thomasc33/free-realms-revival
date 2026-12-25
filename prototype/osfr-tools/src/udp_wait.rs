//! One UDP receive that waits a moment and loses nothing.
//!
//! On Windows a receive timeout (`SO_RCVTIMEO`, what `set_read_timeout` sets) can swallow the
//! datagram that arrives as the wait ends: the call reports a timeout and the datagram is gone.
//! At a 10 ms timeout on a busy PC that was up to one in ten. So Windows waits for the socket to
//! be readable first, and then receives without waiting. Other systems keep their timeout.
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

/// (R) The longest an idle server waits for a datagram before its next turn.
const IDLE_WAIT: Duration = Duration::from_millis(10);

/// Bind a socket for [`receive`].
pub fn bind(address: SocketAddr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(address)?;
    #[cfg(not(windows))]
    socket.set_read_timeout(Some(IDLE_WAIT))?;
    Ok(socket)
}

/// The next datagram. With `wait`, up to `IDLE_WAIT` for one to arrive; without, only one that is
/// already here. `WouldBlock` or `TimedOut` means there was none. The socket blocks on return, so
/// a full send buffer does not fail a send.
pub fn receive(socket: &UdpSocket, buffer: &mut [u8], wait: bool) -> io::Result<(usize, SocketAddr)> {
    if wait {
        #[cfg(not(windows))]
        return socket.recv_from(buffer);
        #[cfg(windows)]
        if !readable(socket)? {
            return Err(io::ErrorKind::TimedOut.into());
        }
    }
    socket.set_nonblocking(true)?;
    let read = socket.recv_from(buffer);
    socket.set_nonblocking(false)?;
    // WSAENOBUFS: the datagram stays, so the next wait would end at once, too.
    #[cfg(windows)]
    if wait && read.as_ref().is_err_and(|error| error.raw_os_error() == Some(10055)) {
        std::thread::sleep(IDLE_WAIT);
    }
    read
}

/// Whether a datagram, or an error to collect, is waiting. Takes nothing from the socket.
#[cfg(windows)]
fn readable(socket: &UdpSocket) -> io::Result<bool> {
    use std::os::windows::io::{AsRawSocket, RawSocket};

    /// `WSAPOLLFD` of winsock2.h.
    #[repr(C)]
    struct PollFd {
        socket: RawSocket,
        events: i16,
        revents: i16,
    }
    const POLLRDNORM: i16 = 0x0100;
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn WSAPoll(sockets: *mut PollFd, count: u32, timeout_ms: i32) -> i32;
    }

    let mut poll = PollFd { socket: socket.as_raw_socket(), events: POLLRDNORM, revents: 0 };
    // SAFETY: `poll` is one valid WSAPOLLFD for the whole call, and `socket` stays open.
    match unsafe { WSAPoll(&mut poll, 1, IDLE_WAIT.as_millis() as i32) } {
        0 => Ok(false),
        count if count > 0 => Ok(true),
        _ => {
            let error = io::Error::last_os_error();
            // It failed at once. The server may go on (`nothing_received`), but not without a pause.
            std::thread::sleep(IDLE_WAIT);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn datagrams_that_arrive_as_the_wait_ends_are_not_lost() {
        let server = bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = server.local_addr().unwrap();
        let mut buffer = [0; 64];
        let none = receive(&server, &mut buffer, true).unwrap_err();
        assert!(crate::net_policy::nothing_received(&none), "{none}");
        let none = receive(&server, &mut buffer, false).unwrap_err();
        assert!(crate::net_policy::nothing_received(&none), "{none}");

        const COUNT: u32 = 200;
        let client = std::thread::spawn(move || {
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            for index in 0..COUNT {
                // Around the end of the wait, now a little before it and now a little after.
                std::thread::sleep(IDLE_WAIT - Duration::from_millis(1) + Duration::from_micros(u64::from(index % 20) * 100));
                client.send_to(&index.to_le_bytes(), address).unwrap();
            }
        });
        let (mut next, until) = (0, Instant::now() + Duration::from_secs(60));
        while next < COUNT && Instant::now() < until {
            match receive(&server, &mut buffer, true) {
                Ok((length, _)) => {
                    assert_eq!(buffer[..length], next.to_le_bytes(), "a datagram was lost");
                    next += 1;
                }
                Err(error) => assert!(crate::net_policy::nothing_received(&error), "{error}"),
            }
        }
        client.join().unwrap();
        assert_eq!(next, COUNT);
    }
}
