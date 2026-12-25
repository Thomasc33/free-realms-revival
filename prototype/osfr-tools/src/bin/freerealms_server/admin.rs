//! The commands that talk to a running server or change its accounts.
use super::Arguments;
use super::api::{Session, hex, query, unhex32};
use super::config::{Access, Config, PORTS};
use super::files::{World, fingerprint};
use super::run::stamp;
use super::system::{clean, quoted, write_private};
use osfr_tools::account_store::{AccountRole, AccountStore};
use osfr_tools::admin::{Staff, audit};
use osfr_tools::login_auth::login_handle_hash;
use osfr_tools::{player_reports, server_rules};
use serde_json::{Value, json};
use std::fs;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

fn sign_in(world: &World) -> Result<Session, String> {
    if !world.is_running() {
        return Err("The server is not running. Start it with: freerealms-server run".into());
    }
    let address = world.running().and_then(|running| running.admin).ok_or("The server is still starting. Try again in a moment.")?;
    Session::open(world, address)
}

fn with<T>(world: &World, work: impl FnOnce(&Session) -> Result<T, String>) -> Result<T, String> {
    work(&sign_in(world)?)
}

pub fn player_name(row: &Value) -> String {
    clean(row["name"].as_str().unwrap_or_default())
}

/// 0 running, 3 not running (as `systemctl status`), 1 running but not answering.
pub fn status(world: &World) -> Result<u8, String> {
    let config = world.load_config()?;
    if !world.is_running() {
        println!("{} is not running. Start it with: freerealms-server run", config.name);
        return Ok(3);
    }
    let Some(running) = world.running() else {
        println!("{} is starting.", config.name);
        return Ok(0);
    };
    let status = with(world, |session| session.get("/status"))?;
    let minutes = now().saturating_sub(running.started) / 60;
    println!("{} is running.", config.name);
    println!("  Who can join  {}", match config.access {
        Access::Private => "only this computer".into(),
        Access::Friends => format!("your network or VPN, at {}", config.reach(1)),
        Access::Public => format!("everyone on the internet, at {}", config.reach(1)),
    });
    println!("  New accounts  {}", if config.invited_only { "invited names only" } else { "anyone who can join" });
    println!("  Rules         {}", config.rules);
    if server_rules::cheats_used(&world.state()) {
        println!("  Cheats        have been used in this world");
    }
    println!("  Playing now   {} of {}", status["online"], config.max_players);
    println!("  Running for   {} h {} min", minutes / 60, minutes % 60);
    println!("  Restarts      {}", running.restarts);
    println!("  Saves         {}", if status["saves_ok"] == true { "fine" } else { "cannot be read! Run: freerealms-server doctor" });
    println!("  Fingerprint   {}", fingerprint(&world.identity()?));
    Ok(0)
}

pub fn stop(world: &World) -> Result<u8, String> {
    if !world.is_running() {
        println!("The server is not running.");
        return Ok(0);
    }
    write_private(&world.stop_note(), b"stop\n")?;
    println!("Stopping. The server saves every character first ...");
    let begun = Instant::now();
    while world.is_running() {
        if begun.elapsed() > Duration::from_secs(75) {
            return Err("The server has not stopped yet. Look at the window it runs in.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    println!("Stopped.");
    Ok(0)
}

/// What a friend pastes into the launcher (`redesign.rs` `split_join_details` reads these lines).
pub fn invite(world: &World, args: &Arguments) -> Result<u8, String> {
    let config = world.load_config()?;
    let identity = world.identity()?;
    if let Some(name) = args.words.first() {
        login_handle_hash(name).map_err(|_| "A player name here is 3 to 32 letters, digits, - or _.")?;
        if config.invited_only {
            allow(world, name)?;
            println!("{name} may now make an account. Whoever joins first with that name gets it, so ask them to join soon.\n");
        } else {
            println!("Anyone who can join may make an account, so {name} needs no invitation.\n");
        }
    } else if config.invited_only {
        println!("Only invited names may join. Add your friend's name:  freerealms-server invite NAME\n");
    }
    println!("Send this to your friend. In the launcher they press Change, then Join a friend's realm, and paste it:\n");
    println!("Realm address: {}", config.reach(1));
    println!("Server identity: {}", hex(&identity));
    if config.ports[2] != PORTS[2] {
        // After the identity: older launchers read the first two lines only.
        println!("Account address: {}", config.reach(2));
    }
    println!();
    println!("The launcher then shows this fingerprint. It must be the same: {}", fingerprint(&identity));
    if config.access == Access::Private {
        println!("\nThis server is private: these details work on this computer only. To let friends in: freerealms-server setup --friends");
    }
    if config.ports[2] != PORTS[2] {
        println!("\nThis server uses another account port. A launcher older than this server does not read the third line: there your friend types the account address in Settings, under Advanced.");
    }
    Ok(0)
}

/// Add a name to `whitelist.txt`; a running server notices by itself.
fn allow(world: &World, name: &str) -> Result<(), String> {
    let path = world.whitelist();
    let mut text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    if text.lines().any(|line| line.trim() == name) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text += name;
    text.push('\n');
    write_private(&path, text.as_bytes())
}

pub fn players(world: &World, args: &Arguments) -> Result<u8, String> {
    if args.has("--all") {
        let (total, rows) = with(world, |session| {
            let reply = session.get("/players?sort=last_seen&page=1")?;
            Ok((reply["total"].as_u64().unwrap_or(0), reply["rows"].as_array().cloned().unwrap_or_default()))
        })?;
        println!("{:<8} {:<28} {:<10} {:<20} {}", "Number", "Name", "Role", "Last seen (UTC)", "Note");
        for row in &rows {
            let seen = match row["last_seen"].as_u64() {
                _ if row["online"] == true => "playing now".into(),
                Some(at) => stamp(at),
                None => "never".into(),
            };
            let note = [("banned", "banned"), ("muted", "muted"), ("cheats_used", "used cheats")];
            let note: Vec<_> = note.iter().filter(|(key, _)| row[*key] == true).map(|(_, note)| *note).collect();
            let note = note.join(", ");
            println!("{:<8} {:<28} {:<10} {seen:<20} {note}", row["character_id"].to_string(), player_name(row), word(&row["role"]));
        }
        println!("{} of {total} characters.", rows.len());
        return Ok(0);
    }
    let rows = with(world, |session| session.get("/players/online"))?;
    let rows = rows.as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        println!("Nobody is playing right now. To see everyone who ever joined: freerealms-server players --all");
        return Ok(0);
    }
    println!("{:<8} {:<28} {:<10} {:<6} {:<8} {}", "Number", "Name", "Role", "Level", "Minutes", "Place");
    for row in &rows {
        println!(
            "{:<8} {:<28} {:<10} {:<6} {:<8} {}",
            row["character_id"].to_string(),
            player_name(row),
            word(&row["role"]),
            row["level"].as_u64().map_or("-".into(), |level| level.to_string()),
            row["session_s"].as_u64().unwrap_or(0) / 60,
            word(&row["zone_name"]),
        );
    }
    Ok(0)
}

/// Read from the files, so it works while the server is stopped too.
pub fn reports(world: &World, args: &Arguments) -> Result<u8, String> {
    let file = world.reports();
    let found = player_reports::read(&file).map_err(|error| format!("Cannot read {}: {error}", file.display()))?;
    let all = found.reports.len();
    let shown = if args.has("--all") { all } else { all.min(10) };
    let accounts = world.accounts();
    // Without them the reports are still worth reading.
    let now = player_reports::characters(&accounts);
    for report in &found.reports[..shown] {
        let (from, about) = (&report.from, &report.about);
        println!("{} UTC  {} (number {}, account {})", stamp(report.time), clean(&about.name), about.character, report.about_account);
        println!("  Reported by {} (number {}, account {})", clean(&from.name), from.character, report.account);
        println!("  Reason: {}", report.kind.words());
        if !report.words.is_empty() {
            println!("  In their words:\n{}", quoted(&report.words));
        }
        if report.lines.is_empty() {
            println!("  The server remembers no lines from {}.", clean(&about.name));
        }
        for line in &report.lines {
            println!("  {} [{}]\n{}", stamp(line.time), clean(&line.channel), quoted(&line.text));
        }
        println!("  {}", report.today(now.as_deref().ok()));
        if report.about_account != 0 && now.is_ok() {
            println!("  To keep them out: freerealms-server ban --account {}", report.about_account);
        }
        println!();
    }
    match all {
        0 if found.unreadable == 0 => println!("Nobody has reported anything."),
        0 => {}
        all if all > shown => println!("{shown} of {all} reports. All of them: freerealms-server reports --all"),
        all => println!("{all} in all. They are deleted after {} days.", player_reports::LIMITS.keep_days),
    }
    if let Err(error) = now && shown > 0 {
        println!("Cannot read the accounts, {}: {error}", accounts.display());
    }
    if let Some(line) = found.unreadable_line(&player_reports::LIMITS) {
        println!("{line} Look at {}", file.display());
    }
    Ok(0)
}

fn word(value: &Value) -> String {
    clean(value.as_str().unwrap_or("-"))
}

/// One character by its number or exact name. Never the nearest match: a look-alike name must not
/// be able to take a ban or a gift meant for another.
fn find(session: &Session, who: &str) -> Result<(u64, String), String> {
    let number = who.parse::<u64>().ok();
    let mut found = Vec::new();
    for page in 1..=40 {
        let reply = session.get(&format!("/players?page={page}&q={}", query(who)))?;
        let rows = reply["rows"].as_array().cloned().unwrap_or_default();
        found.extend(rows.iter().filter_map(|row| {
            let (id, name) = (row["character_id"].as_u64()?, row["name"].as_str()?);
            let same = match number {
                Some(number) => number == id,
                None => name.to_lowercase() == who.trim().to_lowercase(),
            };
            same.then(|| (id, clean(name)))
        }));
        if rows.len() < 50 {
            break;
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("There is no player called {}. See: freerealms-server players --all", clean(who))),
        _ => {
            let numbers: Vec<_> = found.iter().map(|(id, _)| id.to_string()).collect();
            Err(format!("More than one player is called {}. Use the number instead: {}", clean(who), numbers.join(", ")))
        }
    }
}

/// kick, ban, unban, mute, unmute.
pub fn moderate(world: &World, op: &str, args: &Arguments) -> Result<u8, String> {
    let who = args.words.join(" ");
    let mut body = json!({"op": op});
    if let Some(minutes) = args.get("--minutes") {
        body["minutes"] = json!(minutes.parse::<u32>().map_err(|_| "--minutes takes a whole number.")?);
    }
    if let Some(reason) = args.get("--reason") {
        body["reason"] = json!(reason);
    }
    let name = match args.get("--account") {
        Some(_) if !args.words.is_empty() => return Err("Use a name or --account, not both.".into()),
        Some(number) => {
            let id = number.parse::<u64>().map_err(|_| "--account takes the account's number.")?;
            with(world, |session| session.post(&format!("/accounts/{id}/moderate"), &body))?;
            let now = player_reports::characters(&world.accounts()).unwrap_or_default();
            let names: Vec<_> = now.iter().filter(|one| one.account == id).map(|one| clean(&one.character.name)).collect();
            format!("Account {id} ({})", if names.is_empty() { "no character now".into() } else { names.join(", ") })
        }
        None if who.trim().is_empty() => return Err(format!("{op} needs a name, or --account NUMBER.")),
        None => with(world, |session| {
            let (id, name) = find(session, &who)?;
            session.post(&format!("/players/{id}/moderate"), &body)?;
            Ok(name)
        })?,
    };
    let done = match op {
        "kick" => "was sent out. They can come back; to keep them out, use ban.",
        "ban" => "is banned.",
        "unban" => "may join again.",
        "mute" => "cannot chat now.",
        _ => "can chat again.",
    };
    println!("{name} {done}");
    Ok(0)
}

pub fn announce(world: &World, args: &Arguments) -> Result<u8, String> {
    let body = json!({"to": "all", "text": args.words.join(" ")});
    let reply = with(world, |session| session.post("/announce", &body))?;
    println!("Sent to {} players.", reply["delivered"]);
    Ok(0)
}

/// `realm` commands run as an admin's own character, so one must be in the game.
pub fn cheat(world: &World, args: &Arguments) -> Result<u8, String> {
    let text = args.words.join(" ");
    let text = text.strip_prefix("realm ").unwrap_or(&text);
    let (name, lines) = with(world, |session| {
        // From the accounts, so an admin made a moment ago counts at once.
        let online = session.get("/players?online=true&role=admin")?;
        let admins: Vec<(u64, String)> = online["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row["character_id"].as_u64()?, player_name(row))))
            .collect();
        let (id, name) = match args.get("--as") {
            Some(who) => find(session, who)?,
            None => match admins.as_slice() {
                [one] => one.clone(),
                [] => return Err("A cheat is done by an admin's character, and no admin is playing. Join the game first; if \
                    you are not an admin yet: freerealms-server admin add YOUR-NAME"
                    .into()),
                _ => return Err("More than one admin is playing. Say which one: --as NAME".into()),
            },
        };
        let reply = session.post("/command", &json!({"text": text, "character": id})).map_err(|error| {
            if error.starts_with("Enter the world") { format!("{name} is not in the game right now.") } else { error }
        })?;
        Ok((name, reply["lines"].as_array().cloned().unwrap_or_default()))
    })?;
    println!("Done as {name}:");
    for line in &lines {
        println!("  {}", word(line));
    }
    if lines.is_empty() {
        println!("  The game gave no answer.");
    }
    Ok(0)
}

/// The account behind a name: the login name chosen in the launcher, or a character's name. The
/// two are different things that strangers choose freely, so a clash is refused, not guessed.
fn account_of(world: &World, store: &AccountStore, name: &str) -> Result<u64, String> {
    if let Some(id) = name.strip_prefix('#') {
        let id = id.parse::<u64>().ok().filter(|id| store.account(*id).is_some());
        return id.ok_or_else(|| "There is no account with that number.".into());
    }
    let login = login_handle_hash(name).ok().and_then(|hash| store.account_id_by_login_hash(&hash));
    let wanted = name.trim().to_lowercase();
    let mut owners: Vec<u64> = store
        .characters()
        .filter(|record| record.identity.display_name().to_lowercase() == wanted)
        .map(|record| record.owner_account_id)
        .chain(login)
        .collect();
    owners.sort_unstable();
    owners.dedup();
    match owners.as_slice() {
        [one] if Some(*one) == world.console().map(|console| console.account) => Err("That is the server's own account.".into()),
        [one] => Ok(*one),
        [] => Err(format!("Nobody called {} has joined yet. They must join once first.", clean(name))),
        _ => {
            let list: Vec<_> = owners.iter().map(|id| format!("#{id} ({})", characters(store, *id))).collect();
            Err(format!("{} fits more than one account. Use the number: {}", clean(name), list.join(", ")))
        }
    }
}

fn characters(store: &AccountStore, account: u64) -> String {
    let names: Vec<_> = store
        .characters()
        .filter(|record| record.owner_account_id == account)
        .map(|record| clean(&record.identity.display_name()))
        .collect();
    if names.is_empty() { "no character yet".into() } else { names.join(", ") }
}

/// Change the account file under its lock, and note it in the staff log. Login and the game server
/// may be running: they read it again each time (`AccountStoreLock`).
fn change(
    world: &World,
    name: &str,
    action: &str,
    after: Value,
    edit: impl FnOnce(&mut AccountStore, u64) -> std::io::Result<()>,
) -> Result<String, String> {
    let _lock = world.lock_accounts()?;
    let mut store = world.load_accounts()?;
    let account = account_of(world, &store, name)?;
    edit(&mut store, account).map_err(|error| format!("That did not work: {}", clean(&error.to_string())))?;
    world.save_accounts(&store)?;
    let row = audit::Row {
        time: now(),
        staff: Staff { account_id: world.console().map_or(0, |console| console.account), name: "freerealms-server".into() },
        action: action.into(),
        target: audit::Target { account_id: Some(account), ..Default::default() },
        before: Value::Null,
        after,
        reason: None,
        via: "console".into(),
    };
    audit::record(&audit::dir_for(&world.accounts()), &row).map_err(|error| format!("Done, but the staff log could not be written: {error}"))?;
    Ok(format!("account #{account} ({})", characters(&store, account)))
}

pub fn admins(world: &World, args: &Arguments) -> Result<u8, String> {
    world.load_config()?;
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    let (verb, role) = match words.first() {
        Some(&"add") if words.len() > 1 => ("role", AccountRole::Admin),
        Some(&"remove") if words.len() > 1 => ("role", AccountRole::Player),
        Some(&"list") | None => ("list", AccountRole::Admin),
        _ => return Err("Use: admin add NAME, admin remove NAME, or admin list.".into()),
    };
    if verb == "list" {
        let store = world.load_accounts()?;
        let own = world.console().map(|console| console.account);
        let mut none = true;
        for id in store.account_ids().filter(|id| Some(*id) != own) {
            if let Some(role @ (AccountRole::Admin | AccountRole::Moderator)) = store.account_role(id) {
                none = false;
                println!("#{id}  {}  {}", if role == AccountRole::Admin { "admin" } else { "moderator" }, characters(&store, id));
            }
        }
        if none {
            println!("Nobody is an admin. Add one with: freerealms-server admin add NAME");
        }
        return Ok(0);
    }
    let after = json!({"role": if role == AccountRole::Admin { "admin" } else { "player" }});
    let who = change(world, &words[1..].join(" "), "role", after, |store, id| store.set_account_role_offline(id, role))?;
    if role == AccountRole::Admin {
        println!("{who} is an admin now, with every power in the game. Take it back with: admin remove NAME");
    } else {
        println!("{who} is a plain player now.");
    }
    Ok(0)
}

/// For a new computer, or a world that came from the launcher: let one more key open an account.
pub fn allow_key(world: &World, args: &Arguments) -> Result<u8, String> {
    world.load_config()?;
    let [name, key] = args.words.as_slice() else {
        return Err("Use: allow-key NAME KEY. The launcher shows the public key when you join.".into());
    };
    let key = unhex32(key).ok_or("The public key is 64 digits from 0-9 and a-f. Copy it from the launcher.")?;
    let who = change(world, name, "add_key", json!({"public_key": hex(&key)}), |store, id| store.add_public_key(id, &key))?;
    println!("Whoever has that key can now play as {who}.");
    Ok(0)
}

/// The version of docs/Server-operator-terms.md that a listing accepts (`scripts/servers.py` `TERMS`).
const OPERATOR_TERMS: &str = "2026-12-23";

/// A file for `servers/` in the project's repository (`servers/README.md`).
pub fn registry_entry(world: &World, args: &Arguments) -> Result<u8, String> {
    let config = world.load_config()?;
    let listing = ed25519_dalek::SigningKey::from_bytes(&world.secret("listing.key")?);
    let entry = entry(&config, &hex(&world.identity()?), &hex(listing.verifying_key().as_bytes()), server_rules::cheats_used(&world.state()), args)?;
    let slug: Vec<String> = config
        .name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    // The file goes to standard output alone, so `> servers/name.json` works.
    eprintln!("Save this as servers/{}.json. Listing makes your internet address public for good.", slug.join("-"));
    eprintln!("Keep the server running: the list asks it to prove that it is yours.\n");
    println!("{entry}");
    Ok(0)
}

fn entry(config: &Config, identity: &str, listing_key: &str, cheats_used: bool, args: &Arguments) -> Result<String, String> {
    if config.access != Access::Public {
        return Err("Only a public server can be listed. This one is not: freerealms-server setup --public --address IP".into());
    }
    if config.ports[1..] != PORTS[1..] {
        return Err("The public list only takes servers on ports 20042 and 20043.".into());
    }
    if !args.has("--accept-terms") {
        return Err("The public list has terms: docs/Server-operator-terms.md (no selling, no paid benefits). If you accept them, add --accept-terms".into());
    }
    let owner = args.get("--owner").ok_or("Add your GitHub name: --owner NAME")?;
    let name_like = |c: char| c.is_ascii_alphanumeric() || c == '-';
    if owner.is_empty() || owner.len() > 39 || !owner.chars().all(name_like) || owner.starts_with('-') || owner.ends_with('-') || owner.contains("--") {
        return Err("--owner must be a GitHub user name.".into());
    }
    let region = args.get("--region").ok_or("Add your part of the world: --region NA, EU, AS, OC, SA or AF")?;
    if !["NA", "EU", "AS", "OC", "SA", "AF"].contains(&region) {
        return Err("--region must be NA, EU, AS, OC, SA or AF.".into());
    }
    let description = args.get("--description").unwrap_or_default();
    let text = |c: char| c.is_ascii_alphanumeric() || " '&!?.,:;()_+-".contains(c);
    if description.len() > 100 || !description.chars().all(text) || description.trim() != description || description.contains("  ") {
        return Err("--description may be up to 100 plain letters, digits and simple punctuation.".into());
    }
    // Written by hand to keep the order of the documentation; every value was checked above.
    let mut lines = vec![
        ("name", config.name.clone()),
        ("description", description.to_owned()),
        ("address", config.reach(1).to_string()),
        ("broker", config.reach(2).to_string()),
        ("identity", identity.to_owned()),
        ("listing_key", listing_key.to_owned()),
        ("owner", owner.to_owned()),
        ("region", region.to_owned()),
    ];
    if let Some(website) = args.get("--website") {
        let plain = |c: char| c.is_ascii_alphanumeric() || "._~/+-:".contains(c);
        if !website.starts_with("https://") || website.len() > 200 || !website.chars().all(plain) {
            return Err("--website must be a plain https:// address.".into());
        }
        lines.push(("website", website.to_owned()));
    }
    lines.push(("terms", OPERATOR_TERMS.to_owned()));
    let mut lines: Vec<_> = lines.iter().map(|(key, value)| format!("  {}: {}", json!(key), json!(value))).collect();
    lines.push(format!("  \"rules\": {}", config.rules.listing(cheats_used)));
    Ok(format!("{{\n{}\n}}", lines.join(",\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(flags: &[&str]) -> Arguments {
        Arguments::parse(&flags.iter().map(|flag| (*flag).to_owned()).collect::<Vec<_>>(), super::super::REGISTRY_FLAGS).unwrap()
    }

    #[test]
    fn a_registry_entry_has_the_shared_shape_and_only_for_a_public_server() {
        let public = Config::parse("name = Housing Party\naccess = public\naddress = 8.8.4.4").unwrap();
        let flags = arguments(&["--owner", "some-body", "--region", "EU", "--description", "Come decorate", "--accept-terms"]);
        let text = entry(&public, &"ab".repeat(32), &"cd".repeat(32), false, &flags).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value, json!({
            "name": "Housing Party", "description": "Come decorate", "address": "8.8.4.4:20042",
            "broker": "8.8.4.4:20043", "identity": "ab".repeat(32), "listing_key": "cd".repeat(32),
            "owner": "some-body", "region": "EU", "terms": OPERATOR_TERMS,
            "rules": {"cheats": false, "cheats_used": false, "starting_coins": 0, "coin_rate": 100, "xp_rate": 100},
        }));
        assert!(entry(&Config::default(), "", "", false, &flags).is_err());
        for bad in [
            &["--owner", "some-body", "--region", "EU"][..],
            &["--region", "EU", "--accept-terms"],
            &["--owner", "some-body", "--accept-terms"],
            &["--owner", "-x", "--region", "EU", "--accept-terms"],
            &["--owner", "x", "--region", "Europe", "--accept-terms"],
            &["--owner", "x", "--region", "EU", "--description", "<b>", "--accept-terms"],
            &["--owner", "x", "--region", "EU", "--website", "http://example.org", "--accept-terms"],
        ] {
            assert!(entry(&public, "", "", false, &arguments(bad)).is_err(), "{bad:?}");
        }
        // Switched off again, the entry still says so.
        let marked: Value = serde_json::from_str(&entry(&public, "", "", true, &flags).unwrap()).unwrap();
        assert_eq!((&marked["rules"]["cheats"], &marked["rules"]["cheats_used"]), (&json!(false), &json!(true)));
    }
}
