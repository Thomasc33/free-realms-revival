//! (R) The optional shared ID (`identity/DESIGN.md`): signing in at our issuer through the player's own browser, and the
//! issuer's signed statement for one login on one server. Off while `ISSUER_URL` is empty: then nothing is
//! contacted, nothing is shown and every login is as before. Solo play and joining never need it.
//!
//! The launcher never sees a Google, Apple or Discord token, only the issuer's session. A game server sees neither.
use crate::patch::{Url, post_json, sha256};
use crate::{Result, auth};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// The issuer (`identity/`), such as "https://shared-id.example.workers.dev"; empty: there is none.
pub const ISSUER_URL: &str = "";

/// What `linked_identity.rs` in the server reads: a statement for the login with this server, key and nonce.
pub(crate) const STATEMENT_BYTES: usize = 105;
/// `call`'s answer when the issuer no longer knows the session; `auth::login_at` looks for it.
pub(crate) const SESSION_ENDED: &str = "Your shared ID sign-in has ended. Sign in again in Settings; press Sign out first.";
/// (R) Long enough to type a password and use a second factor.
const BROWSER_WAIT: Duration = Duration::from_secs(300);
const REQUEST_WAIT: Duration = Duration::from_secs(2);
const DONE: &str = "<!doctype html><meta charset=utf-8><title>Shared ID</title><body style=\"font:18px system-ui;margin:3em\">\
    <p>You can close this page and go back to the launcher.";

/// Whether a server looks at shared IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    No,
    Welcome,
    Needed,
}

/// A signed-in launcher. No `Debug`: the text is a secret.
#[derive(Clone)]
pub struct Session(Zeroizing<String>);

fn session_file() -> Result<PathBuf> {
    let folder = auth::ensure_app_directory().map_err(|error| error.to_string())?;
    Ok(folder.join("shared-id.json"))
}

/// The saved session for the issuer at `base`. One from another issuer is never sent to this one.
pub fn saved(base: &str) -> Option<Session> {
    if base.is_empty() {
        return None;
    }
    read_session(&session_file().ok()?, base)
}

fn read_session(path: &Path, base: &str) -> Option<Session> {
    auth::regular_private(path).ok()?;
    let bytes = Zeroizing::new(crate::bounded_read(path, 4096).ok()?);
    let kept: Value = serde_json::from_slice(&bytes).ok()?;
    let session = kept["session"].as_str().filter(|text| random_text(text))?;
    (kept["issuer"].as_str() == Some(base)).then(|| Session(Zeroizing::new(session.to_owned())))
}

fn write_session(path: &Path, base: &str, session: &Session) -> Result<()> {
    forget_file(path)?;
    let text = Zeroizing::new(json!({"issuer": base, "session": *session.0}).to_string());
    auth::write_private(path, text.as_bytes()).map_err(|error| error.to_string())
}

fn forget_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err("Could not remove the saved sign-in.".into()),
        _ => Ok(()),
    }
}

/// One sign-in under way: the browser gets `url`, and this PC waits for it to come back.
pub struct SignIn {
    pub url: String,
    listener: TcpListener,
    state: String,
    verifier: Zeroizing<String>,
}

impl SignIn {
    pub fn begin(base: &str) -> Result<Self> {
        Url::parse(&format!("{base}/start"))?;
        let failed = |_: io::Error| "Could not listen for the browser on this computer.".to_owned();
        // Only this PC can reach it, at a port Windows picks.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let (state, verifier) = (random()?, Zeroizing::new(random()?));
        let challenge = base64url(&unhex::<32>(&sha256(verifier.as_bytes())?).ok_or("SHA-256 failed.")?);
        Ok(Self { url: format!("{base}/start?port={port}&challenge={challenge}&state={state}"), listener, state, verifier })
    }

    /// The one-time code, once the browser brings it. Anything else that connects is turned away.
    fn wait(&self, cancel: &AtomicBool, limit: Duration) -> Result<String> {
        let start = Instant::now();
        while start.elapsed() < limit {
            if cancel.load(Ordering::Relaxed) {
                return Err("Sign-in stopped.".into());
            }
            match self.listener.accept() {
                Ok((mut peer, _)) => {
                    let result = request_target(&mut peer).and_then(|target| self.answer(&target));
                    let (status, page) = if result.is_some() { ("200 OK", DONE) } else { ("404 Not Found", "") };
                    let _ = peer.write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
                             Referrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
                            page.len()
                        )
                        .as_bytes(),
                    );
                    if let Some(result) = result {
                        return result;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        Err("The browser did not come back in time. Try again.".into())
    }

    /// `None` for a request that is not the answer to this very sign-in.
    fn answer(&self, target: &str) -> Option<Result<String>> {
        let query = target.strip_prefix("/?")?;
        let of = |name: &str| query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='));
        if !bool::from(of("state")?.as_bytes().ct_eq(self.state.as_bytes())) {
            return None;
        }
        Some(match (of("code"), of("error")) {
            (Some(code), None) if random_text(code) => Ok(code.to_owned()),
            (None, Some("stopped")) => Err("You stopped the sign-in.".into()),
            _ => Err("The sign-in did not work. Try again.".into()),
        })
    }

    /// Waits for the browser, then signs in; with `session`, adds this way of signing in to it instead.
    pub fn finish(self, base: &str, session: Option<&Session>, cancel: &AtomicBool) -> Result<()> {
        let code = self.wait(cancel, BROWSER_WAIT)?;
        self.collect(base, session, &code)?.map_or(Ok(()), |new| write_session(&session_file()?, base, &new))
    }

    fn collect(&self, base: &str, session: Option<&Session>, code: &str) -> Result<Option<Session>> {
        if let Some(session) = session {
            let body = json!({"session": *session.0, "code": code, "verifier": *self.verifier});
            return call(base, "/link", &body).map(|_| None);
        }
        let reply = call(base, "/token", &json!({"code": code, "verifier": *self.verifier}))?;
        let new = reply["session"].as_str().filter(|text| random_text(text));
        let new = new.ok_or("The shared ID service gave an answer the launcher does not know.")?;
        Ok(Some(Session(Zeroizing::new(new.to_owned()))))
    }
}

/// The path and query of one short GET request.
fn request_target(peer: &mut TcpStream) -> Option<String> {
    let start = Instant::now();
    peer.set_nonblocking(false).ok()?;
    peer.set_write_timeout(Some(REQUEST_WAIT)).ok()?;
    let (mut request, mut buffer) = (Vec::new(), [0; 1024]);
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let left = REQUEST_WAIT.checked_sub(start.elapsed()).filter(|left| !left.is_zero())?;
        peer.set_read_timeout(Some(left)).ok()?;
        let count = peer.read(&mut buffer).ok().filter(|count| *count > 0)?;
        request.extend_from_slice(&buffer[..count]);
        if request.len() > 16 * 1024 {
            return None;
        }
    }
    let line = std::str::from_utf8(request.split(|b| *b == b'\r').next()?).ok()?;
    Some(line.strip_prefix("GET ")?.strip_suffix(" HTTP/1.1")?.to_owned())
}

fn call(base: &str, path: &str, body: &Value) -> Result<Value> {
    let body = Zeroizing::new(body.to_string());
    let (status, reply) = post_json(&Url::parse(&format!("{base}{path}"))?, body.as_bytes())
        .map_err(|_| "The shared ID service did not answer.".to_owned())?;
    match status {
        200 => serde_json::from_slice(&reply).map_err(|_| "The shared ID service gave an odd answer.".into()),
        401 => Err(SESSION_ENDED.into()),
        403 => Err("This shared ID is blocked.".into()),
        409 => Err("This sign-in belongs to another shared ID, or to a blocked one.".into()),
        429 => Err("Too many tries. Wait a minute.".into()),
        _ => Err(format!("The shared ID service answered HTTP {status}.")),
    }
}

/// Signs this launcher out. The saved session goes even when the service cannot be told.
pub fn sign_out(base: &str) -> Result<()> {
    let session = saved(base);
    forget_file(&session_file()?)?;
    session.map_or(Ok(()), |session| call(base, "/signout", &json!({"session": *session.0})).map(|_| ()))
}

/// Deletes the shared ID at the service. The saved session stays if that failed, so that the player can try again.
pub fn delete(base: &str) -> Result<()> {
    let session = saved(base).ok_or("Sign in first.")?;
    call(base, "/delete", &json!({"session": *session.0}))?;
    forget_file(&session_file()?)
}

/// Everything the service holds about the player, to read or keep.
pub fn my_data(base: &str) -> Result<String> {
    let session = saved(base).ok_or("Sign in first.")?;
    let data = call(base, "/me", &json!({"session": *session.0}))?;
    serde_json::to_string_pretty(&data).map_err(|error| error.to_string())
}

/// Asks a server whether it looks at shared IDs. An older one refuses the question, which means no.
pub(crate) fn wanted(server: SocketAddr) -> Wanted {
    match auth::exchange(server, b"AUTH2\x06\0\0\0\0").map(|reply| reply[1]) {
        Ok(1) => Wanted::Welcome,
        Ok(2) => Wanted::Needed,
        _ => Wanted::No,
    }
}

/// The issuer's statement for one login. It names the server that `server` pins, not one the network chose.
pub(crate) fn statement(
    base: &str,
    session: &Session,
    server: &[u8; 32],
    key: &[u8; 32],
    nonce: &[u8],
) -> Result<[u8; STATEMENT_BYTES]> {
    let body = json!({"session": *session.0, "server": auth::hex(server), "key": auth::hex(key), "nonce": auth::hex(nonce)});
    let reply = call(base, "/assert", &body)?;
    reply["assertion"].as_str().and_then(unhex).ok_or_else(|| "The shared ID service gave an odd answer.".into())
}

fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "The operating system gave no random numbers.")?;
    Ok(base64url(&bytes))
}

/// 32 bytes in base64url.
fn random_text(text: &str) -> bool {
    text.len() == 43 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let bits = three.iter().fold(0u32, |bits, byte| bits << 8 | u32::from(*byte)) << (8 * (3 - three.len()));
        for index in 0..=three.len() {
            out.push(LETTERS[(bits >> (18 - 6 * index) & 63) as usize] as char);
        }
    }
    out
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "cccccccccccccccccccccccccccccccccccccccccc_";

    #[test]
    fn it_is_off_until_an_issuer_is_configured() {
        assert!(ISSUER_URL.is_empty() || (ISSUER_URL.starts_with("https://") && !ISSUER_URL.ends_with('/')));
        assert!(saved("").is_none());
        assert!(SignIn::begin("http://example.com").is_err(), "https only");
    }

    #[test]
    fn base64url_and_the_pkce_example_of_rfc_7636() {
        for (bytes, text) in [(&b""[..], ""), (b"f", "Zg"), (b"fo", "Zm8"), (b"foo", "Zm9v"), (&[0xfb, 0xff], "-_8")] {
            assert_eq!(base64url(bytes), text);
        }
        let digest = sha256(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap();
        assert_eq!(base64url(&unhex::<32>(&digest).unwrap()), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    fn get(port: u16, request: &str) -> String {
        let mut peer = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        peer.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        let _ = peer.read_to_string(&mut reply);
        reply
    }

    fn port_of(sign_in: &SignIn) -> u16 {
        sign_in.listener.local_addr().unwrap().port()
    }

    #[test]
    fn only_the_browsers_answer_to_this_sign_in_ends_the_wait() {
        let sign_in = SignIn::begin("https://id.example").unwrap();
        let (port, state) = (port_of(&sign_in), sign_in.state.clone());
        assert!(sign_in.url.starts_with(&format!("https://id.example/start?port={port}&challenge=")));
        assert!(!sign_in.url.contains(sign_in.verifier.as_str()), "the secret half stays here");
        let visitor = std::thread::spawn(move || {
            let other = "x".repeat(43);
            for target in ["/favicon.ico".to_owned(), "/".into(), format!("/?code={CODE}"), format!("/?code={CODE}&state={other}")] {
                assert!(get(port, &format!("GET {target} HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 404"), "{target}");
            }
            assert!(get(port, &format!("POST /?code={CODE}&state={state} HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 404"));
            assert!(get(port, "\u{e9}\r\n\r\n").starts_with("HTTP/1.1 404"));
            get(port, &format!("GET /?code={CODE}&state={state} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"))
        });
        assert_eq!(sign_in.wait(&AtomicBool::new(false), Duration::from_secs(20)).unwrap(), CODE);
        assert!(visitor.join().unwrap().starts_with("HTTP/1.1 200"));

        let state = &sign_in.state;
        for query in [format!("error=stopped&state={state}"), format!("code=short&state={state}"), format!("state={state}")] {
            assert!(sign_in.answer(&format!("/?{query}")).unwrap().is_err(), "{query}");
        }
        assert!(sign_in.wait(&AtomicBool::new(true), Duration::from_secs(20)).unwrap_err().contains("stopped"));
        assert!(sign_in.wait(&AtomicBool::new(false), Duration::ZERO).unwrap_err().contains("in time"));
    }

    /// One answer from an issuer on this PC, and the path and JSON it was sent.
    fn issuer<T>(status: &str, reply: &str, ask: impl FnOnce(&str) -> T) -> (T, String, Value) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let answer = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
        let server = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let (mut request, mut buffer) = (Vec::new(), [0; 4096]);
            while !request.ends_with(b"}") {
                let count = peer.read(&mut buffer).unwrap();
                assert!(count > 0, "the request ended early");
                request.extend_from_slice(&buffer[..count]);
            }
            peer.write_all(answer.as_bytes()).unwrap();
            String::from_utf8(request).unwrap()
        });
        let result = ask(&base);
        let request = server.join().unwrap();
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        (result, head.split(' ').nth(1).unwrap().to_owned(), serde_json::from_str(body).unwrap())
    }

    fn session() -> Session {
        Session(Zeroizing::new("s".repeat(43)))
    }

    #[test]
    fn a_code_becomes_a_session_or_is_linked_to_one() {
        let sign_in = SignIn::begin("https://id.example").unwrap();
        let reply = json!({"session": "n".repeat(43), "expires": 1}).to_string();
        let (new, path, body) = issuer("200 OK", &reply, |base| sign_in.collect(base, None, CODE));
        assert_eq!((new.unwrap().unwrap().0.as_str(), path.as_str()), ("n".repeat(43).as_str(), "/token"));
        assert_eq!(body, json!({"code": CODE, "verifier": *sign_in.verifier}));

        let (linked, path, body) = issuer("200 OK", "{}", |base| sign_in.collect(base, Some(&session()), CODE));
        assert!(linked.unwrap().is_none() && path == "/link" && body["session"] == "s".repeat(43));

        for (status, reply) in [("200 OK", "{}"), ("200 OK", "["), ("200 OK", r#"{"session":"x"}"#), ("400 Bad Request", "{}")] {
            assert!(issuer(status, reply, |base| sign_in.collect(base, None, CODE)).0.is_err(), "{reply}");
        }
    }

    #[test]
    fn a_statement_is_asked_for_this_server_key_and_nonce_only() {
        let ask = |base: &str| statement(base, &session(), &[1; 32], &[2; 32], &[3; 32]);
        let good = json!({"assertion": "ab".repeat(STATEMENT_BYTES), "lifetime": 120}).to_string();
        let (made, path, body) = issuer("200 OK", &good, ask);
        assert_eq!((made.unwrap(), path.as_str()), ([0xab; STATEMENT_BYTES], "/assert"));
        let expected = json!({"session": "s".repeat(43), "server": "01".repeat(32), "key": "02".repeat(32), "nonce": "03".repeat(32)});
        assert_eq!(body, expected, "nothing else is sent");
        for bad in ["{}", r#"{"assertion":"ab"}"#, r#"{"assertion":7}"#] {
            assert!(issuer("200 OK", bad, ask).0.is_err());
        }
        for (status, word) in [("401 Unauthorized", "Sign in again"), ("403 Forbidden", "blocked"), ("503 Unavailable", "503")] {
            assert!(issuer(status, "{}", ask).0.unwrap_err().contains(word));
        }
        assert!(statement("http://127.0.0.1:1", &session(), &[1; 32], &[2; 32], &[3; 32]).unwrap_err().contains("not answer"));
    }

    #[test]
    fn a_server_says_whether_it_wants_a_shared_id() {
        for (first, second, expected) in [(1, 1, Wanted::Welcome), (1, 2, Wanted::Needed), (0, 0, Wanted::No), (1, 9, Wanted::No)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut peer, _) = listener.accept().unwrap();
                let mut frame = [0; 14];
                peer.read_exact(&mut frame).unwrap();
                assert_eq!(&frame, b"\x0a\0\0\0AUTH2\x06\0\0\0\0");
                let mut reply = [0; 69];
                (reply[0], reply[1]) = (first, second);
                peer.write_all(&reply).unwrap();
            });
            assert_eq!(wanted(address), expected);
            server.join().unwrap();
        }
    }

    /// A whole login against a server and an issuer on this PC. The profile folder is the process's own, so this runs
    /// in a child process with a home of its own.
    #[test]
    fn a_login_shows_the_shared_id_only_to_a_server_that_asks_and_never_depends_on_it() {
        const NAME: &str = "account_link::tests::a_login_shows_the_shared_id_only_to_a_server_that_asks_and_never_depends_on_it";
        if std::env::var_os("SHARED_ID_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!("osfr-shared-id-{}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env("SHARED_ID_CHILD", "1")
                .env("APPDATA", &root)
                .env("HOME", &root)
                .env("XDG_CONFIG_HOME", &root)
                .output()
                .unwrap();
            fs::remove_dir_all(&root).unwrap();
            assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
            assert!(String::from_utf8_lossy(&run.stdout).contains("1 passed"));
            return;
        }
        /// Answers each connection in turn and gives back what it was asked.
        fn realm(replies: Vec<[u8; 69]>) -> (SocketAddr, std::thread::JoinHandle<Vec<Vec<u8>>>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let answer = |reply: [u8; 69]| {
                    let (mut peer, _) = listener.accept().unwrap();
                    let mut size = [0; 4];
                    peer.read_exact(&mut size).unwrap();
                    let mut body = vec![0; u32::from_le_bytes(size) as usize];
                    peer.read_exact(&mut body).unwrap();
                    peer.write_all(&reply).unwrap();
                    body
                };
                replies.into_iter().map(answer).collect()
            });
            (address, server)
        }
        let reply = |parts: &[&[u8]]| {
            let mut out = [0; 69];
            let bytes = parts.concat();
            out[..bytes.len()].copy_from_slice(&bytes);
            out
        };
        let asks = |mode| reply(&[&[1, mode]]);
        let challenge = reply(&[&[1], &[42; 32], &[9; 32], &60u32.to_le_bytes()]);
        let (token, refused) = (reply(&[&[1], &[b'a'; 32]]), [0; 69]);
        let login = |id: &str, issuer: &str, replies: Vec<[u8; 69]>| {
            let (address, server) = realm(replies);
            let profile = auth::Profile::new(id, "Test", &address.to_string(), [42; 32], "acct_001").unwrap();
            auth::save_profile(&profile).unwrap();
            let result = auth::login_with(&profile, address, issuer).map(|_| ());
            (result, server.join().unwrap())
        };

        // Without an issuer nothing changes: a challenge and a proof.
        let (result, asked) = login("off", "", vec![challenge, token]);
        assert_eq!((result, asked.len(), asked[1].len(), asked[1][5]), (Ok(()), 2, 134, 2));

        let good = json!({"assertion": "ab".repeat(STATEMENT_BYTES)}).to_string();
        let ((result, asked), path, body) = issuer("200 OK", &good, |base| {
            write_session(&session_file().unwrap(), base, &session()).unwrap();
            assert!(saved(base).is_some() && saved("https://another.example").is_none());
            login("asks", base, vec![asks(1), challenge, token])
        });
        assert_eq!((result, path.as_str()), (Ok(()), "/assert"));
        let proof = &asked[2];
        assert_eq!((proof.len(), proof[5]), (239, 5));
        assert_eq!(proof[134..], [0xab; STATEMENT_BYTES]);
        assert_eq!(body["server"], "2a".repeat(32));
        assert_eq!((body["key"].clone(), body["nonce"].clone()), (json!(auth::hex(&proof[38..70])), json!("09".repeat(32))));

        // Nothing listens at the issuer any more: the login goes on without it, and the server decides.
        let base = "http://127.0.0.1:1";
        write_session(&session_file().unwrap(), base, &session()).unwrap();
        let (result, asked) = login("down", base, vec![asks(2), challenge, token]);
        assert_eq!((result, asked[2].len()), (Ok(()), 134));
        let (result, _) = login("needs", base, vec![asks(2), challenge, refused]);
        assert_eq!(result, Err(auth::AuthError::SharedIdNeeded));
        let (result, _) = login("plain", base, vec![refused, challenge, refused]);
        assert_eq!(result, Err(auth::AuthError::Refused));
        forget_file(&session_file().unwrap()).unwrap();
        assert!(saved(base).is_none());
    }
}
