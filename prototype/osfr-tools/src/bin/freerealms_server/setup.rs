//! `setup`: a few questions, or flags; then the data folder, the settings file, the secrets, and
//! copies of the world content and of the player's own game data. Running it again keeps
//! everything that is not named.
use super::Arguments;
use super::config::{Access, Config, address, realm_name};
use super::doctor::{self, Level};
use super::files::{LOCALE, World, copy_tree, hold_saves, swap_in, waiting};
use super::game::GameFiles;
use super::system::write_private;
use osfr_tools::net_policy::is_private_network;
use osfr_tools::save_lease::Unfinished;
use osfr_tools::server_rules::{self, ServerRules};
use std::fs;
use std::io::{BufRead, IsTerminal, Write};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};

pub const PUBLIC_RISKS: &str = "\
Before you open a server to the whole internet:
  - Everyone who joins can see your internet address, and roughly where you live.
  - Strangers and bots will try the ports you open, day and night, and can flood your connection.
  - The old game does not scramble what it sends: chat can be read on the way.
  - Use a rented or spare computer, not the one with your photos and passwords.
  - Open only the ports this program names. Keep it up to date, and make backups.
  - You are the one who has to deal with rude or harmful players.
For friends only, a VPN such as Tailscale with --friends is much safer.";

pub fn setup(world: &World, args: &Arguments) -> Result<u8, String> {
    if let Some(message) = waiting(&world.data) {
        return Err(message);
    }
    let new = !world.config().exists();
    if new {
        refuse_foreign_folder(&world.data)?;
    } else {
        world.must_be_stopped("change it")?;
    }
    let mut config = if new { Config::default() } else { world.load_config()? };
    let asked = std::io::stdin().is_terminal() && !args.has("--yes");
    let mut keyboard = std::io::stdin().lock();
    let mut input: Option<&mut dyn BufRead> = if asked { Some(&mut keyboard) } else { None };
    if !asked && !args.has("--yes") {
        return Err("Setup cannot ask questions here. Give the flags you want, and add --yes.".into());
    }
    choose(&mut config, args, &mut input)?;
    let game = match args.get("--game") {
        Some(dir) => Some(PathBuf::from(dir)),
        None if world.login_key().is_file() => None,
        None => find_game(&mut input)?,
    };

    world.make_private()?;
    if let Some(source) = args.get("--import") {
        import(world, source)?;
    }
    if let Some(game) = game {
        println!("Copying what the server needs from your game ...");
        let game = GameFiles::read(&game)?;
        game.install(world)?;
        if let Some(note) = game.note {
            println!("Note: {note}");
        }
    }
    content(world, args)?;
    let identity = world.identity()?;
    world.secret("listing.key")?;
    world.ensure_accounts()?;
    // Validated once more, exactly as `run` will read it.
    let text = config.text();
    Config::parse(&text)?;
    write_private(&world.config(), text.as_bytes())?;

    println!("\nSettings saved in {}", world.config().display());
    println!("Name: {}   Access: {}", config.name, config.access.word());
    println!("Rules: {}", config.rules);
    println!("Server fingerprint: {}", super::files::fingerprint(&identity));
    let problems: Vec<_> = doctor::examine(world, &config, false)
        .into_iter()
        .filter(|finding| finding.level == Level::Bad)
        .collect();
    if !problems.is_empty() {
        println!("\nNot ready to start yet:");
        for problem in problems {
            println!("  - {}", problem.text);
        }
        return Ok(1);
    }
    println!("\nReady. Start it with:  freerealms-server run");
    println!("Then join it in the launcher: freerealms-server invite  prints what to paste.");
    if new && !args.has("--import") {
        println!("Nobody is an admin yet. After you joined:  freerealms-server admin add YOUR-NAME");
    }
    Ok(0)
}

/// `--data` must never turn someone's Documents folder into an owner-only server folder, and the
/// launcher's own folder is only ever copied from.
fn refuse_foreign_folder(data: &Path) -> Result<(), String> {
    if data.join(".osfr-release.json").exists() || data.join("bin").join("admin-web").exists() {
        return Err(format!(
            "{} belongs to the launcher. Choose another --data folder; to copy that world, add: --import {}",
            data.display(),
            data.display()
        ));
    }
    let known = ["content", "terrain", "client", "state", "state.lock", "state.accounts.lock", "keys", "logs", "backups", "run", "mods", "mod-packs", "modded-content"];
    let Ok(entries) = fs::read_dir(data) else { return Ok(()) };
    for entry in entries.flatten() {
        // `.new` and `.previous` are left by a setup that was interrupted.
        let ours = |name: &str| known.contains(&name.trim_end_matches(".new").trim_end_matches(".previous"));
        if !entry.file_name().to_str().is_some_and(ours) {
            return Err(format!("{} already holds other files. Choose a new or empty folder.", data.display()));
        }
    }
    Ok(())
}

/// `input` is the keyboard, or `None` when nothing may be asked.
type Input<'a> = Option<&'a mut dyn BufRead>;

fn choose(config: &mut Config, args: &Arguments, input: &mut Input) -> Result<(), String> {
    let ask = input.is_some();
    if let Some(name) = args.get("--name") {
        config.name = realm_name(name)?;
    } else if ask {
        config.name = question(input, "What is your server called?", &config.name, |text| realm_name(text))?;
    }
    let flags = [("--private", Access::Private), ("--friends", Access::Friends), ("--public", Access::Public)];
    let chosen: Vec<Access> = flags.iter().filter(|(flag, _)| args.has(flag)).map(|(_, access)| *access).collect();
    let before = config.access;
    match chosen.as_slice() {
        [one] => config.access = *one,
        [] if ask => {
            println!("\nWho may join?");
            println!("  1  Only this computer (safest)");
            println!("  2  Friends on my home network or VPN");
            println!("  3  Everyone on the internet");
            let default = match before {
                Access::Private => "1",
                Access::Friends => "2",
                Access::Public => "3",
            };
            config.access = question(input, "Choose 1, 2 or 3.", default, |text| match text {
                "1" => Ok(Access::Private),
                "2" => Ok(Access::Friends),
                "3" => Ok(Access::Public),
                _ => Err("please type 1, 2 or 3.".into()),
            })?;
        }
        [] => {}
        _ => return Err("Choose one of --private, --friends and --public.".into()),
    }
    if config.access == Access::Public && before != Access::Public {
        println!("\n{PUBLIC_RISKS}\n");
        if ask {
            question(input, "Type yes to go public, or no to stop.", "no", |text| match text {
                "yes" => Ok(()),
                _ => Err("nothing was changed.".into()),
            })
            .map_err(|_| "Stopped. Nothing was changed.")?;
        }
    }
    if config.access != before {
        config.address = None;
        config.invited_only = config.access == Access::Public;
    }
    let access = config.access;
    if let Some(text) = args.get("--address") {
        config.address = Some(address(access, text)?);
    } else if access == Access::Friends && config.address.is_none() {
        let found = private_addresses();
        config.address = match found.as_slice() {
            [] if !ask => return Err("This computer has no home network address. Add --address IP.".into()),
            _ if ask => {
                let default = found.first().map(ToString::to_string).unwrap_or_default();
                if found.len() > 1 {
                    println!("Addresses of this computer: {}", found.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "));
                }
                Some(question(input, "This computer's address on your network or VPN?", &default, |text| address(access, text))?)
            }
            [one, ..] => Some(*one),
            [] => None,
        };
    } else if access == Access::Public && config.address.is_none() {
        if !ask {
            return Err("A public server needs your internet address: add --address IP.".into());
        }
        config.address = Some(question(input, "Your internet address (your router or server host shows it)?", "", |text| address(access, text))?);
    }
    match (args.has("--invited-only"), args.has("--anyone")) {
        (true, true) => return Err("Choose one of --invited-only and --anyone.".into()),
        (true, _) => config.invited_only = true,
        (_, true) => config.invited_only = false,
        _ => {}
    }
    rules(&mut config.rules, args, input)?;
    if let Some(dir) = args.get("--programs") {
        let dir = std::path::absolute(dir).map_err(|error| format!("--programs: {error}"))?;
        config.programs = Some(dir);
    }
    for (port, flag) in config.ports.iter_mut().zip(["--game-port", "--login-port", "--account-port"]) {
        if let Some(text) = args.get(flag) {
            *port = text.parse().map_err(|_| format!("{flag} takes a port number."))?;
        }
    }
    Ok(())
}

/// Flags name single rules; without any, one question keeps them all or asks for each.
fn rules(rules: &mut ServerRules, args: &Arguments, input: &mut Input) -> Result<(), String> {
    let had_cheats = rules.cheats;
    let named = server_rules::FLAGS.iter().zip(server_rules::KEYS).filter_map(|(flag, key)| Some((key, args.get(flag)?)));
    let named: Vec<_> = named.collect();
    for (key, value) in &named {
        // In a flag "game" is the empty value of the settings file.
        rules.set(key, if *value == "game" { "" } else { value })?;
    }
    if input.is_some() && named.is_empty() {
        println!("\nRules: {rules}.");
        let change = question(input, "Change the rules? yes or no", "no", |text| match text {
            "yes" => Ok(true),
            "no" => Ok(false),
            _ => Err("please type yes or no.".into()),
        })?;
        let asks = [
            "Cheats: may every player give their own character levels, coins and items? on or off",
            "Coins a new character starts with, or game for the game's own start",
            "Station Cash a new character starts with, or game",
            "Coins earned, in percent (100 is normal, 200 is double)",
            "XP earned, in percent",
        ];
        for ((key, ask), now) in server_rules::KEYS.iter().zip(asks).zip(rules.values()).filter(|_| change) {
            let now = if now.is_empty() { "game".into() } else { now };
            *rules = question(input, ask, &now, |text| {
                let mut next = *rules;
                next.set(key, if text == "game" { "" } else { text }).map(|_| next)
            })?;
        }
    }
    if rules.cheats && !had_cheats {
        println!("\nCheats are on. Once the server has run like this, its world stays marked \"cheats have been used\", also if you turn them off later.");
    }
    Ok(())
}

/// Ask until the answer is right; an empty answer takes the default. The end of the input stops.
fn question<T>(input: &mut Input, ask: &str, default: &str, check: impl Fn(&str) -> Result<T, String>) -> Result<T, String> {
    let mut last = String::new();
    for _ in 0..5 {
        if default.is_empty() {
            print!("{ask} ");
        } else {
            print!("{ask} [{default}] ");
        }
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match input.as_mut().map(|input| input.read_line(&mut line)) {
            Some(Ok(n)) if n > 0 => {}
            _ => return Err("Setup was stopped. Nothing was changed.".into()),
        }
        let answer = if line.trim().is_empty() { default } else { line.trim() };
        match check(answer) {
            Ok(value) => return Ok(value),
            Err(why) => {
                println!("Sorry, {why}");
                last = why;
            }
        }
    }
    Err(last)
}

/// This computer's private addresses, home network first, then a VPN such as Tailscale. As in the
/// launcher (`local.rs` `host_addresses`): connecting UDP only asks for a route, nothing is sent.
fn private_addresses() -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    for probe in ["192.0.2.1:9", "100.100.100.100:9"] {
        let route = UdpSocket::bind("0.0.0.0:0").and_then(|socket| {
            socket.connect(probe)?;
            socket.local_addr()
        });
        if let Ok(IpAddr::V4(ip)) = route.map(|address| address.ip())
            && is_private_network(ip.into())
            && !ip.is_link_local()
            && !found.contains(&ip)
        {
            found.push(ip);
        }
    }
    found
}

/// The launcher's folder on Windows, `%LOCALAPPDATA%\FreeRealmsExpanded`.
fn launcher_folder(name: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(home.join("FreeRealmsExpanded").join(name)).filter(|dir| home.is_absolute() && dir.is_dir())
}

pub fn is_game(dir: &Path) -> bool {
    dir.join("FreeRealms.exe").is_file() && dir.join("locale").join(LOCALE).is_file()
}

pub fn find_game(input: &mut Input) -> Result<Option<PathBuf>, String> {
    if let Some(dir) = launcher_folder("client").filter(|dir| is_game(dir)) {
        return Ok(Some(dir));
    }
    if input.is_none() {
        return Ok(None);
    }
    println!("\nThe server needs some data from your own copy of Free Realms. It is only copied, and only to this server.");
    question(input, "Your game folder (the one with FreeRealms.exe), or skip:", "skip", |text| match text {
        "skip" => Ok(None),
        text if is_game(Path::new(text.trim_matches('"'))) => Ok(Some(PathBuf::from(text.trim_matches('"')))),
        _ => Err("that folder has no FreeRealms.exe and locale folder.".into()),
    })
}

/// Copy the world content into the data folder: never run from the launcher's own copy, which the
/// launcher replaces when it updates.
fn content(world: &World, args: &Arguments) -> Result<(), String> {
    let named = args.get("--content").map(PathBuf::from);
    if named.is_none() && world.content().join("startup").is_dir() {
        return Ok(());
    }
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned()));
    let usual = [
        beside.as_ref().map(|dir| dir.join("content")),
        beside.as_ref().and_then(|dir| Some(dir.parent()?.join("content"))),
        launcher_folder("server").map(|dir| dir.join("content")),
    ];
    let from = match named {
        Some(dir) if dir.join("startup").is_dir() => dir,
        Some(dir) if dir.join("content").join("startup").is_dir() => dir.join("content"),
        Some(dir) => return Err(format!("{} is not a server content folder.", dir.display())),
        None => match usual.into_iter().flatten().find(|dir| dir.join("startup").is_dir()) {
            Some(dir) => dir,
            None => return Ok(()),
        },
    };
    println!("Copying the world from {}. This can take a few minutes ...", from.display());
    // The server download has no terrain, it is too big; the launcher's copy does as well.
    let terrain = [Some(from.with_file_name("terrain")), launcher_folder("server").map(|dir| dir.join("terrain"))]
        .into_iter()
        .flatten()
        .find(|dir| dir.is_dir())
        .unwrap_or_default();
    for (source, place, keep) in [(from, world.content(), true), (terrain, world.terrain(), false)] {
        if source.is_dir() {
            let fresh = place.with_extension("new");
            let _ = fs::remove_dir_all(&fresh);
            copy_tree(&source, &fresh)?;
            swap_in(&fresh, &place, keep)?;
        }
    }
    Ok(())
}

/// Bring in the accounts and characters of a world made elsewhere: the launcher's, or any folder
/// with `state/` in it. The old world is only read, and both are held until all of it is here.
fn import(world: &World, source: &str) -> Result<(), String> {
    let _here = hold_saves(&world.data)?;
    if world.accounts().exists() {
        return Err("This server already has accounts. Import only into a new --data folder. If an import into this one was \
            cut off, its players are here already: run setup again without --import."
            .into());
    }
    let from = match source {
        "launcher" => launcher_folder("server").ok_or("There is no launcher world on this computer. Name its server folder instead.")?,
        dir => PathBuf::from(dir),
    };
    let no_world = || format!("{} holds no world: it has no state folder with accounts.", from.display());
    // Looked at twice: a folder without a world gets no lock file, and only the held one counts.
    let has_accounts = || from.join("state").join("identity.accounts.json").is_file().then_some(()).ok_or_else(no_world);
    if !Unfinished::waits_beside(&from.join("state")) {
        has_accounts()?;
    }
    let _there = hold_saves(&from)?;
    has_accounts()?;
    println!("Copying the world's players ...");
    let fresh = world.data.join("state.new");
    let _ = fs::remove_dir_all(&fresh);
    copy_tree(&from.join("state"), &fresh)?;
    // As in `restore`: this world's own mark stays, though it has no accounts yet.
    if server_rules::cheats_used(&world.state()) {
        server_rules::remember_cheats(&fresh).map_err(|error| format!("Cannot keep the cheats mark: {error}"))?;
    }
    let _ = fs::remove_file(fresh.join("identity.accounts.json.lock"));
    // The launcher keeps its realm's identity with its profile; other folders keep it in keys/.
    let profile = std::env::var_os("APPDATA")
        .map(|home| PathBuf::from(home).join("FreeRealmsExpanded").join("profiles").join("local-realm").join("realm"))
        .filter(|_| launcher_folder("server").is_some_and(|dir| dir == from));
    let mut keys = Vec::new();
    for name in ["server.id", "listing.key"] {
        let places = [Some(from.join("keys").join(name)), profile.as_ref().map(|dir| dir.join(name))];
        let kept = places.into_iter().flatten().find_map(|path| fs::read(path).ok()).filter(|bytes| bytes.len() == 32);
        match kept {
            Some(bytes) => keys.push((name, bytes)),
            None if name == "server.id" => {
                println!("Note: that world's identity was not found, so this server gets a new one. Friends must join it again.");
            }
            None => {}
        }
    }
    // A world of this program brings its console account along.
    let console = fs::read(from.join("keys").join("console.json")).ok();
    keys.extend(console.clone().map(|bytes| ("console.json", bytes)));
    if let Some(kept) = world.replace_state(&fresh, "before-import", &keys)? {
        println!("What was here is kept in {}", kept.display());
    }
    super::system::private_dir(&world.state())?;
    if console.is_some() {
        return Ok(());
    }
    println!(
        "Your players are here. To play your launcher character on this server, join it with the name \"local\", copy the \
         public key the launcher shows, and allow it: freerealms-server allow-key local KEY"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers(text: &str, flags: &[&str]) -> Result<Config, String> {
        let flags: Vec<String> = flags.iter().map(|flag| (*flag).to_owned()).collect();
        let args = Arguments::parse(&flags, super::super::SETUP_FLAGS)?;
        let mut config = Config::default();
        let mut typed = text.as_bytes();
        choose(&mut config, &args, &mut Some(&mut typed))?;
        Config::parse(&config.text())
    }

    #[test]
    fn pressing_enter_makes_a_private_server() {
        assert_eq!(answers("\n\n\n", &[]).unwrap(), Config::default());
    }

    #[test]
    fn a_wrong_answer_is_asked_again_and_public_needs_a_yes() {
        let public = answers("x\nHousing Party\n9\n3\nyes\n192.168.1.20\n8.8.4.4\n\n", &[]).unwrap();
        assert_eq!((public.access, public.name.as_str()), (Access::Public, "Housing Party"));
        assert!(public.invited_only, "strangers do not make accounts unless the host says so");
        for stop in ["Housing Party\n3\n\n", "Housing Party\n3\nno\n", "Housing Party\n3\n", ""] {
            assert!(answers(stop, &[]).is_err(), "{stop:?}");
        }
    }

    #[test]
    fn flags_answer_their_own_question() {
        let friends = answers("\n", &["--name", "Our Realm", "--friends", "--address", "100.100.1.2"]).unwrap();
        assert_eq!(friends.bind().to_string(), "100.100.1.2");
        assert!(answers("", &["--name", "Our Realm", "--friends", "--public"]).is_err());
    }

    #[test]
    fn rules_are_asked_only_when_wanted_and_flags_set_single_ones() {
        let asked = answers("\n\nyes\nmaybe\non\n500\n2000000\n0\n\n300\n", &[]).unwrap().rules;
        let wanted = ServerRules { cheats: true, starting_coins: Some(500), starting_station_cash: Some(0), coin_rate: 100, xp_rate: 300 };
        assert_eq!(asked, wanted);
        let one = answers("\n\n", &["--starting-coins", "250"]).unwrap().rules;
        assert_eq!(one, ServerRules { starting_coins: Some(250), ..Default::default() });
        for bad in [["--cheats", "yes"], ["--starting-coins", "-5"], ["--starting-station-cash", "1000001"], ["--coin-rate", "50"]] {
            assert!(answers("\n\n\n", &bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_import_keeps_this_worlds_cheats_mark() {
        let dir = std::env::temp_dir().join(format!("freerealms-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (world, from) = (World { data: dir.join("new") }, dir.join("old"));
        fs::create_dir_all(from.join("state")).unwrap();
        fs::write(from.join("state/identity.accounts.json"), "{}").unwrap();
        server_rules::remember_cheats(&world.state()).unwrap();
        import(&world, from.to_str().unwrap()).unwrap();
        assert!(world.accounts().exists() && server_rules::cheats_used(&world.state()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_with_other_things_in_it_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("freerealms-foreign-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        refuse_foreign_folder(&dir).unwrap();
        fs::create_dir_all(dir.join("state")).unwrap();
        fs::create_dir_all(dir.join("content.new")).unwrap();
        refuse_foreign_folder(&dir).unwrap();
        fs::create_dir_all(dir.join("bin/admin-web")).unwrap();
        assert!(refuse_foreign_folder(&dir).unwrap_err().contains("launcher"));
        fs::remove_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("Holiday photos")).unwrap();
        assert!(refuse_foreign_folder(&dir).unwrap_err().contains("other files"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
