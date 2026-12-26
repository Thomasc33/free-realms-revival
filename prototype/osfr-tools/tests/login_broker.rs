//! Headless launcher client and real LoginUdp_6 route checks. Synthetic keys only.
use ed25519_dalek::{Signer, SigningKey};
use osfr_tools::{
    account::{AccountFlags, SlotPolicy},
    account_store::{AccountRole, AccountStore},
    login::{self, Rc4},
    login_auth::{login_handle_hash, signing_message},
    session::decode_controls,
    soe::{
        CUMULATIVE_ACK, Codec, RELIABLE_DATA, RELIABLE_FRAGMENT, ReliableReceiver, SELECTIVE_ACK,
    },
    soe_send::{ReliableSender, SenderConfig},
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream, UdpSocket},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

const SERVER: [u8; 32] = [42; 32];
/// Upper bound for any wait on a child process; never a pace. Parallel suites starve
/// the services for seconds, so fixed 2-5 s waits flaked in principle (W157).
const PATIENCE: Duration = Duration::from_secs(30);
const HANDLE: &str = "acct_001";
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Server {
    child: Child,
    directory: PathBuf,
    auth: SocketAddr,
    udp: SocketAddr,
    _output: BufReader<ChildStdout>,
}
impl Server {
    fn start(secure: bool) -> Self {
        Self::start_at(secure, "127.0.0.1:0".parse().unwrap(), false)
    }

    fn start_at(secure: bool, auth_bind: SocketAddr, allow_lan: bool) -> Self {
        Self::launch(secure, auth_bind, allow_lan, &[])
    }

    /// L070: a secure loopback realm started with enrolment flags.
    fn open(flags: &[&str]) -> Self {
        Self::launch(true, "127.0.0.1:0".parse().unwrap(), false, flags)
    }

    fn launch(secure: bool, auth_bind: SocketAddr, allow_lan: bool, flags: &[&str]) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        let directory = root.join(format!(
            "test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // A reused process id must not inherit an older run's files, such as a stale store lock.
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(directory.join("CharacterCreate")).unwrap();
        let mut model = vec!["0"; 17];
        model[0] = "1";
        model[5] = "1";
        model[13] = "1";
        fs::write(directory.join("Models.txt"), model.join("^")).unwrap();
        for file in [
            "HeadMappings.txt",
            "HairMappings.txt",
            "ModelCustomizationMappings.txt",
            "FacePaintMappings.txt",
            "SkinToneMappings.txt",
            "ItemDefinitions.txt",
        ] {
            let content = if file == "ItemDefinitions.txt" {
                let mut row = vec!["0"; 51];
                row[0] = "1";
                row.join("^")
            } else {
                "1^synthetic.adr^".to_owned()
            };
            fs::write(directory.join("CharacterCreate").join(file), content).unwrap();
        }
        fs::write(directory.join("key"), [9; 32]).unwrap();
        fs::write(directory.join("server-id"), SERVER).unwrap();
        let mut store = AccountStore::new();
        for (handle, seed, max_characters) in [(HANDLE, 7, 2), ("acct_002", 8, 3)] {
            let id = store
                .create_account(
                    login_handle_hash(handle).unwrap(),
                    AccountFlags::default(),
                    SlotPolicy { max_characters },
                )
                .unwrap();
            store
                .add_public_key(
                    id,
                    &SigningKey::from_bytes(&[seed; 32])
                        .verifying_key()
                        .to_bytes(),
                )
                .unwrap();
        }
        // Enrolled account without keys is disabled, never passwordless.
        store
            .create_account(
                login_handle_hash("acct_003").unwrap(),
                AccountFlags::default(),
                SlotPolicy { max_characters: 2 },
            )
            .unwrap();
        store.save(&directory.join("accounts.json")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_osfr-login"));
        command
            .args([
                "--bind",
                "127.0.0.1:0",
                "--gateway",
                "127.0.0.1:20260",
                "--seconds",
                "300",
            ])
            .arg("--resources")
            .arg(&directory)
            .arg("--identity")
            .arg(directory.join("identity.json"))
            .arg("--trace")
            .arg(directory.join("trace.jsonl"))
            .arg("--key-file")
            .arg(directory.join("key"))
            .arg("--handoff-key-file")
            .arg(directory.join("key"));
        if secure {
            command
                .arg("--account-store")
                .arg(directory.join("accounts.json"))
                .arg("--auth-bind")
                .arg(auth_bind.to_string())
                .arg("--server-id-file")
                .arg(directory.join("server-id"));
        }
        if allow_lan {
            command.arg("--allow-lan");
        }
        command.args(flags);
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut udp = None;
        let mut auth = None;
        while udp.is_none() || (secure && auth.is_none()) {
            let mut line = String::new();
            if output.read_line(&mut line).unwrap() == 0 {
                let result = child.wait_with_output().unwrap();
                panic!(
                    "login server did not listen: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
            let event: serde_json::Value = serde_json::from_str(&line).unwrap();
            match event["event"].as_str() {
                Some("listening") => udp = event["address"].as_str().map(|s| s.parse().unwrap()),
                Some("auth_listening") => {
                    auth = event["address"].as_str().map(|s| s.parse().unwrap())
                }
                _ => {}
            }
        }
        Self {
            child,
            directory,
            auth: auth.unwrap_or("127.0.0.1:1".parse().unwrap()),
            udp: udp.unwrap(),
            _output: output,
        }
    }
}

/// L053: login sends every client the gateway address, so it takes loopback, or a private/VPN
/// address only with --allow-lan, and never a public one (the LAN/VPN preflight found login refusing
/// every non-loopback gateway, which blocked the runbook's VPN host setup).
#[test]
fn login_gateway_address_follows_the_lan_rule() {
    for (gateway, allow_lan, refused) in [
        ("8.8.8.8:20041", true, true),
        ("100.64.0.1:20041", false, true),
        ("192.168.1.10:20041", false, true),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_osfr-login"));
        command.args(["--bind", "127.0.0.1:0", "--gateway", gateway]);
        if allow_lan {
            command.arg("--allow-lan");
        }
        let result = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert_eq!(
            stderr.contains("loopback gateway, or a private-network one"),
            refused,
            "{gateway}: {stderr}"
        );
    }
    // With --allow-lan a private gateway passes this gate (the run then stops on missing resources).
    let result = Command::new(env!("CARGO_BIN_EXE_osfr-login"))
        .args([
            "--bind",
            "127.0.0.1:0",
            "--gateway",
            "100.64.0.1:20041",
            "--allow-lan",
        ])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&result.stderr).contains("loopback gateway"));
}

#[test]
fn broker_refuses_public_wildcard_and_private_without_allow_lan() {
    for (address, allow_lan) in [
        ("8.8.8.8:20043", true),
        ("0.0.0.0:20043", true),
        ("[2001:4860::1]:20043", true),
        ("[::]:20043", true),
        ("10.0.0.1:20043", false),
        ("100.64.0.1:20043", false),
        ("[fd12::1]:20043", false),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_osfr-login"));
        command.args(["--auth-bind", address]);
        if allow_lan {
            command.arg("--allow-lan");
        }
        let result = command.output().unwrap();
        assert!(!result.status.success(), "{address}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("credential broker binds loopback"),
            "{address}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

/// Listening on this PC's LAN address makes Windows Firewall prompt once per build folder, so
/// builder and integrator suites skip it. Login, login_auth, net_policy and osfr-login are
/// lead-only files, and every lead security review runs it:
/// `cargo test --test login_broker -- --ignored`.
#[test]
#[ignore = "binds the LAN address; lead security reviews run it with --ignored"]
fn private_broker_bind_admits_private_peers_and_keeps_failure_limits() {
    // UDP connect selects a local route without sending a packet. Override for
    // hosts whose default route is not a private interface.
    let ip = std::env::var("OSFR_TEST_PRIVATE_IP")
        .map(|ip| ip.parse().unwrap())
        .unwrap_or_else(|_| {
            let route = UdpSocket::bind("0.0.0.0:0").unwrap();
            route.connect("192.0.2.1:9").unwrap();
            route.local_addr().unwrap().ip()
        });
    assert!(osfr_tools::net_policy::is_private_network(ip));
    assert!(!ip.is_loopback());
    let server = Server::start_at(true, SocketAddr::new(ip, 0), true);
    assert_eq!(server.auth.ip(), ip);
    let c = challenge(server.auth, HANDLE);
    assert_eq!(c[0], 1);
    assert_eq!(
        proof(
            server.auth,
            HANDLE,
            &c,
            &SigningKey::from_bytes(&[7; 32]),
            &SERVER
        )[0],
        1
    );
    for _ in 0..5 {
        let c = challenge(server.auth, HANDLE);
        assert_eq!(c[0], 1);
        assert_eq!(
            proof(
                server.auth,
                HANDLE,
                &c,
                &SigningKey::from_bytes(&[10; 32]),
                &SERVER
            ),
            [0; 69]
        );
    }
    assert_eq!(challenge(server.auth, HANDLE), [0; 69]);
    // Thirteen connections spent; seven malformed attempts exhaust the IP burst.
    for _ in 0..7 {
        assert_eq!(exchange(server.auth, b"AUTH2\x03xxxx"), [0; 69]);
    }
    // Independent account is refused by source-IP admission, not its own lock.
    assert_eq!(challenge(server.auth, "acct_002"), [0; 69]);
    std::thread::sleep(Duration::from_millis(3100));
    assert_eq!(challenge(server.auth, "acct_002")[0], 1);
}
impl Drop for Server {
    fn drop(&mut self) {
        // Whether login had already exited (for example its `--seconds` limit) when a test failed.
        let exited = self.child.try_wait();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            eprintln!("test server exit before kill: {exited:?}");
            let mut errors = String::new();
            self.child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut errors)
                .unwrap();
            eprintln!("test server stderr: {errors}");
            let trace = fs::read_to_string(self.directory.join("trace.jsonl")).unwrap_or_default();
            eprintln!("test server trace: {trace}");
            eprintln!("retained diagnostics: {}", self.directory.display());
        } else {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }
}

/// One bounded AUTH2 exchange per connection; no private key crosses the socket.
fn exchange(address: SocketAddr, body: &[u8]) -> [u8; 69] {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
        .write_all(&(body.len() as u32).to_le_bytes())
        .unwrap();
    stream.write_all(body).unwrap();
    let mut reply = [0; 69];
    stream.read_exact(&mut reply).unwrap();
    reply
}

fn challenge(address: SocketAddr, handle: &str) -> [u8; 69] {
    let mut body = b"AUTH2\x01".to_vec();
    body.extend((handle.len() as u32).to_le_bytes());
    body.extend(handle.as_bytes());
    exchange(address, &body)
}

fn proof(
    address: SocketAddr,
    handle: &str,
    challenge: &[u8; 69],
    key: &SigningKey,
    server: &[u8; 32],
) -> [u8; 69] {
    let nonce: [u8; 32] = challenge[33..65].try_into().unwrap();
    let mut body = b"AUTH2\x02".to_vec();
    body.extend(nonce);
    body.extend(key.verifying_key().to_bytes());
    body.extend(
        key.sign(&signing_message(server, &nonce, handle).unwrap())
            .to_bytes(),
    );
    exchange(address, &body)
}

#[test]
fn broker_good_signature_wrong_key_wrong_server_and_no_enumeration() {
    let server = Server::start(true);
    let good = SigningKey::from_bytes(&[7; 32]);
    let c = challenge(server.auth, HANDLE);
    assert_eq!(c[0], 1);
    assert_eq!(&c[1..33], &SERVER);
    assert_eq!(u32::from_le_bytes(c[65..69].try_into().unwrap()), 60);
    let token = proof(server.auth, HANDLE, &c, &good, &SERVER);
    assert_eq!(token[0], 1);
    assert!(token[1..33].iter().all(u8::is_ascii_hexdigit));
    assert_eq!(&token[33..], &[0; 36]);
    assert_eq!(proof(server.auth, HANDLE, &c, &good, &SERVER), [0; 69]);
    for handle in [HANDLE, "acct_999", "acct_003"] {
        let c = challenge(server.auth, handle);
        assert_eq!(c[0], 1);
        assert_eq!(
            proof(
                server.auth,
                handle,
                &c,
                &SigningKey::from_bytes(&[10; 32]),
                &SERVER
            ),
            [0; 69]
        );
    }
    let c = challenge(server.auth, HANDLE);
    assert_eq!(proof(server.auth, HANDLE, &c, &good, &[43; 32]), [0; 69]);
}

/// Native headless client: the broker token becomes Session; Fingerprint has no authority.
struct NativeClient {
    socket: UdpSocket,
    codec: Codec,
    sender: ReliableSender,
    receiver: ReliableReceiver,
    rx: Rc4,
    tx: Rc4,
    start: Instant,
    drop_next_datagram: bool,
}
impl NativeClient {
    fn connect(address: SocketAddr) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(address).unwrap();
        socket.set_read_timeout(Some(PATIENCE)).unwrap();
        let mut request = vec![0, 1];
        request.extend(2u32.to_be_bytes());
        request.extend(71u32.to_be_bytes());
        request.extend(512u32.to_be_bytes());
        request.extend(b"LoginUdp_6\0");
        // Resend the exact request each second until answered, as the client does: one lost
        // datagram under machine load must not cost the whole 30 s wait (L042 review).
        socket
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let deadline = Instant::now() + PATIENCE;
        let mut bytes = [0; 512];
        let n = loop {
            socket.send(&request).unwrap();
            match socket.recv(&mut bytes) {
                Ok(n) => break n,
                Err(error) if Instant::now() < deadline => {
                    assert!(matches!(
                        error.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ));
                }
                Err(error) => panic!("no SessionResponse within {PATIENCE:?}: {error}"),
            }
        };
        assert_eq!(n, 21);
        let response = bytes[..n].to_vec();
        socket.send(&request).unwrap();
        let n = socket.recv(&mut bytes).unwrap();
        assert_eq!(&bytes[..n], response);
        // A different request from the occupied peer must not reset RC4/state: nothing but
        // late copies of the first response arrives.
        request[6..10].copy_from_slice(&72u32.to_be_bytes());
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        socket.send(&request).unwrap();
        loop {
            match socket.recv(&mut bytes) {
                Ok(n) => assert_eq!(&bytes[..n], response),
                Err(error) => {
                    assert!(matches!(
                        error.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ));
                    break;
                }
            }
        }
        socket.set_read_timeout(Some(PATIENCE)).unwrap();
        let seed = u32::from_be_bytes(bytes[6..10].try_into().unwrap());
        let codec = Codec::new(seed, bytes[10], false, login::MAX_LOGIN_MESSAGE + 1).unwrap();
        let sender = ReliableSender::new(
            codec.clone(),
            SenderConfig {
                datagram_limit: 512,
                window: 32,
                max_message: login::MAX_LOGIN_MESSAGE + 1,
                max_queued_bytes: 256 * 1024,
                retry_ms: 250,
                max_retries: 20,
            },
        )
        .unwrap();
        Self {
            socket,
            codec,
            sender,
            receiver: ReliableReceiver::new(0, 128, login::MAX_LOGIN_MESSAGE + 1, 128 * 1024)
                .unwrap(),
            rx: Rc4::new(&[9; 32]).unwrap(),
            tx: Rc4::new(&[9; 32]).unwrap(),
            start: Instant::now(),
            drop_next_datagram: false,
        }
    }

    fn request(&mut self, body: &[u8]) -> Vec<u8> {
        let mut ciphertext = body.to_vec();
        self.tx.apply(&mut ciphertext);
        self.sender
            .queue_message(&login::frame_ciphertext(&ciphertext).unwrap())
            .unwrap();
        self.socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let waiting = Instant::now();
        let mut buffer = [0; 2048];
        for _ in 0..1024 {
            if waiting.elapsed() >= PATIENCE {
                break;
            }
            for wire in self
                .sender
                .poll(self.start.elapsed().as_millis() as u64)
                .unwrap()
            {
                if self.drop_next_datagram {
                    self.drop_next_datagram = false;
                    continue;
                }
                self.socket.send(&wire).unwrap();
            }
            let n = match self.socket.recv(&mut buffer) {
                Ok(n) => n,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue;
                }
                Err(error) => panic!("native opcode {} receive error: {error}", body[0]),
            };
            for packet in decode_controls(&self.codec, &buffer[..n]).unwrap() {
                match packet.opcode {
                    CUMULATIVE_ACK | SELECTIVE_ACK => self.sender.acknowledge(&packet).unwrap(),
                    RELIABLE_DATA | RELIABLE_FRAGMENT => {
                        let outcome = self.receiver.receive(&packet).unwrap();
                        if let Some(ack) = outcome.acknowledgement {
                            let packet = ack.packet();
                            self.socket
                                .send(&self.codec.encode(packet.opcode, &packet.payload).unwrap())
                                .unwrap();
                        }
                        for message in outcome.messages {
                            let chunks = login::ciphertext_messages(&message).unwrap();
                            assert_eq!(chunks.len(), 1);
                            let mut reply = chunks[0].to_vec();
                            self.rx.apply(&mut reply);
                            return reply;
                        }
                    }
                    _ => {}
                }
            }
        }
        panic!(
            "native opcode {} had no reply within deadline/packet budget",
            body[0]
        );
    }

    fn login(&mut self, session: &[u8]) -> Vec<u8> {
        let mut body = vec![1];
        body.extend((session.len() as u32).to_le_bytes());
        body.extend(session);
        body.extend(0u32.to_le_bytes());
        self.request(&body)
    }
}

fn token(server: &Server, handle: &str, seed: u8) -> Vec<u8> {
    let c = challenge(server.auth, handle);
    assert_eq!(c[0], 1);
    let reply = proof(
        server.auth,
        handle,
        &c,
        &SigningKey::from_bytes(&[seed; 32]),
        &SERVER,
    );
    assert_eq!(reply[0], 1);
    reply[1..33].to_vec()
}

#[test]
fn tokens_route_to_distinct_native_accounts_replay_fails_and_peers_stay_live() {
    let server = Server::start(true);
    let original = fs::read(server.directory.join("accounts.json")).unwrap();
    let a_token = token(&server, HANDLE, 7);
    let b_token = token(&server, "acct_002", 8);
    let mut a = NativeClient::connect(server.udp);
    a.drop_next_datagram = true; // prove headless client's reliable retransmission
    assert_eq!(a.login(&a_token), accepted(2));
    let mut b = NativeClient::connect(server.udp);
    assert_eq!(b.login(&b_token), accepted(3));
    let mut replay = NativeClient::connect(server.udp);
    assert_eq!(replay.login(&a_token), login::login_reply(false));
    assert_eq!(replay.login(b"local-session"), login::login_reply(false));
    assert_eq!(replay.login(b"acct_001"), login::login_reply(false));
    // All peers chose the same request ID; source socket remains the identity.
    for client in [&mut a, &mut b] {
        let reply = client.request(&[11]);
        assert_eq!(reply[0], 12);
        assert_eq!(u32::from_le_bytes(reply[6..10].try_into().unwrap()), 0);
    }
    assert_eq!(
        fs::read(server.directory.join("accounts.json")).unwrap(),
        original
    );
    // L042: login locks the store per request only, so between requests other writers may.
    assert!(!server.directory.join("accounts.json.lock").exists());
    drop(
        osfr_tools::account_store::AccountStoreLock::acquire(
            &server.directory.join("accounts.json"),
        )
        .unwrap(),
    );
}

/// L042 blocker: in the runbook topology login runs on the gateway's store. A moderation write
/// (`moderation::run`, which the gateway's `realm ban` calls) lands while login runs, the
/// banned account then gets the ordinary failed login, and an unban lets it log in again.
#[test]
fn ban_and_unban_apply_while_login_runs() {
    use osfr_tools::{
        account_store::AccountStoreLock,
        moderation::{self, Command},
    };
    let server = Server::start(true);
    let path = server.directory.join("accounts.json");
    let mut before = NativeClient::connect(server.udp);
    assert_eq!(before.login(&token(&server, HANDLE, 7)), accepted(2));
    {
        // An offline writer (osfr-account's lock) names acct_001's character and makes the
        // keyless acct_003 a moderator while login keeps running.
        let _lock = AccountStoreLock::acquire(&path).unwrap();
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut fixture: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/account/legacy-identity-v1.json")).unwrap();
        fixture["character"]["first_name"] = "Banna".into();
        fixture["character"]["last_name"] = "Target".into();
        document["store"]["characters"]["1"] = serde_json::json!({"guid": 1,
            "owner_account_id": 1, "identity": fixture["character"], "world_state": null});
        document["store"]["accounts"]["1"]["character_guids"] = serde_json::json!([1]);
        document["store"]["next_character_guid"] = 2.into();
        document["store"]["roles"]["3"] = "moderator".into();
        let staged = server.directory.join("staged.json");
        fs::write(&staged, serde_json::to_vec(&document).unwrap()).unwrap();
        AccountStore::load(&staged).unwrap().save(&path).unwrap();
    }
    let run = |text: &str| {
        moderation::run(
            &path,
            3,
            &Command::parse(text).unwrap(),
            moderation::unix_now(),
        )
    };
    assert_eq!(run("ban banna target").unwrap().target_account_id, 1);
    let mut banned = NativeClient::connect(server.udp);
    let grant = token(&server, HANDLE, 7);
    // The launcher hears why before the game opens, without spending the token.
    let told = exchange(server.auth, &[b"AUTH2\x0b", &grant[..]].concat());
    assert_eq!(told[..2], [1, 1]);
    let until = u64::from_le_bytes(told[2..10].try_into().unwrap());
    assert!(until > moderation::unix_now());
    assert_eq!(exchange(server.auth, &[&b"AUTH2\x0b"[..], &[0; 32]].concat())[..2], [1, 0]);
    assert_eq!(banned.login(&grant), login::login_reply(false));
    assert_eq!(run("unban banna target").unwrap().target_account_id, 1);
    let mut lifted = NativeClient::connect(server.udp);
    assert_eq!(lifted.login(&token(&server, HANDLE, 7)), accepted(2));
    assert_eq!(lifted.request(&[11])[0], 12);
    let store = AccountStore::load(&path).unwrap();
    assert_eq!(store.sanctions(1), Default::default());
    assert!(!server.directory.join("accounts.json.lock").exists());
}

/// Nothing can be written: a new player hears that this is the server's fault, and one with an account gets in as far as
/// the login server is concerned, also with packs to note.
#[test]
#[cfg(unix)]
fn a_server_that_cannot_save_says_so_and_a_failed_note_ends_no_login() {
    use std::os::unix::fs::PermissionsExt;
    let server = Server::open(&["--open-enrollment", "--mod", concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/mods/story-hat")]);
    let why = |token: &[u8]| exchange(server.auth, &[b"AUTH2\x0b", token].concat())[..2].to_vec();
    let allow = |mode| fs::set_permissions(&server.directory, fs::Permissions::from_mode(mode)).unwrap();
    let grant = token(&server, HANDLE, 7);
    assert_eq!(why(&grant), [1, 0]);
    // The note from before names a pack that this launcher does not: it must be written anew, and cannot.
    fs::write(server.directory.join("accounts.packs.json"), r#"{"1":["gone"]}"#).unwrap();
    allow(0o500);
    if fs::write(server.directory.join("root"), "").is_err() {
        assert_eq!(why(&grant), [1, 2]);
        let asked = challenge(server.auth, "newcomer");
        assert_eq!(proof(server.auth, "newcomer", &asked, &SigningKey::from_bytes(&[9; 32]), &SERVER), [0; 69]);
        assert_eq!(why(&[0; 32]), [1, 2]);
    }
    let mut client = NativeClient::connect(server.udp);
    let login = client.login(&grant);
    allow(0o700);
    assert_eq!(login, accepted(2));
    assert_eq!(why(&[0; 32]), [1, 0], "there is room again");
}

/// L042 (third review): osfr-login holds the store writer lock for no request of its own; only
/// a save takes it (`login.rs`). With the lock held (a staff write, or a stale lock), the
/// key-pair login and the character list still answer, so a client spamming reads cannot make a
/// staff write answer busy.
#[test]
fn a_held_store_lock_does_not_stop_login_or_the_character_list() {
    let server = Server::start(true);
    let path = server.directory.join("accounts.json");
    let held = osfr_tools::account_store::AccountStoreLock::acquire(&path).unwrap();
    let before = fs::read(&path).unwrap();
    let mut client = NativeClient::connect(server.udp);
    assert_eq!(client.login(&token(&server, HANDLE, 7)), accepted(2));
    for _ in 0..3 {
        assert_eq!(client.request(&[11])[0], 12);
    }
    assert_eq!(fs::read(&path).unwrap(), before);
    drop(held);
}

#[test]
fn loopback_dev_login_without_account_store_still_works() {
    let server = Server::start(false);
    let mut client = NativeClient::connect(server.udp);
    // L057: the account this login creates is a member (IsMember byte 6, payload member byte 11).
    let mut member = accepted(6);
    member[6] = 1;
    member[11] = 1;
    assert_eq!(client.login(b"local-session"), member);
    assert_eq!(client.request(&[11])[0], 12);
}

#[test]
fn account_lockout_unknown_lockout_ip_budget_and_malformed_replies_are_generic() {
    for handle in [HANDLE, "acct_999"] {
        let server = Server::start(true);
        for _ in 0..5 {
            let c = challenge(server.auth, handle);
            assert_eq!(c[0], 1);
            assert_eq!(
                proof(
                    server.auth,
                    handle,
                    &c,
                    &SigningKey::from_bytes(&[10; 32]),
                    &SERVER
                ),
                [0; 69]
            );
        }
        assert_eq!(challenge(server.auth, handle), [0; 69]);
        // Exhaust the shared IP's budget using malformed requests; none reveal state.
        for _ in 0..10 {
            assert_eq!(exchange(server.auth, b"AUTH2\x03xxxx"), [0; 69]);
        }
        assert_eq!(challenge(server.auth, "acct_002"), [0; 69]);
        assert_eq!(challenge(server.auth, "acct_999"), [0; 69]);
        std::thread::sleep(Duration::from_millis(3100));
        assert_eq!(challenge(server.auth, "acct_002")[0], 1); // IP budget refills
    }
}

/// A launcher with packs asks about them at every start, which took from the player's logins.
#[test]
fn questions_about_mods_have_a_limit_of_their_own() {
    let server = Server::open(&["--mod", concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/mods/story-hat")]);
    let things = || exchange(server.auth, b"AUTH2\x09\0\0\0\0")[0];
    let first: Vec<u8> = (0..20).map(|_| things()).collect();
    assert_eq!(first, [1; 20]);
    assert_eq!(challenge(server.auth, HANDLE)[0], 1, "the logins are untouched");
    // More of them are refused, and do count: a flood ends as any other.
    let more = (0..60).filter(|_| things() == 1).count();
    assert!(more < 10, "{more} more were answered");
    assert_eq!(challenge(server.auth, HANDLE), [0; 69]);
}

/// Forged or abandoned handshakes take every slot; a real player still gets in seconds later.
#[test]
fn silent_connections_cannot_hold_every_login_slot() {
    let server = Server::start(true);
    let idle: Vec<_> = (0..32u32)
        .map(|id| {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut hello = vec![0, 1];
            for value in [2, id, 512] {
                hello.extend(value.to_be_bytes());
            }
            hello.extend(b"LoginUdp_6\0");
            socket.send_to(&hello, server.udp).unwrap();
            socket.set_read_timeout(Some(PATIENCE)).unwrap();
            assert_eq!(socket.recv(&mut [0; 64]).unwrap(), 21);
            socket
        })
        .collect();
    let started = Instant::now();
    let token = token(&server, HANDLE, 7);
    let mut player = NativeClient::connect(server.udp);
    assert_eq!(player.login(&token), accepted(2));
    assert!(started.elapsed() < Duration::from_secs(20), "before the 30 s deadline frees one");
    drop(idle);
}

/// Every request reads the account store and writes a log line, so one player's flood is cut off.
#[test]
fn a_flood_of_login_requests_ends_only_that_session() {
    let server = Server::start(true);
    let (first, second) = (token(&server, HANDLE, 7), token(&server, "acct_002", 8));
    let mut flooder = NativeClient::connect(server.udp);
    assert_eq!(flooder.login(&first), accepted(2));
    let mut player = NativeClient::connect(server.udp);
    assert_eq!(player.login(&second), accepted(3));
    // No clock decides this, since a busy PC stalls the server for longer than any short wait. The server takes
    // datagrams in the order they arrive: the player's first answer means the flood before the ping is behind it, the
    // second that the ping was handled, so its reply is here already or never comes.
    let alive = |client: &NativeClient, player: &mut NativeClient| {
        assert_eq!(player.request(&[11])[0], 12);
        let mut buffer = [0; 2048];
        client.socket.set_nonblocking(true).unwrap();
        while client.socket.recv(&mut buffer).is_ok() {}
        client.socket.set_nonblocking(false).unwrap();
        client.socket.send(&[0, 6]).unwrap();
        assert_eq!(player.request(&[11])[0], 12);
        client.socket.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut answers = std::iter::from_fn(|| client.socket.recv(&mut buffer).ok());
        answers.any(|n| n == 2) // the only two-byte datagram; resends may come first
    };
    assert!(alive(&flooder, &mut player));
    for _ in 0..200 {
        let mut body = vec![11];
        flooder.tx.apply(&mut body);
        let framed = login::frame_ciphertext(&body).unwrap();
        flooder.sender.queue_message(&framed).unwrap();
    }
    let flooding = Instant::now();
    while alive(&flooder, &mut player) {
        assert!(flooding.elapsed() < PATIENCE, "the flooding session is still there");
        // At least 400 ms, so the player's own two requests a round stay within the limit.
        for _ in 0..20 {
            // Acknowledgements are left unread: the window's resends are part of the flood.
            let now = flooder.start.elapsed().as_millis() as u64;
            for wire in flooder.sender.poll(now).unwrap_or_default() {
                flooder.socket.send(&wire).unwrap();
            }
            let mut buffer = [0; 2048];
            flooder.socket.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            while let Ok(n) = flooder.socket.recv(&mut buffer) {
                for packet in decode_controls(&flooder.codec, &buffer[..n]).unwrap_or_default() {
                    if matches!(packet.opcode, CUMULATIVE_ACK | SELECTIVE_ACK) {
                        let _ = flooder.sender.acknowledge(&packet);
                    }
                }
            }
        }
    }
    assert_eq!(player.request(&[11])[0], 12);
}

fn accepted(slots: u32) -> Vec<u8> {
    let mut reply = login::login_reply(true);
    reply[12..16].copy_from_slice(&slots.to_le_bytes());
    reply
}

#[test]
fn slow_broker_peer_cannot_block_native_login_and_expires() {
    let server = Server::start(true);
    let mut slow = TcpStream::connect_timeout(&server.auth, Duration::from_secs(2)).unwrap();
    slow.set_read_timeout(Some(PATIENCE)).unwrap();
    slow.write_all(&[134, 0, 0]).unwrap(); // incomplete frame length
    let token = token(&server, HANDLE, 7);
    let mut native = NativeClient::connect(server.udp);
    assert_eq!(native.login(&token), accepted(2));
    assert_eq!(slow.read(&mut [0; 1]).unwrap(), 0);
}

/// L070: an open realm lets a friend's launcher join with no offline step. The first valid proof
/// for an unclaimed handle claims a player account with that key; a racing second claimant loses,
/// the handle then answers only to the claiming key, and held or keyless accounts are never taken.
#[test]
fn open_enrollment_claims_an_unknown_handle_once_and_keeps_it() {
    let server = Server::open(&["--open-enrollment"]);
    let friend = SigningKey::from_bytes(&[20; 32]);
    let (first, second) = (
        challenge(server.auth, "new_friend"),
        challenge(server.auth, "new_friend"),
    );
    let reply = proof(server.auth, "new_friend", &first, &friend, &SERVER);
    assert_eq!(reply[0], 1);
    let rival = SigningKey::from_bytes(&[21; 32]);
    assert_eq!(
        proof(server.auth, "new_friend", &second, &rival, &SERVER),
        [0; 69]
    );
    let store = AccountStore::load(&server.directory.join("accounts.json")).unwrap();
    let id = store
        .account_id_by_login_hash(&login_handle_hash("new_friend").unwrap())
        .unwrap();
    assert_eq!(
        store.public_keys(id).unwrap(),
        [friend.verifying_key().to_bytes()]
    );
    assert_eq!(store.account_role(id), Some(AccountRole::Player));
    assert!(!server.directory.join("accounts.json.lock").exists());
    // The token logs in natively and lists characters, like any enrolled account's.
    let mut client = NativeClient::connect(server.udp);
    assert_ne!(client.login(&reply[1..33]), login::login_reply(false));
    assert_eq!(client.request(&[11])[0], 12);
    assert_eq!(token(&server, "new_friend", 20).len(), 32);
    for handle in ["new_friend", HANDLE, "acct_003"] {
        let c = challenge(server.auth, handle);
        assert_eq!(
            proof(server.auth, handle, &c, &rival, &SERVER),
            [0; 69],
            "{handle}"
        );
    }
    let store = AccountStore::load(&server.directory.join("accounts.json")).unwrap();
    assert_eq!(store.account_ids().count(), 4, "one claim, no takeover");
}

/// L070: `--enroll-handles` limits claims to the listed handles, `--max-accounts` caps the store
/// (accounts already in it count), one address claims at most three accounts an hour, and a
/// realm without either flag claims nothing (`broker_good_signature_..._no_enumeration`).
#[test]
fn enrollment_keeps_to_the_handle_list_the_account_cap_and_the_claim_budget() {
    let claim = |server: &Server, handle: &str, seed: u8| {
        let c = challenge(server.auth, handle);
        proof(
            server.auth,
            handle,
            &c,
            &SigningKey::from_bytes(&[seed; 32]),
            &SERVER,
        )[0]
    };
    let list = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "handles-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&list, "# friends\nfriend_a\n\n  friend_b\n").unwrap();
    let listed = Server::open(&[
        "--enroll-handles",
        list.to_str().unwrap(),
        "--max-accounts",
        "4",
    ]);
    assert_eq!(claim(&listed, "stranger", 30), 0, "not listed");
    assert_eq!(claim(&listed, "friend_a", 31), 1);
    assert_eq!(
        claim(&listed, "friend_b", 32),
        0,
        "listed, but the store is at its cap"
    );
    let open = Server::open(&["--open-enrollment"]);
    for (n, handle) in ["claim_1", "claim_2", "claim_3", "claim_4"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            claim(&open, handle, 40 + n as u8),
            u8::from(n < 3),
            "{handle}"
        );
    }
    // Bad settings stop the start instead of opening the realm differently than asked.
    fs::write(&list, "friend_a\nnot a handle\n").unwrap();
    for args in [
        vec!["--enroll-handles", list.to_str().unwrap()],
        vec!["--open-enrollment"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_osfr-login"))
            .args(&args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{args:?}");
        assert!(
            stderr.contains("invalid handle")
                || stderr.contains("enrollment needs --account-store"),
            "{args:?}: {stderr}"
        );
    }
    let _ = fs::remove_file(&list);
}

/// The issuer's statement (`identity/assertion.js`) for one login, by a key made for this test.
fn shared_id(player: u8, server: &[u8; 32], key: &SigningKey, nonce: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let issuer = SigningKey::from_bytes(&[77; 32]);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let mut out = vec![1];
    out.extend(&Sha256::digest(issuer.verifying_key().as_bytes())[..8]);
    out.extend([player; 16]);
    out.extend(now.to_le_bytes());
    out.extend((now + 120).to_le_bytes());
    let message = [b"osfr-linked-id-v1", &out[..], server, key.verifying_key().as_bytes(), nonce].concat();
    out.extend(issuer.sign(&message).to_bytes());
    out
}

fn issuer_key_file(name: &str) -> PathBuf {
    let key = SigningKey::from_bytes(&[77; 32]).verifying_key();
    let hex: String = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("issuer-{}-{name}.txt", std::process::id()));
    fs::write(&path, hex).unwrap();
    path
}

/// A login of type 5: the ordinary proof with a statement behind it. `made_for` is the server the statement names.
fn proof_with_id(address: SocketAddr, handle: &str, seed: u8, player: u8, made_for: &[u8; 32]) -> [u8; 69] {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let c = challenge(address, handle);
    assert_eq!(c[0], 1);
    let nonce: [u8; 32] = c[33..65].try_into().unwrap();
    let mut body = b"AUTH2\x05".to_vec();
    body.extend(nonce);
    body.extend(key.verifying_key().to_bytes());
    body.extend(key.sign(&signing_message(&SERVER, &nonce, handle).unwrap()).to_bytes());
    body.extend(shared_id(player, made_for, &key, &nonce));
    exchange(address, &body)
}

fn proof_without_id(address: SocketAddr, handle: &str, seed: u8) -> [u8; 69] {
    let c = challenge(address, handle);
    proof(address, handle, &c, &SigningKey::from_bytes(&[seed; 32]), &SERVER)
}

const ASKS: &[u8] = b"AUTH2\x06\0\0\0\0";

#[test]
fn a_realm_that_requires_a_shared_id_takes_one_account_for_each_player() {
    let keys = issuer_key_file("require");
    let server = Server::open(&["--open-enrollment", "--shared-id", "require", "--shared-id-keys", keys.to_str().unwrap()]);
    let at = server.auth;
    assert_eq!(exchange(at, ASKS)[..2], [1, 2]);
    assert_eq!(proof_without_id(at, "new_one", 20), [0; 69]);
    assert_eq!(proof_with_id(at, "new_one", 20, 1, &[43; 32]), [0; 69], "made for another server");
    let store = || AccountStore::load(&server.directory.join("accounts.json")).unwrap().account_ids().count();
    assert_eq!(store(), 3, "a refused player leaves no account behind");
    assert_eq!(proof_with_id(at, "new_one", 20, 1, &SERVER)[0], 1);
    assert_eq!(store(), 4);
    assert_eq!(proof_with_id(at, "second", 21, 1, &SERVER), [0; 69], "the same player again");
    assert_eq!(store(), 4);
    assert_eq!(proof_without_id(at, "new_one", 20)[0], 1, "known, while the issuer may be down");
    let links = fs::read_to_string(server.directory.join("accounts.shared-ids.json")).unwrap();
    assert!(links.contains(&"01".repeat(16)));
    fs::remove_file(keys).unwrap();
}

#[test]
fn a_shared_id_is_never_needed_unless_the_host_says_so() {
    let server = Server::start(true);
    assert_eq!(exchange(server.auth, ASKS), [0; 69], "off by default");
    assert_eq!(proof_without_id(server.auth, HANDLE, 7)[0], 1);
    assert_eq!(proof_with_id(server.auth, HANDLE, 7, 1, &SERVER)[0], 1, "and not looked at");
    assert!(!server.directory.join("accounts.shared-ids.json").exists());

    let keys = issuer_key_file("accept");
    let server = Server::open(&["--shared-id", "accept", "--shared-id-keys", keys.to_str().unwrap()]);
    assert_eq!(exchange(server.auth, ASKS)[..2], [1, 1]);
    assert_eq!(proof_without_id(server.auth, HANDLE, 7)[0], 1);
    assert_eq!(proof_with_id(server.auth, HANDLE, 7, 1, &[43; 32])[0], 1, "a bad statement is only no shared ID");
    assert_eq!(proof_with_id(server.auth, HANDLE, 10, 1, &SERVER), [0; 69], "a shared ID is no key");
    assert!(!server.directory.join("accounts.shared-ids.json").exists());
    assert_eq!(proof_with_id(server.auth, HANDLE, 7, 1, &SERVER)[0], 1);
    assert!(server.directory.join("accounts.shared-ids.json").exists());
    fs::remove_file(keys).unwrap();
}
