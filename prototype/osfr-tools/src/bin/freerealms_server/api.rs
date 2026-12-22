//! The gateway's admin API (`osfr_gateway/admin_http.rs`) as this program uses it: loopback only,
//! signed in with the console account's key. HTTP/1.1 JSON with a length and `Connection: close`,
//! as in the launcher's `admin_api.rs`. One sign-in serves every command: the gateway limits how
//! often anyone may sign in, so the session is kept in `run/`, private like the key itself.
use super::files::{Console, World};
use super::system::{clean, write_private};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const MAX_REPLY: usize = 8 * 1024 * 1024;
const INVALID: &str = "The game server gave an answer this program does not understand.";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Session {
    address: SocketAddr,
    token: String,
    csrf: String,
}

impl Session {
    /// The kept session while the gateway still takes it, else a new one.
    pub fn open(world: &World, address: SocketAddr) -> Result<Self, String> {
        let kept = std::fs::read(world.session()).ok().and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok());
        if let Some(kept) = kept.filter(|kept| kept.address == address && address.ip().is_loopback())
            && kept.get("/me").is_ok()
        {
            return Ok(kept);
        }
        let console = world.console().ok_or("The console key is missing. Stop the server and start it again.")?;
        let session = Self::sign_in(address, &console)?;
        write_private(&world.session(), json!(session).to_string().as_bytes())?;
        Ok(session)
    }

    fn sign_in(address: SocketAddr, console: &Console) -> Result<Self, String> {
        if !address.ip().is_loopback() || address.port() == 0 {
            return Err("The admin service must be on this computer.".into());
        }
        let ask = json!({"account": console.handle});
        let challenge = request(address, None, "/login/challenge", Some(&ask))?;
        let field = |name: &str| challenge[name].as_str().and_then(unhex32).ok_or(INVALID);
        let (server, nonce) = (field("server_id")?, field("nonce")?);
        // Never sign a game login for whoever answers on this port: the panel has its own id.
        if server != <[u8; 32]>::from(Sha256::digest(b"osfr-admin-panel-v1")) {
            return Err(INVALID.into());
        }
        let key = SigningKey::from_bytes(&console.seed);
        let message = osfr_tools::login_auth::signing_message(&server, &nonce, &console.handle)
            .map_err(|_| INVALID)?;
        let proof = json!({
            "account": console.handle,
            "nonce": challenge["nonce"],
            "public_key": hex(key.verifying_key().as_bytes()),
            "signature": hex(&key.sign(&message).to_bytes()),
        });
        let login = request(address, None, "/login", Some(&proof))?;
        let secret = |name: &str, length: usize| {
            login[name]
                .as_str()
                .filter(|text| text.len() == length && text.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned)
                .ok_or(INVALID)
        };
        Ok(Self { address, token: secret("token", 64)?, csrf: secret("csrf", 32)? })
    }

    pub fn get(&self, path: &str) -> Result<Value, String> {
        request(self.address, Some(self), path, None)
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        request(self.address, Some(self), path, Some(body))
    }
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|b| [DIGITS[usize::from(b >> 4)] as char, DIGITS[usize::from(b & 15)] as char])
        .collect()
}

pub fn unhex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; 32];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Text for a query string.
pub fn query(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("%{}", hex(&[b]))
            }
        })
        .collect()
}

/// The gateway's own words when its world was too busy to answer (`admin_http.rs` `world_within`).
const BUSY: &str = "the world loop did not answer in time";

fn request(address: SocketAddr, session: Option<&Session>, path: &str, body: Option<&Value>) -> Result<Value, String> {
    patiently(body.is_none(), Duration::from_secs(20), || exchange(address, session, path, body))
}

/// Asking again is safe only when the question changes nothing.
fn patiently(only_reads: bool, patience: Duration, mut ask: impl FnMut() -> Result<Value, String>) -> Result<Value, String> {
    let deadline = Instant::now() + patience;
    loop {
        match ask() {
            Err(why) if why == BUSY && !only_reads => {
                return Err("The game server is very busy and did not confirm this. Check whether it worked before you try again.".into());
            }
            Err(why) if why == BUSY && Instant::now() >= deadline => {
                return Err("The game server is very busy. Try again in a minute.".into());
            }
            Err(why) if why == BUSY => std::thread::sleep(Duration::from_millis(250)),
            answer => return answer,
        }
    }
}

fn exchange(address: SocketAddr, session: Option<&Session>, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let network = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
            "The game server took too long to answer. Check what happened before you try again.".to_owned()
        }
        _ => format!("Cannot reach the running server: {error}"),
    };
    let method = if body.is_some() { "POST" } else { "GET" };
    let body = body.map(Value::to_string).unwrap_or_default();
    let mut wire = format!(
        "{method} /admin/api{path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(session) = session {
        wire += &format!("Authorization: Bearer {}\r\n", session.token);
        if method == "POST" {
            wire += &format!("X-CSRF-Token: {}\r\n", session.csrf);
        }
    }
    wire += "\r\n";
    wire += &body;
    // The gateway gives a world edit 30 s. An edit is never sent twice: a timeout does not mean
    // that it was not made.
    let deadline = Instant::now() + Duration::from_secs(35);
    let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(network)?;
    socket.set_write_timeout(Some(Duration::from_secs(5))).map_err(network)?;
    socket.write_all(wire.as_bytes()).map_err(network)?;
    let (mut reply, mut chunk) = (Vec::new(), [0u8; 8192]);
    loop {
        let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
        socket.set_read_timeout(Some(left)).map_err(network)?;
        match socket.read(&mut chunk).map_err(network)? {
            0 => break,
            n => reply.extend_from_slice(&chunk[..n]),
        }
        if reply.len() > MAX_REPLY || Instant::now() >= deadline {
            return Err(INVALID.into());
        }
    }
    response(&reply)
}

fn response(bytes: &[u8]) -> Result<Value, String> {
    let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").ok_or(INVALID)?;
    let head = std::str::from_utf8(&bytes[..end]).map_err(|_| INVALID)?;
    let status: u16 = head
        .strip_prefix("HTTP/1.1 ")
        .and_then(|rest| rest.get(..3))
        .and_then(|code| code.parse().ok())
        .ok_or(INVALID)?;
    let length = head.split("\r\n").skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().ok())?
    });
    let body = &bytes[end + 4..];
    if length != Some(body.len()) {
        return Err(INVALID.into());
    }
    let data: Value = serde_json::from_slice(body).map_err(|_| INVALID)?;
    if status == 200 {
        Ok(data)
    } else {
        Err(data["error"].as_str().map_or_else(|| INVALID.to_owned(), clean))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_is_ever_signed_in_to() {
        let console = Console { account: 1, handle: "console-1".into(), seed: [7; 32] };
        for address in ["192.0.2.1:1", "0.0.0.0:1", "127.0.0.1:0"] {
            assert!(Session::sign_in(address.parse().unwrap(), &console).is_err());
        }
    }

    #[test]
    fn a_reply_is_whole_json_or_a_cleaned_refusal() {
        assert!(response(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{}").is_err());
        assert!(response(b"HTTP/1.1 200 OK\r\n\r\n{}").is_err());
        assert!(response(b"garbage").is_err());
        assert_eq!(response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").unwrap(), json!({}));
        let body = r#"{"error":"no\u001b[31m such\nplayer"}"#;
        let wire = format!("HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        assert_eq!(response(wire.as_bytes()).unwrap_err(), "no [31m such player");
    }

    #[test]
    fn a_busy_server_is_asked_again_only_when_that_changes_nothing() {
        let run = |only_reads, patience, busy| {
            let mut asked = 0;
            let answer = patiently(only_reads, patience, || {
                asked += 1;
                if asked <= busy { Err(BUSY.into()) } else { Ok(json!(1)) }
            });
            (asked, answer)
        };
        let long = Duration::from_secs(20);
        assert_eq!(run(true, long, 2), (3, Ok(json!(1))));
        let (asked, answer) = run(false, long, 2);
        assert_eq!(asked, 1);
        assert!(answer.unwrap_err().contains("did not confirm"));
        assert_eq!(run(true, Duration::ZERO, 2).0, 1);
        assert_eq!(patiently(true, long, || Err("no such player".into())).unwrap_err(), "no such player");
    }

    #[test]
    fn hex_and_queries() {
        let key: [u8; 32] = std::array::from_fn(|i| (i * 7) as u8);
        assert_eq!(unhex32(&hex(&key)), Some(key));
        for bad in ["", "ab", &"g".repeat(64), &"\u{e9}".repeat(32)] {
            assert_eq!(unhex32(bad), None);
        }
        assert_eq!(query("Bo \u{e9}&"), "Bo%20%c3%a9%26");
    }
}
