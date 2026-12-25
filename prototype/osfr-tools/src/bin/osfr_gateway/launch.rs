use super::*;

/// Process-only policy. Embedded servers retain the conservative defaults.
pub(super) struct Launch {
    pub options: Options,
    pub max_sessions: usize,
    pub portrait_uploads: bool,
    /// Save and stop when standard input ends (`osfr_tools::supervised`).
    pub stop_with_stdin: bool,
    /// `--mod`, once per world mod folder, in order (`osfr_tools::mods`).
    pub mods: Vec<PathBuf>,
    /// The host's file of player reports; without it this server takes none.
    pub player_reports: Option<PathBuf>,
}

impl Launch {
    pub(super) fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, Box<dyn std::error::Error>> {
        let mut max_sessions = MAX_SESSIONS;
        let mut portrait_uploads = false;
        let mut stop_with_stdin = false;
        let mut mods = Vec::new();
        let mut player_reports = None;
        let bind: SocketAddr = args
            .next()
            .ok_or("usage: osfr-gateway 127.0.0.1:PORT --state FILE [--reference DIR] [--content DIR] [--identity FILE] [--account-store FILE] [--seconds N] [--max-sessions 1..1024] [--portrait-uploads] [--trace FILE] [--tick-stats-seconds N] [--terrain DIR [--paged-terrain]] [--security-log FILE] [--player-reports FILE] [--group-invite-ttl-ms N] [--guild-invite-ttl-ms N] [--cheats on|off] [--starting-coins N] [--starting-station-cash N] [--coin-rate 100..1000] [--xp-rate 100..1000] [--stop-with-stdin] [--dev-tools] [--admin-port N | --admin-bind IP:PORT] [--admin-web DIR] [--admin-client DIR]")?
            .parse()?;
        let (mut reference, mut state, mut seconds, mut content, mut identity, mut account_store) =
            (None, None, 0, None, None, None);
        let (mut gateway_ticket, mut handoff_key_file) =
            (login::DEFAULT_GATEWAY_TICKET.to_owned(), None);
        let mut dev_tools = false;
        let (mut allow_lan, mut allow_public) = (false, false);
        let mut studio_port = 47_800;
        let mut client_logs = None;
        let (mut terrain, mut paged_terrain) = (None::<PathBuf>, false);
        let mut resources = None;
        let mut world = None;
        let mut stock_text = None;
        let mut client_text = None::<PathBuf>;
        let mut security_log = None;
        let mut group_invite_ttl_ms = osfr_tools::social_lists::DEFAULT_GROUP_INVITE_TTL_MS;
        let mut guild_invite_ttl_ms = osfr_tools::guilds::DEFAULT_INVITE_WINDOW_MS;
        let mut rules = osfr_tools::server_rules::ServerRules::default();
        while let Some(key) = args.next() {
            if key == "--portrait-uploads" {
                if !bind.ip().is_loopback() {
                    return Err("--portrait-uploads requires a loopback bind".into());
                }
                portrait_uploads = true;
                continue;
            }
            if key == "--stop-with-stdin" {
                stop_with_stdin = true;
                continue;
            }
            if key == "--dev-tools" {
                dev_tools = true;
                continue;
            }
            if key == "--paged-terrain" {
                paged_terrain = true;
                continue;
            }
            if key == "--allow-lan" || key == "--allow-public" {
                (allow_lan, allow_public) = (true, allow_public || key == "--allow-public");
                continue;
            }
            let value = args.next().ok_or("missing option value")?;
            if let Some(at) = osfr_tools::server_rules::FLAGS.iter().position(|flag| *flag == key) {
                rules.set(osfr_tools::server_rules::KEYS[at], &value)?;
                continue;
            }
            match key.as_str() {
                "--reference" => reference = Some(PathBuf::from(value)),
                "--state" => state = Some(PathBuf::from(value)),
                "--content" => content = Some(PathBuf::from(value)),
                "--player-reports" => player_reports = Some(PathBuf::from(value)),
                "--mod" => mods.push(PathBuf::from(value)),
                "--identity" => identity = Some(PathBuf::from(value)),
                "--account-store" => account_store = Some(PathBuf::from(value)),
                "--ticket" => gateway_ticket = value,
                "--handoff-key-file" => handoff_key_file = Some(PathBuf::from(value)),
                "--seconds" => seconds = value.parse()?,
                "--max-sessions" => {
                    max_sessions = value.parse::<usize>().ok()
                        .filter(|n| (1..=1024).contains(n))
                        .ok_or("--max-sessions must be 1..=1024")?;
                }
                "--studio-port" => studio_port = value.parse()?,
                "--client-logs" => client_logs = Some(PathBuf::from(value)),
                "--world" => world = Some(PathBuf::from(value)),
                "--security-log" => security_log = Some(PathBuf::from(value)),
                "--group-invite-ttl-ms" => group_invite_ttl_ms = value.parse()?,
                "--guild-invite-ttl-ms" => guild_invite_ttl_ms = value.parse()?,
                "--client-locale" => {
                    let dat = Path::new(&value).join("en_us_data.dat");
                    stock_text = Some(Arc::new(osfr_tools::world_text::stock_hashes(&dat)?));
                    client_text = Some(dat);
                    osfr_tools::card_rules::script::find_beside(Path::new(&value));
                }
                "--terrain" => terrain = Some(PathBuf::from(value)),
                "--resources" => {
                    resources = Some(Arc::new(osfr_tools::style_cards::ClientTables::load(
                        Path::new(&value),
                    )?))
                }
                "--trace" | "--tick-stats-seconds" | "--admin-port" | "--admin-bind"
                | "--admin-web" | "--admin-client" => {} // read in `run` (`admin_http`)
                _ => return Err(format!("unknown option {key}").into()),
            }
        }
        if let Some(dat) = client_text {
            // L072: names for the referee panel's lists. After the loop: `--content` may come last.
            osfr_tools::world_text::install_locale(osfr_tools::world_text::client_rows(&dat, content.as_deref())?);
        }
        if !(1..=osfr_tools::guilds::MAX_INVITE_WINDOW_MS).contains(&guild_invite_ttl_ms) {
            return Err("--guild-invite-ttl-ms must be 1..=600000".into());
        }
        // Security Model L1/L5: loopback by default; a private-network bind only
        // with --allow-lan (L075: 0.0.0.0 with --allow-public), in account-store mode, no dev tools.
        if !osfr_tools::net_policy::bind_allowed(bind.ip(), allow_lan, allow_public) {
            return Err("gateway binds loopback, a private-network IP with --allow-lan, or 0.0.0.0 with --allow-public".into());
        }
        if !bind.ip().is_loopback() && (dev_tools || account_store.is_none()) {
            return Err(
                "a non-loopback gateway needs --account-store and refuses --dev-tools".into(),
            );
        }
        if reference.is_none() && content.is_none() {
            return Err("without --reference the startup messages come from --content".into());
        }
        let terrain = match terrain {
            Some(dir) if paged_terrain => Some(osfr_tools::terrain::Terrain::load_paged(&dir)?),
            Some(dir) => Some(osfr_tools::terrain::Terrain::load(&dir)?),
            None => None,
        };
        let handoff_key = handoff_key_file
            .map(fs::read)
            .transpose()?
            .unwrap_or_default();
        if account_store.is_some() && handoff_key.len() < 16 {
            return Err("--account-store requires a 16-byte --handoff-key-file".into());
        }
        let options = Options {
            bind,
            reference: reference.unwrap_or_default(),
            state: state.ok_or("--state is required")?,
            content,
            identity,
            account_store,
            gateway_ticket,
            handoff_key,
            seconds,
            dev_tools,
            studio_port,
            client_logs,
            terrain: terrain.map(Arc::new),
            resources,
            world,
            stock_text,
            allow_lan,
            security_log,
            group_invite_ttl_ms,
            guild_invite_ttl_ms,
            rules,
        };
        if !mods.is_empty() && options.content.is_none() {
            return Err("--mod changes the world content, so it needs --content".into());
        }
        Ok(Self { options, max_sessions, portrait_uploads, stop_with_stdin, mods, player_reports })
    }

    /// Play from a copy of the content with the mods laid over it. What builders place in the
    /// running world keeps going to the original folder, so it outlives the copy.
    pub(super) fn apply_mods(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let Some(content) = self.options.content.clone().filter(|_| !self.mods.is_empty()) else {
            return Ok(());
        };
        let out = content.with_file_name("modded-content");
        for done in osfr_tools::mods::build(&content, &self.mods, &out)? {
            let (id, version) = (done.manifest.id, done.manifest.version);
            event(json!({"event":"mod_loaded","id":id,"version":version,"files":done.files}));
        }
        // A mistake in the items ends the start, not the login of every player.
        osfr_tools::inventory::Inventory::load(&out, None)?;
        self.options.world.get_or_insert(content);
        self.options.content = Some(out);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(extra: &[&str]) -> Result<Launch, Box<dyn std::error::Error>> {
        Launch::parse(["127.0.0.1:0", "--state", "state", "--reference", "ref"]
            .into_iter().chain(extra.iter().copied()).map(String::from))
    }

    #[test]
    fn admission_rejects_invalid_limits_and_keeps_portraits_opt_in() {
        let default = parse(&[]).unwrap();
        assert_eq!(default.max_sessions, 16);
        assert!(!default.portrait_uploads);
        for n in ["0", "-1", "1025", "4.2", "invalid"] {
            assert!(parse(&["--max-sessions", n]).is_err());
        }
        assert!(parse(&["--max-sessions"]).is_err());
        for n in [1, 17, 1024] {
            let args = parse(&["--portrait-uploads", "--max-sessions", &n.to_string()]).unwrap();
            assert_eq!(args.max_sessions, n);
            assert!(args.portrait_uploads);
        }
        let err = Launch::parse(["0.0.0.0:0", "--allow-public", "--portrait-uploads"]
            .into_iter().map(String::from)).err().unwrap();
        assert!(err.to_string().contains("loopback"));
    }

    #[test]
    fn admission_at_capacity_replays_only_live_handshakes_and_bounds_reconnects() {
        use super::super::tests::test_support;
        let scratch = test_support::Scratch::new("admission");
        let mut options = test_support::options(scratch.state());
        if !test_support::fixtures_present(&options) {
            eprintln!("admission: no local gateway fixture");
            return;
        }
        options.account_store = Some(scratch.path().join("accounts.json"));
        let mut server = Server::with_limit(options, 2).unwrap();
        assert!(server.tick_stats.sessions.is_none());
        server.tick_stats = tick_stats::TickStats::new(Duration::from_secs(5));
        let peers = [(); 3].map(|_| UdpSocket::bind("127.0.0.1:0").unwrap());
        let connect = |host: &mut Server, index: usize, id| {
            let peer = peers[index].local_addr().unwrap();
            host.accept_handshake(peer, SessionRequest { id, crc_length: 3, buffer_size: 1400 }).unwrap();
            SessionKey { peer, connection_id: id }
        };
        let first = connect(&mut server, 0, 1);
        let second = connect(&mut server, 1, 2);
        let session_id = server.sessions[&second].id;
        connect(&mut server, 1, 2);
        assert_eq!(server.sessions[&second].id, session_id);
        let refused = connect(&mut server, 2, 3);
        assert!(!server.sessions.contains_key(&refused));
        // A silent connection past its grace makes room; one that chose its character never does.
        let past = Instant::now() - Duration::from_secs(3);
        for held in server.sessions.values_mut() {
            held.session_start = past;
        }
        server.sessions.get_mut(&second).unwrap().selected_character = true;
        let joined = connect(&mut server, 2, 14);
        assert!(server.sessions.contains_key(&joined) && server.sessions.contains_key(&second));
        assert!(!server.sessions.contains_key(&first));
        // Each round replays the ended handshake from its own address: the first one is peer 2's.
        let (mut key, mut index) = (joined, 2);
        for id in 4..=13 {
            let old = server.sessions.remove(&key).unwrap();
            server.end_session(key, old, "login_deadline");
            connect(&mut server, index, key.connection_id);
            assert!(!server.sessions.contains_key(&key));
            (key, index) = (connect(&mut server, 0, id), 0);
            assert_eq!(server.sessions.len(), 2);
            assert_eq!(server.world.session_keys.len(), 2);
        }
        assert_eq!(server.retired_handshakes.len(), 8);
        assert_eq!(server.sessions[&second].id, session_id);
        let report = server.tick_stats.sessions.as_ref().unwrap().report();
        assert_eq!(report, json!({
            "event": "session_totals", "started": 13, "ended": 11, "peak": 2,
            "refused": 1, "close_faults": 0, "datagrams_sent": 11, "datagrams_received": 0,
        }));
        server.shutdown().unwrap();
        assert!(server.tick_stats.sessions.is_none());
        assert!(server.world.session_keys.is_empty());
    }

    #[test]
    fn expanded_admission_preserves_per_account_throttles() {
        let mut policy = Security::with_limit(17);
        let now = Instant::now();
        for id in 1..=17 {
            assert!(policy.allow_combat(id, now));
            assert!(policy.jump_relays.allow(id, now));
        }
        assert!(!policy.allow_combat(18, now));
        assert!(!policy.jump_relays.allow(18, now));
        for _ in 1..20 {
            assert!(policy.allow_combat(17, now));
        }
        assert!(!policy.allow_combat(17, now));
    }
}
