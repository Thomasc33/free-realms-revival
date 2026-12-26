//! HTTPS and hashes for macOS and Linux: ureq with rustls and Mozilla's root certificates, sha2 and
//! md-5. The same rules as `windows.rs`: TLS 1.2 or newer, no redirects, cookies, proxy or
//! compression, and 3 seconds for each step.
use super::*;
use sha2::Digest;
use std::{
    io,
    sync::{OnceLock, mpsc},
};

const STEP: Duration = Duration::from_secs(3);

/// One agent for the whole process: it keeps connections open between requests.
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(STEP)
            .timeout_read(STEP)
            .timeout_write(STEP)
            .redirects(0)
            .max_idle_connections_per_host(8)
            .user_agent("FreeRealmsExpanded/patch-v1")
            .build()
    })
}

pub(super) struct Response {
    body: Box<dyn Read + Send + Sync>,
    pub status: u32,
    /// `None` when the server sent no Content-Length (chunked); downloads refuse that.
    pub length: Option<u64>,
    pub range: Option<String>,
    pub location: Option<String>,
}

/// The words of rustls for a certificate that is too old, or not valid yet, by this computer's clock.
fn trouble(error: &str) -> &'static str {
    let dates = ["certificate expired", "certificate not valid yet"];
    if dates.iter().any(|words| error.contains(words)) {
        crate::WRONG_CLOCK
    } else if error.contains("invalid peer certificate") {
        crate::NOT_SECURE
    } else {
        crate::NO_CONNECTION
    }
}

pub(super) fn get(url: &Url, offset: u64) -> Result<Response> {
    send(url, offset, None)
}

/// GET, or POST with a JSON body (the server browser directory).
pub(super) fn send(url: &Url, offset: u64, body: Option<&[u8]>) -> Result<Response> {
    let scheme = if url.tls { "https" } else { "http" };
    let host = if url.host.contains(':') { format!("[{}]", url.host) } else { url.host.clone() };
    let address = format!("{scheme}://{host}:{}{}", url.port, url.path);
    let method = if body.is_some() { "POST" } else { "GET" };
    let mut request = agent().request(method, &address).set("Accept-Encoding", "identity");
    if offset > 0 {
        request = request.set("Range", &format!("bytes={offset}-"));
    }
    // Looking up the name, connecting and all headers together: a peer that trickles bytes stays
    // inside every single read's limit, so the wait for the whole answer is bounded here. Whoever
    // takes a POST may have to ask another server first.
    let limit = if body.is_some() { Duration::from_secs(15) } else { 2 * STEP };
    let body = body.map(<[u8]>::to_vec);
    let (sender, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let result = match body {
            Some(body) => request.timeout(limit).set("Content-Type", "application/json").send_bytes(&body),
            None => request.call(),
        };
        let _ = sender.send(match result {
            Ok(response) | Err(ureq::Error::Status(_, response)) => Ok(response),
            Err(ureq::Error::Transport(error)) => Err(trouble(&error.to_string())),
        });
    });
    let response = answer
        .recv_timeout(limit)
        .unwrap_or(Err(crate::NO_CONNECTION))?;
    let header = |name| response.header(name).map(str::to_owned);
    if header("Content-Encoding").is_some_and(|s| !s.eq_ignore_ascii_case("identity")) {
        return Err("Compressed patch responses are not accepted.".into());
    }
    let length = header("Content-Length")
        .map(|text| text.parse::<u64>())
        .transpose()
        .map_err(|_| "Invalid patch Content-Length.")?;
    Ok(Response {
        status: response.status().into(),
        length,
        range: header("Content-Range"),
        location: header("Location"),
        body: response.into_reader(),
    })
}

impl Read for Response {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.body.read(buffer)
    }
}

pub(super) enum Hash {
    Sha256(sha2::Sha256),
    Md5(md5::Md5),
}

impl Hash {
    pub fn new() -> Result<Self> {
        Self::open("SHA256")
    }
    /// L073: the locale `.dir` header carries an MD5 of the `.dat`.
    pub fn open(name: &str) -> Result<Self> {
        match name {
            "SHA256" => Ok(Self::Sha256(sha2::Sha256::new())),
            "MD5" => Ok(Self::Md5(md5::Md5::new())),
            _ => Err(format!("{name} is unavailable.")),
        }
    }
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        match self {
            Self::Sha256(hash) => hash.update(bytes),
            Self::Md5(hash) => hash.update(bytes),
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Result<[u8; 32]> {
        let mut digest = [0; 32];
        self.finish_to(&mut digest)?;
        Ok(digest)
    }
    /// `digest` must be exactly the algorithm's output size (32 SHA256, 16 MD5).
    pub fn finish_to(&mut self, digest: &mut [u8]) -> Result<()> {
        let bytes = match self {
            Self::Sha256(hash) => hash.finalize_reset().to_vec(),
            Self::Md5(hash) => hash.finalize_reset().to_vec(),
        };
        if bytes.len() != digest.len() {
            return Err("Hash failed.".into());
        }
        digest.copy_from_slice(&bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_clock_and_no_connection_have_their_own_words() {
        for words in ["certificate expired: verification time 1 (UNIX)", "certificate not valid yet: verification time 1 (UNIX)"] {
            let error = format!("https://example.com/: Connection Failed: tls connection init failed: invalid peer certificate: {words}");
            assert_eq!(trouble(&error), crate::WRONG_CLOCK);
        }
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let url = Url::parse(&format!("http://{closed}/file")).unwrap();
        assert_eq!(get(&url, 0).err().unwrap(), crate::NO_CONNECTION);
    }
}
