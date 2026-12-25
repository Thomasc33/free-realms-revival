//! Problem reports: what goes into one besides the player's own words, and the two ways out (the relay in
//! `relay/`, or GitHub's own form in the browser). Everything passes `scrub.rs` first. A report is public
//! for ever, so a log line is only used when it is known, and then only the parts that name nobody.
use crate::patch::{Url, post_json};
use crate::{Result, release::REPO};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The relay that files a report for a player without a GitHub account; empty: there is none.
/// `scripts/address.py --reports` changes it.
pub const REPORTS_URL: &str = "";

/// (R) Windows hands a web address to the browser only up to about 2,000 letters.
const LONGEST_LINK: usize = 2000;
const LOG_LINES: usize = 15;
const LOG_TAIL: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    Crash,
    Look,
    Quest,
    Hosting,
    #[default]
    Other,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::Crash, Self::Look, Self::Quest, Self::Hosting, Self::Other];

    pub fn label(self) -> &'static str {
        match self {
            Self::Crash => "Crash",
            Self::Look => "Something looks wrong",
            Self::Quest => "Quest or item",
            Self::Hosting => "Hosting",
            Self::Other => "Something else",
        }
    }

    /// As the relay knows it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Crash => "crash",
            Self::Look => "looks-wrong",
            Self::Quest => "quest-or-item",
            Self::Hosting => "hosting",
            Self::Other => "other",
        }
    }
}

/// Sends a report the player has read to the relay at `base` and returns the link to it.
pub fn send(base: &str, kind: Kind, title: &str, text: &str) -> Result<String> {
    let body = serde_json::json!({"version": 1, "kind": kind.id(), "title": title, "text": text});
    let url = Url::parse(&format!("{}/report", base.trim_end_matches('/')))?;
    let (status, reply) = post_json(&url, body.to_string().as_bytes())
        .map_err(|_| "The report service did not answer.".to_owned())?;
    match status {
        200 | 201 => serde_json::from_slice::<Value>(&reply)
            .ok()
            .and_then(|reply| issue_link(reply["url"].as_str()?))
            .ok_or_else(|| "The answer had no link to a report.".into()),
        429 => Err("There are too many reports right now.".into()),
        _ => Err(format!("The report service answered HTTP {status}.")),
    }
}

/// Only an issue of this project: the relay is a stranger too.
fn issue_link(url: &str) -> Option<String> {
    let number = url.strip_prefix(&format!("https://github.com/{REPO}/issues/"))?;
    let good = (1..=9).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    good.then(|| url.to_owned())
}

/// GitHub's own form with the report filled in, and whether the text fitted into the link.
pub fn form_link(title: &str, text: &str) -> (String, bool) {
    let start = format!("https://github.com/{REPO}/issues/new?template=report-a-problem.yml&title={}", encoded(title));
    let full = format!("{start}&what={}", encoded(text));
    if full.len() <= LONGEST_LINK { (full, true) } else { (start, false) }
}

fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Such as "Linux 6.8.0-45-generic aarch64".
#[cfg(unix)]
pub fn system() -> String {
    crate::platform::uname().map_or_else(|| "Unix".into(), |(system, _)| system)
}

/// Such as "Windows 10.0.26100".
#[cfg(windows)]
pub fn system() -> String {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(version: *mut Version) -> i32;
    }
    let size = std::mem::size_of::<Version>() as u32;
    let mut v = Version { size, major: 0, minor: 0, build: 0, platform: 0, pack: [0; 128] };
    // SAFETY: a live structure that states its own size, as the call asks.
    unsafe { RtlGetVersion(&mut v) };
    let wine = if crate::on_wine() { " (Wine)" } else { "" };
    format!("Windows {}.{}.{}{wine}", v.major, v.minor, v.build)
}

/// What the launcher's own log messages start with. The rest can name folders and people.
const LAUNCHER_LINES: [&str; 17] = [
    "Could not check for launcher updates",
    "Could not restore the previous launcher",
    "Launcher panic",
    "Welcome artwork",
    "card art",
    "card window",
    "character select names",
    "client fixes",
    "client text",
    "could not move",
    "extra game files",
    "mods",
    "run_native failed",
    "sandbox",
    "the game could not be started again",
    "the game crashed as it started",
    "wine",
];

pub fn launcher_line(level: log::Level, message: &str) -> Option<String> {
    let start = LAUNCHER_LINES.iter().find(|start| message.starts_with(**start))?;
    Some(format!("{level} {start}{}", os_error(message)))
}

/// " (os error 5)", when the message has one.
fn os_error(message: &str) -> String {
    let number = message.rsplit_once("(os error ").and_then(|(_, rest)| rest.split(')').next()?.parse::<i32>().ok());
    number.map_or_else(String::new, |n| format!(" (os error {n})"))
}

/// The last known lines of this PC's own servers, whose logs are in `folder`.
pub fn server_lines(folder: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for name in ["login", "gateway"] {
        let lines: Vec<String> = tail(&folder.join(format!("{name}.log")))
            .lines()
            .filter_map(server_line)
            .map(|line| format!("{name}: {line}"))
            .collect();
        all.extend_from_slice(&lines[lines.len().saturating_sub(LOG_LINES)..]);
    }
    all
}

fn tail(path: &Path) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        let from = file.metadata()?.len().saturating_sub(LOG_TAIL);
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        file.take(LOG_TAIL).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    String::from_utf8_lossy(&read().unwrap_or_default()).into_owned()
}

/// One line of the server's log, written anew from the parts known to be harmless.
fn server_line(line: &str) -> Option<String> {
    if let Some((_, place)) = line.split_once(" panicked at ") {
        // The folder is one on the PC that built the server.
        let place = place.rsplit(['/', '\\']).next()?.trim_end_matches(':');
        let (file, at) = place.split_once(".rs:")?;
        let known = plain_word(file) && at.bytes().all(|b| b.is_ascii_digit() || b == b':');
        return known.then(|| format!("panic in {file}.rs:{at}"));
    }
    if line.starts_with("osfr-gateway: ") || line.starts_with("osfr-login: ") {
        return Some(format!("stopped with an error{}", os_error(line)));
    }
    let row: Value = serde_json::from_str(line).ok()?;
    let event = row["event"].as_str().filter(|event| plain_word(event))?;
    let known = ["listening", "auth_listening", "stopped", "session_started", "session_ended", "session_silent", "slow_save", "world_ready", "mod_loaded"];
    let trouble = ["_error", "_failed", "_fault", "_refused", "_rejected", "_unhandled"];
    if !known.contains(&event) && !trouble.iter().any(|end| event.ends_with(end)) {
        return None;
    }
    let mut out = event.to_owned();
    for key in ["reason", "error", "stage", "direction", "class", "opcode", "count", "dev_tools", "longest_pass_ms", "unknown_port_packets", "undecodable", "unacknowledged", "kind", "ms", "untold"] {
        match &row[key] {
            Value::String(text) if plain_word(text) => out += &format!(" {key}={text}"),
            Value::String(text) => out += &os_error(text),
            value @ (Value::Bool(_) | Value::Number(_)) => out += &format!(" {key}={value}"),
            _ => (),
        }
    }
    Some(out)
}

/// A word out of our own code, such as `invalid_credentials`.
fn plain_word(text: &str) -> bool {
    (1..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// `scripts/address.py` changes them together.
    #[test]
    fn the_report_address_is_the_one_in_address_json() {
        let now: Value = serde_json::from_str(include_str!("../../address.json")).unwrap();
        assert_eq!(now["reports"].as_str(), Some(REPORTS_URL));
        assert!(REPORTS_URL.is_empty() || REPORTS_URL.starts_with("https://"));
    }

    #[test]
    fn only_a_link_to_an_issue_of_this_project_is_shown() {
        let ours = format!("https://github.com/{REPO}/issues/");
        assert!(issue_link(&format!("{ours}12")).is_some());
        for bad in ["", "new", "12?x=1", "12/../../../x", "1234567890", "-1"] {
            assert_eq!(issue_link(&format!("{ours}{bad}")), None, "{bad}");
        }
        assert_eq!(issue_link("https://github.com/octo/other/issues/12"), None);
        assert_eq!(issue_link(&format!("http://github.com/{REPO}/issues/12")), None);
    }

    /// One answer from a relay on this PC, and what it was sent.
    fn relay(status: &str, reply: &str) -> (Result<String>, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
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
        let result = send(&base, Kind::Crash, "It \"closed\"", &"é".repeat(6000));
        (result, server.join().unwrap())
    }

    #[test]
    fn a_report_is_posted_once_and_its_link_comes_back() {
        let url = format!("https://github.com/{REPO}/issues/7");
        let (sent, request) = relay("201 Created", &serde_json::json!({"url": url}).to_string());
        assert_eq!(sent.unwrap(), url);
        assert!(request.starts_with("POST /report HTTP/1.1\r\n"));
        let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!((body["version"].as_u64(), body["kind"].as_str()), (Some(1), Some("crash")));
        assert_eq!(body.as_object().unwrap().len(), 4, "nothing else is sent");

        assert!(relay("201 Created", r#"{"url":"https://example.com/issues/7"}"#).0.is_err());
        assert!(relay("302 Found\r\nLocation: http://127.0.0.1:1/x", "{}").0.unwrap_err().contains("302"));
        assert!(relay("429 Too Many Requests", "{}").0.unwrap_err().contains("too many"));
        assert!(send("http://example.com", Kind::Other, "a", "b").is_err(), "https only");
    }

    #[test]
    fn a_long_report_does_not_go_into_the_link() {
        let (link, whole) = form_link("Crash: A & b", "one\ntwo #3");
        assert!(whole);
        assert!(link.ends_with("&title=Crash%3A%20A%20%26%20b&what=one%0Atwo%20%233"), "{link}");
        let (link, whole) = form_link(&"é".repeat(100), &"é".repeat(400));
        assert!(!whole && !link.contains("&what=") && link.len() <= LONGEST_LINK);
    }

    #[test]
    fn a_log_line_is_used_only_when_known_and_only_its_harmless_parts() {
        for (line, expected) in [
            (r#"{"event":"listening","address":"203.0.113.7:20041","dev_tools":false}"#, Some("listening dev_tools=false")),
            (
                r#"{"event":"auth_refused","reason":"invalid_credentials","peer":"203.0.113.7:5"}"#,
                Some("auth_refused reason=invalid_credentials"),
            ),
            (r#"{"event":"lobby_refused","reason":"Rowan is not here"}"#, Some("lobby_refused")),
            (r#"{"event":"save_failed","error":"C:\\Users\\Rowan\\x: denied (os error 5)"}"#, Some("save_failed (os error 5)")),
            (r#"{"event":"mod_loaded","id":"rowans-mod","files":["a"]}"#, Some("mod_loaded")),
            (r#"{"event":"chat","text":"hello"}"#, None),
            (r#"{"event":"character_saved","state":{"guid":1}}"#, None),
            (r#"{"event":"Rowan_failed"}"#, None),
            ("thread 'main' (7) panicked at C:\\Users\\Rowan\\src\\combat.rs:12:3:", Some("panic in combat.rs:12:3")),
            ("thread 'main' panicked at Rowan says hi", None),
            ("osfr-gateway: C:\\Users\\Rowan: in use (os error 10048)", Some("stopped with an error (os error 10048)")),
            ("Rowan: hello everybody", None),
            ("", None),
        ] {
            assert_eq!(server_line(line).as_deref(), expected, "{line}");
        }
        let line = |text| launcher_line(log::Level::Warn, text);
        assert_eq!(line("sandbox: C:\\Users\\Rowan (os error 5); goes on").as_deref(), Some("WARN sandbox (os error 5)"));
        assert_eq!(line("something new about Rowan"), None);
    }

    #[test]
    fn only_the_last_lines_of_the_servers_logs_are_read() {
        let folder = std::env::temp_dir().join(format!("osfr-report-logs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let row = |n| format!("{{\"event\":\"x_failed\",\"count\":{n},\"peer\":\"203.0.113.7\"}}\n");
        std::fs::write(folder.join("gateway.log"), (0..9000).map(row).collect::<String>()).unwrap();
        let lines = server_lines(&folder);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(lines.len(), LOG_LINES);
        assert_eq!(lines.last().unwrap(), "gateway: x_failed count=8999");
        assert!(server_lines(&folder).is_empty());
    }

    #[test]
    fn the_windows_version_is_known() {
        let system = system();
        let good = if cfg!(windows) { "Windows " } else { "" };
        assert!(system.starts_with(good) && !system.starts_with("Windows 0.") && system.len() > 5, "{system}");
    }
}
