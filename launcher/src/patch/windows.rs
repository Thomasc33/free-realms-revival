//! HTTPS and hashes from Windows itself (WinHTTP, CNG): already installed, so no crate, hand-rolled
//! TLS, crypto primitive, shell helper or global tool is needed.
use super::*;
use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
};
type Handle = *mut c_void;
#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSetTimeouts(
        handle: Handle,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpSetOption(handle: Handle, option: u32, buffer: *const c_void, length: u32)
    -> i32;
    fn WinHttpConnect(handle: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        handle: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referer: *const u16,
        types: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSendRequest(
        handle: Handle,
        headers: *const u16,
        length: u32,
        optional: *const c_void,
        optional_length: u32,
        total: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(handle: Handle, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        handle: Handle,
        level: u32,
        name: *const u16,
        buffer: *mut c_void,
        length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(handle: Handle, buffer: *mut c_void, length: u32, read: *mut u32)
    -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptOpenAlgorithmProvider(
        handle: *mut Handle,
        name: *const u16,
        provider: *const u16,
        flags: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(handle: Handle, flags: u32) -> i32;
    fn BCryptCreateHash(
        algorithm: Handle,
        hash: *mut Handle,
        object: *mut u8,
        object_size: u32,
        secret: *const u8,
        secret_size: u32,
        flags: u32,
    ) -> i32;
    fn BCryptHashData(hash: Handle, input: *const u8, length: u32, flags: u32) -> i32;
    fn BCryptFinishHash(hash: Handle, output: *mut u8, length: u32, flags: u32) -> i32;
    fn BCryptDestroyHash(hash: Handle) -> i32;
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
struct Internet(Handle);
impl Internet {
    fn new(handle: Handle) -> Result<Self> {
        if handle.is_null() {
            Err(crate::NO_CONNECTION.into())
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Internet {
    fn drop(&mut self) {
        // SAFETY: this wrapper uniquely owns the live WinHTTP handle.
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
/// One WinHTTP session for the whole process. Its connection pool keeps TLS connections alive
/// between requests: a session per request paid a new handshake for each of the full asset
/// install's ~100k files (measured about 300 ms per small file against 165 ms reused).
struct Session(Handle);
// SAFETY: WinHTTP session handles may be shared by synchronous requests on several threads;
// this one is created once, configured before it is shared, and never closed.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}
fn session() -> Result<Handle> {
    static SESSION: std::sync::OnceLock<std::result::Result<Session, String>> =
        std::sync::OnceLock::new();
    match SESSION.get_or_init(open_session) {
        Ok(session) => Ok(session.0),
        Err(error) => Err(error.clone()),
    }
}
fn open_session() -> std::result::Result<Session, String> {
    // SAFETY: the agent string is NUL terminated and lives through the call; the options
    // point at live u32 values of the stated size.
    unsafe {
        let session = Internet::new(WinHttpOpen(
            wide("FreeRealmsExpanded/patch-v1").as_ptr(),
            1,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 3000, 3000, 3000, 3000) == 0 {
            return Err("Could not set patch timeouts.".into());
        }
        // RECEIVE_RESPONSE_TIMEOUT bounds all headers, even when a peer
        // trickles bytes inside the ordinary per-read timeout. Cap total
        // headers too, before WinHTTP buffers the response.
        for (option, value) in [(7, 3000_u32), (91, 8192_u32)] {
            // Wine has no option 91; there the timeouts alone bound the headers.
            if WinHttpSetOption(session.0, option, (&value as *const u32).cast(), 4) == 0
                && !(option == 91 && crate::on_wine())
            {
                return Err("Could not bound patch response headers.".into());
            }
        }
        // Explicit TLS 1.2 minimum. TLS 1.3 can be enabled after fresh-PC acceptance.
        let tls12 = 0x800_u32;
        if WinHttpSetOption(session.0, 84, (&tls12 as *const u32).cast(), 4) == 0 {
            return Err("Could not configure patch TLS.".into());
        }
        let handle = session.0;
        std::mem::forget(session);
        Ok(Session(handle))
    }
}
pub(super) struct Response {
    request: Internet,
    _connection: Internet,
    pub status: u32,
    /// `None` when the server sent no Content-Length (chunked); downloads refuse that.
    pub length: Option<u64>,
    pub range: Option<String>,
    pub location: Option<String>,
}
fn header(request: Handle, kind: u32) -> Result<Option<String>> {
    let mut buffer = [0_u16; 4096];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: buffer and length are valid writable allocations. Null name
    // and index select the first standard header identified by kind.
    if unsafe {
        WinHttpQueryHeaders(
            request,
            kind,
            null(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            null_mut(),
        )
    } == 0
    {
        if io::Error::last_os_error().raw_os_error() == Some(12150) {
            return Ok(None);
        }
        return Err("Patch response headers are invalid or too large.".into());
    }
    if size as usize > std::mem::size_of_val(&buffer) || size % 2 != 0 {
        return Err("Invalid patch response header.".into());
    }
    Ok(Some(
        String::from_utf16_lossy(&buffer[..size as usize / 2])
            .trim_end_matches('\0')
            .into(),
    ))
}
pub(super) fn get(url: &Url, offset: u64) -> Result<Response> {
    send(url, offset, None)
}

/// GET, or POST with a JSON body (the server browser directory).
pub(super) fn send(url: &Url, offset: u64, body: Option<&[u8]>) -> Result<Response> {
    let session = session()?;
    // SAFETY: all UTF-16 inputs are NUL terminated and live through each
    // synchronous call. Response owns the connection and request handles in
    // dependency order; the session is the process-wide one, never closed.
    // No certificate validation flags are disabled; TLS belongs to WinHTTP.
    unsafe {
        let connection = Internet::new(WinHttpConnect(
            session,
            wide(&url.host).as_ptr(),
            url.port,
            0,
        ))?;
        let request = Internet::new(WinHttpOpenRequest(
            connection.0,
            wide(if body.is_some() { "POST" } else { "GET" }).as_ptr(),
            wide(&url.path).as_ptr(),
            wide("HTTP/1.1").as_ptr(),
            null(),
            null(),
            if url.tls { 0x800000 } else { 0 },
        ))?;
        // Disable redirects, cookies and automatic credential negotiation.
        let disabled = 7_u32;
        if WinHttpSetOption(request.0, 63, (&disabled as *const u32).cast(), 4) == 0 {
            return Err("Could not secure patch request.".into());
        }
        // Whoever takes a POST may have to ask another server first.
        let wait = 15_000_u32;
        if body.is_some()
            && (WinHttpSetTimeouts(request.0, 3000, 3000, 3000, wait as i32) == 0
                || WinHttpSetOption(request.0, 7, (&wait as *const u32).cast(), 4) == 0)
        {
            return Err("Could not set patch timeouts.".into());
        }
        let range = if offset > 0 {
            format!("Range: bytes={offset}-\r\n")
        } else {
            String::new()
        };
        let kind = if body.is_some() {
            "Content-Type: application/json\r\n"
        } else {
            ""
        };
        let headers = wide(&format!("Accept-Encoding: identity\r\n{kind}{range}"));
        if WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            body.map_or(null(), |b| b.as_ptr().cast()),
            body.map_or(0, |b| b.len() as u32),
            body.map_or(0, |b| b.len() as u32),
            0,
        ) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(match io::Error::last_os_error().raw_os_error() {
                Some(12037) => crate::WRONG_CLOCK, // ERROR_WINHTTP_SECURE_CERT_DATE_INVALID
                Some(12175) => crate::NOT_SECURE, // ERROR_WINHTTP_SECURE_FAILURE: any trouble with the certificate
                _ => crate::NO_CONNECTION,
            }
            .into());
        }
        let status = header(request.0, 19)?
            .ok_or("Missing patch HTTP status.")?
            .parse()
            .map_err(|_| "Invalid patch HTTP status.")?;
        let location = header(request.0, 33)?;
        let length = header(request.0, 5)?
            .map(|text| text.parse::<u64>())
            .transpose()
            .map_err(|_| "Invalid patch Content-Length.")?;
        if header(request.0, 29)?.is_some_and(|s| !s.eq_ignore_ascii_case("identity")) {
            return Err("Compressed patch responses are not accepted.".into());
        }
        let range = header(request.0, 53)?;
        Ok(Response {
            request,
            _connection: connection,
            status,
            length,
            range,
            location,
        })
    }
}
impl Read for Response {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut count = 0;
        let length = buffer.len().min(u32::MAX as usize) as u32;
        // SAFETY: buffer is writable for length; count is a live DWORD.
        if unsafe {
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr().cast(),
                length,
                &mut count,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(count as usize)
        }
    }
}
pub(super) struct Hash {
    hash: Handle,
    algorithm: Handle,
}
impl Hash {
    pub fn new() -> Result<Self> {
        Self::open("SHA256")
    }
    /// L073: the locale `.dir` header carries an MD5 of the `.dat`.
    pub fn open(name: &str) -> Result<Self> {
        let mut value = Self {
            hash: null_mut(),
            algorithm: null_mut(),
        };
        // SAFETY: output handles are writable. Windows allocates the hash
        // object when its buffer is null (Windows 7+); Drop frees both.
        unsafe {
            if BCryptOpenAlgorithmProvider(&mut value.algorithm, wide(name).as_ptr(), null(), 0)
                < 0
                || BCryptCreateHash(
                    value.algorithm,
                    &mut value.hash,
                    null_mut(),
                    0,
                    null(),
                    0,
                    0,
                ) < 0
            {
                return Err(format!("Windows {name} service unavailable.").into());
            }
        }
        Ok(value)
    }
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        // SAFETY: live hash and input allocation; callers use <=64 KiB.
        if unsafe { BCryptHashData(self.hash, bytes.as_ptr(), bytes.len() as u32, 0) } < 0 {
            return Err("SHA-256 failed.".into());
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
        // SAFETY: the caller sizes digest to the algorithm's output; hash is live.
        let length = digest.len() as u32;
        if unsafe { BCryptFinishHash(self.hash, digest.as_mut_ptr(), length, 0) } < 0 {
            return Err("Hash failed.".into());
        }
        Ok(())
    }
}
impl Drop for Hash {
    fn drop(&mut self) {
        // SAFETY: each non-null handle is owned uniquely, hash before provider.
        unsafe {
            if !self.hash.is_null() {
                BCryptDestroyHash(self.hash);
            }
            if !self.algorithm.is_null() {
                BCryptCloseAlgorithmProvider(self.algorithm, 0);
            }
        }
    }
}
