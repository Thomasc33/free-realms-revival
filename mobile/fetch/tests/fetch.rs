//! The download against a small server on this machine, honest and not.
#![cfg(target_vendor = "apple")]
use ed25519_dalek::{Signer, SigningKey};
use fr_fetch::{Fetcher, Phase, Plan, Problem, Sources, Status};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mood {
    Honest,
    /// Breaks off after half of every body, once per file.
    Drops,
    /// One wrong byte.
    Damages,
    /// One byte too many, and it says so.
    TooLong,
    /// Zeros without end, and no length.
    Endless,
    /// Headers without end, which the system would keep.
    EndlessHead,
    /// Leads to the same file at another address.
    Redirects,
    /// A part that does not start where it was asked to.
    WrongRange,
    /// Sends the long file from its start each time, and breaks off after half of it.
    StartsOver,
    /// Says of every body that it is packed, which the system would like to undo.
    SaysPacked,
    /// Takes the question and says nothing.
    Silent,
}

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

struct Host {
    address: String,
    files: Files,
    mood: Arc<Mutex<Mood>>,
    /// The paths that were asked for, each with the place to start.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Host {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Self {
            address: format!("http://{}", listener.local_addr().unwrap()),
            files: Arc::default(),
            mood: Arc::new(Mutex::new(Mood::Honest)),
            asked: Arc::default(),
        };
        let (files, mood, asked) = (host.files.clone(), host.mood.clone(), host.asked.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (files, mood, asked) = (files.clone(), mood.clone(), asked.clone());
                std::thread::spawn(move || answer(stream, &files, &mood, &asked));
            }
        });
        host
    }

    fn set(&self, mood: Mood) {
        *self.mood.lock().unwrap() = mood;
        self.asked.lock().unwrap().clear();
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

fn answer(mut out: TcpStream, files: &Files, mood: &Mutex<Mood>, asked: &Mutex<Vec<String>>) -> Option<()> {
    let mut lines = BufReader::new(out.try_clone().ok()?).lines();
    let path = lines.next()?.ok()?.split(' ').nth(1)?.to_owned();
    let mut from = 0;
    for line in lines.map_while(Result::ok).take_while(|line| !line.is_empty()) {
        if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
            from = range.trim_end_matches('-').parse().ok()?;
        }
    }
    let mood = *mood.lock().unwrap();
    if mood == Mood::StartsOver {
        from = 0;
    }
    let again = {
        let mut asked = asked.lock().unwrap();
        let again = asked.iter().any(|line| line.split(' ').next() == Some(&path));
        asked.push(format!("{path} {from}"));
        again
    };
    let body = files.lock().unwrap().get(path.trim_start_matches("/elsewhere")).cloned();
    let Some(mut body) = body else {
        return write!(out, "HTTP/1.1 404 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok();
    };
    if mood == Mood::Silent {
        std::thread::sleep(Duration::from_secs(30));
        return None;
    }
    if mood == Mood::Redirects && !path.starts_with("/elsewhere") {
        let head = "HTTP/1.1 302 There\r\nContent-Length: 0\r\nConnection: close\r\n";
        return write!(out, "{head}Location: /elsewhere{path}\r\n\r\n").ok();
    }
    if mood == Mood::Endless {
        write!(out, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").ok()?;
        while out.write_all(&[0; 4096]).is_ok() {}
        return None;
    }
    if mood == Mood::EndlessHead {
        write!(out, "HTTP/1.1 200 OK\r\n").ok()?;
        while (0..).all(|n| write!(out, "X-{n}: {:4000}\r\n", 0).is_ok()) {}
        return None;
    }
    let whole = body.len();
    let start = from - usize::from(mood == Mood::WrongRange && from > 0);
    body.drain(..start);
    match mood {
        Mood::Damages => {
            let middle = body.len() / 2;
            body[middle] ^= 1;
        }
        Mood::TooLong => body.push(0),
        _ => {}
    }
    match from {
        0 => write!(out, "HTTP/1.1 200 OK\r\n").ok()?,
        _ => write!(out, "HTTP/1.1 206 Part\r\nContent-Range: bytes {start}-{}/{whole}\r\n", whole - 1).ok()?,
    }
    if mood == Mood::SaysPacked {
        write!(out, "Content-Encoding: deflate\r\n").ok()?;
    }
    write!(out, "Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).ok()?;
    let breaks = mood == Mood::Drops && !again || mood == Mood::StartsOver && whole == 300_000;
    let sent = if breaks { body.len() / 2 } else { body.len() };
    out.write_all(&body[..sent]).ok()
}

/// A game of two client files in two chunks, with a stretch nobody needs, and two server files.
struct Game {
    host: Host,
    root: PathBuf,
    key: SigningKey,
}

impl Game {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("fr-fetch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        Self { host: Host::new(), root, key: SigningKey::from_bytes(&[7; 32]) }
    }

    /// Put a version on the host. `sky` is all that differs between versions; `more` goes to the
    /// end of the release's list.
    fn version(&self, tag: &str, sky: &[u8], more: &str) -> Sources {
        let pack: Vec<u8> = (0..200_000u32).flat_map(|n| (n / 7).to_le_bytes()).collect();
        let second = [&b"unwanted"[..], sky].concat();
        let (a, b) = (b"{\"a\":1}".to_vec(), vec![5; 300_000]);
        let mut files = self.host.files.lock().unwrap();
        let mut chunk = |raw: &[u8], zlib: bool| {
            let body = if zlib { miniz_oxide::deflate::compress_to_vec_zlib(raw, 6) } else { raw.to_vec() };
            let kind = if zlib { "zlib" } else { "raw" };
            let line = format!("{} {} {kind} {} {}", body.len(), raw.len(), sha(&body), sha(raw));
            files.insert(format!("/chunks/{}", sha(&body)), body);
            line
        };
        let plan = format!(
            "index x\nrelease {tag} 0\nserver 7 {5} content/a.json\nserver 300000 {6} terrain/zone_0.obs\nfile 900000 Assets_000.pack\nfile {0} Resources/SKY/a.xml\n\
             chunk {1}\npart 0 100000 0 800000 {2}\nchunk {3}\npart 1 0 8 {0} {4}\n",
            sky.len(),
            chunk(&pack, true),
            sha(&pack),
            chunk(&second, false),
            sha(sky),
            sha(&a),
            sha(&b)
        );
        let entry = |path: &str, bytes: &[u8]| {
            let (size, sha) = (bytes.len(), sha(bytes));
            format!(r#"{{"path":"{path}","size":{size},"sha256":"{sha}","asset":"{}"}}"#, &sha[..12])
        };
        let (first, second) = (entry("content/a.json", &a), entry("terrain/zone_0.obs", &b));
        let list = format!(r#"{{"version":1,"tag":"{tag}","files":[{first},{second}{more}]}}"#);
        let at = format!("/releases/{tag}");
        let signature = self.key.sign(list.as_bytes()).to_bytes().to_vec();
        files.insert(format!("{at}/server-manifest.json.sig"), signature);
        files.insert(format!("{at}/server-manifest.json"), list.into_bytes());
        for bytes in [a, b] {
            files.insert(format!("{at}/{}", &sha(&bytes)[..12]), bytes);
        }
        Sources {
            plan: Plan::parse(&plan).unwrap(),
            client: format!("{}/chunks", self.host.address),
            releases: format!("{}/releases", self.host.address),
            upstream: format!("{}/upstream", self.host.address),
            key: self.key.verifying_key().to_bytes(),
            free: None,
            clones: true,
        }
    }

    fn run(&self, sources: &Sources) -> (Fetcher, Status) {
        fs::create_dir_all(&self.root).unwrap();
        let mut fetcher = Fetcher::with(&self.root, sources.clone()).unwrap();
        fetcher.start(false, false);
        fetcher.wait();
        let status = fetcher.status();
        (fetcher, status)
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read(folder: &Path, path: &str) -> Vec<u8> {
    fs::read(folder.join(path)).unwrap()
}

#[test]
fn an_interrupted_download_goes_on_and_an_update_fetches_only_what_changed() {
    let game = Game::new("resume");
    let first = game.version("v1.0.0", b"<blue/>", "");
    // Every transfer breaks once. Of the long file the first half is not asked for again.
    game.host.set(Mood::Drops);
    let (fetcher, status) = game.run(&first);
    assert_eq!((status.phase, status.problem), (Phase::Ready, Problem::None));
    let asked = game.host.asked();
    assert!(asked.iter().any(|line| line.ends_with(" 150000")), "it did not go on in the middle: {asked:?}");
    let old = fetcher.folder().unwrap();
    assert_eq!(read(&old, "client/Resources/SKY/a.xml"), b"<blue/>");
    let pack = read(&old, "client/Assets_000.pack");
    assert_eq!(pack.len(), 900_000);
    assert!(pack[..100_000].iter().all(|b| *b == 0), "what nobody needs stays empty");
    drop(fetcher);

    // Something that is not a version of ours.
    let save = game.root.join("solo");
    fs::create_dir_all(&save).unwrap();
    fs::write(save.join("character.json"), "mine").unwrap();

    // The next version cannot be had at first: the old one stays whole and playable.
    let second = game.version("v1.1.0", b"<green/>", "");
    let ahead = Fetcher::with(&game.root, second.clone()).unwrap().status().total;
    assert_eq!(ahead, second.plan.chunks[1].wire, "what is offered is what will be fetched");
    game.host.set(Mood::Damages);
    let (fetcher, status) = game.run(&second);
    assert_eq!(status.phase, Phase::Failed);
    assert_eq!((fetcher.folder(), fetcher.older()), (None, Some(old.clone())));
    drop(fetcher);
    game.host.set(Mood::Honest);
    let (fetcher, status) = game.run(&second);
    assert_eq!(status.phase, Phase::Ready);
    let mut asked = game.host.asked();
    asked.retain(|line| !line.contains("server-manifest"));
    assert_eq!(asked.len(), 1, "only the sky is new: {asked:?}");
    let new = fetcher.folder().unwrap();
    assert_eq!(read(&new, "client/Resources/SKY/a.xml"), b"<green/>");
    assert_eq!(read(&new, "client/Assets_000.pack"), pack);
    assert_eq!(read(&old, "client/Resources/SKY/a.xml"), b"<blue/>", "the old version is not written to");
    fetcher.tidy();
    assert!(!old.exists() && new.exists());
    assert_eq!(read(&save, "character.json"), b"mine");
}

/// A pause while files are read leaves the amount to download, not the amount that was read.
#[test]
fn a_pause_during_the_check_counts_the_download() {
    let game = Game::new("pause");
    let sources = game.version("v1.0.0", b"<blue/>", "");
    let wire = 300_007 + sources.plan.chunks.iter().map(|chunk| chunk.wire).sum::<u64>();
    let (mut fetcher, _) = game.run(&sources);
    for _ in 0..20 {
        fetcher.start(false, true);
        // Until it says how much it reads, which is more than what came packed.
        while fetcher.status().total <= wire && fetcher.status().phase != Phase::Ready {}
        fetcher.pause();
        fetcher.wait();
        let now = fetcher.status();
        assert!(now.phase == Phase::Ready || now.total <= wire, "{now:?}");
    }
}

/// Such a file passed the check, which reads only what belongs into it, and was not playable all the same: the
/// download said it was ready, for ever.
#[test]
fn a_file_that_grew_is_cut_and_the_download_ends() {
    let game = Game::new("grown");
    let sources = game.version("v1.0.0", b"<blue/>", "");
    let (fetcher, _) = game.run(&sources);
    let folder = fetcher.folder().unwrap();
    drop(fetcher);
    let sky = folder.join("client/Resources/SKY/a.xml");
    game.host.asked();
    // Everything is there and only "complete" is not, as after an end in the middle of the check; then the same with it.
    for finished in [false, true] {
        fs::write(&sky, "<blue/> and more").unwrap();
        if !finished {
            fs::remove_file(folder.join("complete")).unwrap();
        }
        let (fetcher, status) = game.run(&sources);
        assert_eq!((status.phase, status.problem), (Phase::Ready, Problem::None));
        assert_eq!(fetcher.folder(), Some(folder.clone()));
        assert_eq!(fs::read(&sky).unwrap(), b"<blue/>");
    }
    assert_eq!(game.host.asked(), Vec::<String>::new(), "nothing is fetched again");
}

/// Where a copy costs its size, as on Android: files move to the new version, and all of them can go back.
#[test]
fn an_update_moves_what_stays_and_can_be_given_up() {
    let game = Game::new("move");
    let costly = |tag: &str, sky: &[u8]| Sources { clones: false, ..game.version(tag, sky, "") };
    let (fetcher, status) = game.run(&costly("v1.0.0", b"<blue/>"));
    assert_eq!(status.phase, Phase::Ready);
    let old = fetcher.folder().unwrap();
    drop(fetcher);
    let all = ["client/Assets_000.pack", "client/Resources/SKY/a.xml", "server/content/a.json", "server/terrain/zone_0.obs"];
    let before = all.map(|path| read(&old, path));
    let versions = || fs::read_dir(&game.root).unwrap().flatten().filter(|entry| entry.path().is_dir()).count();

    // The sky alone needs room. Without it nothing is touched, and the amount is named.
    let mut second = costly("v1.0.1", b"<green/>");
    second.free = Some((300 << 20) + 7);
    let (fetcher, status) = game.run(&second);
    assert_eq!((status.phase, status.problem, status.need), (Phase::Failed, Problem::NoSpace, 1));
    assert_eq!((fetcher.older(), fetcher.older_plays(), versions()), (Some(old.clone()), true, 1));
    assert_eq!(all.map(|path| read(&old, path)), before);
    drop(fetcher);

    // With just enough the pack moves, and the update stops where the sky should come.
    second.free = Some((300 << 20) + 8);
    game.host.set(Mood::Damages);
    let (mut fetcher, status) = game.run(&second);
    assert_eq!((status.phase, status.problem), (Phase::Failed, Problem::Damaged));
    assert!(!old.join(all[0]).exists());
    assert_eq!((fetcher.folder(), fetcher.older()), (None, Some(old.clone())));
    assert_eq!(fetcher.go_back(), Some(old.clone()));
    assert_eq!(all.map(|path| read(&old, path)), before);
    drop(fetcher);

    // The app is ended while files move: some are here, some there, and nothing else is noted yet.
    let new = fs::read_dir(&game.root).unwrap().flatten().map(|entry| entry.path()).find(|path| path.is_dir() && *path != old).unwrap();
    let id = old.file_name().unwrap().to_str().unwrap();
    fs::write(new.join("taken"), format!("{id} {}\n{id} {}\n{id} {}\n", all[0], all[2], all[3])).unwrap();
    fs::rename(old.join(all[3]), new.join(all[3])).unwrap();
    assert_eq!(Fetcher::with(&game.root, second.clone()).unwrap().go_back(), Some(old.clone()));
    assert_eq!(all.map(|path| read(&old, path)), before);
    fs::write(new.join("taken"), format!("{id} {}\n{id} {}\n{id} {}\n", all[0], all[2], all[3])).unwrap();
    fs::rename(old.join(all[0]), new.join(all[0])).unwrap();

    // The update goes on from there. Files of another minor release could spoil the world, so they do not play.
    game.host.set(Mood::Honest);
    let (mut fetcher, status) = game.run(&second);
    assert_eq!((status.phase, versions()), (Phase::Ready, 2));
    fetcher.tidy();
    let new = fetcher.folder().unwrap();
    assert_eq!((versions(), read(&new, all[0]) == before[0], read(&new, all[1])), (1, true, b"<green/>".to_vec()));
    assert!(!new.join("taken").exists() && fetcher.go_back().is_none());
    drop(fetcher);
    let mut fetcher = Fetcher::with(&game.root, costly("v1.1.0", b"<red/>")).unwrap();
    assert_eq!((fetcher.older(), fetcher.older_plays(), fetcher.go_back()), (Some(new), false, None));
}

/// A copy that lacks a file, or has the start of one, gets those and keeps everything else as the player has it.
#[test]
fn a_players_own_folder_gets_only_what_it_lacks() {
    let game = Game::new("own");
    let sources = game.version("v1.0.0", b"<blue/>", "");
    let (fetcher, _) = game.run(&sources);
    let whole = fetcher.folder().unwrap();
    let pack = read(&whole, "client/Assets_000.pack");
    drop(fetcher);
    let own = game.root.join("own");
    let put = |path: &str, bytes: &[u8]| {
        fs::create_dir_all(own.join(path).parent().unwrap()).unwrap();
        fs::write(own.join(path), bytes).unwrap();
    };
    let mut fetcher = Fetcher::with(&game.root, sources.clone()).unwrap();
    assert_eq!(fetcher.lacks(&own), None, "no game folder");
    put("client/Assets_000.pack", &pack[..500_000]);
    put("client/Resources/SKY/a.xml", b"mine");
    put("server/content/a.json", b"{\"a\":1}");
    let lacks = fetcher.lacks(&own).unwrap();
    assert_eq!(lacks, "2 files are missing: client/Assets_000.pack, server/terrain/zone_0.obs.");

    fetcher.bring(Some(&own));
    let status = fetcher.status();
    assert_eq!((status.phase, status.disk), (Phase::Idle, 1_200_000));
    assert!((300_000..400_000).contains(&status.total), "the packed chunk and the long file: {}", status.total);
    game.host.set(Mood::Damages);
    fetcher.start(false, false);
    fetcher.wait();
    assert_eq!(fetcher.status().problem, Problem::Damaged);
    assert_eq!(read(&own, "client/Assets_000.pack").len(), 500_000, "a file changes only when it is whole");
    game.host.set(Mood::Honest);
    fetcher.start(false, false);
    fetcher.wait();
    assert_eq!(fetcher.status().phase, Phase::Ready);
    assert_eq!(game.host.asked().len(), 2);
    assert_eq!((fetcher.lacks(&own), read(&own, "client/Assets_000.pack") == pack), (None, true));
    assert_eq!(read(&own, "server/terrain/zone_0.obs"), vec![5; 300_000]);
    assert_eq!((read(&own, "client/Resources/SKY/a.xml"), read(&own, "server/content/a.json")), (b"mine".to_vec(), b"{\"a\":1}".to_vec()));
    assert!(!own.join("client/Assets_000.pack.part").exists());
    // The app's own copy is another matter.
    fetcher.bring(None);
    assert_eq!((fetcher.status().phase, fetcher.folder()), (Phase::Ready, Some(whole)));
}

/// As a copied 0.5.x game is for an app of 0.6.0: a new file is not there, and one that both have is another. A
/// single new file would make the server refuse the old ones.
#[test]
fn a_copied_folder_of_another_release_is_left_alone() {
    let game = Game::new("foreign");
    let mut fetcher = Fetcher::with(&game.root, game.version("v1.0.0", b"<blue/>", "")).unwrap();
    let own = game.root.join("own");
    fs::create_dir_all(own.join("client")).unwrap();
    fs::create_dir_all(own.join("server/content")).unwrap();
    assert!(fetcher.lacks(&own).is_some() && !fetcher.foreign(&own), "what is not there is of no release");
    // Another size, and then the same size: each a file that only the hash tells.
    for old in [&b"{}"[..], b"{\"a\":0}"] {
        fs::write(own.join("server/content/a.json"), old).unwrap();
        assert!(fetcher.foreign(&own));
        fetcher.bring(Some(&own));
        fetcher.start(false, false);
        fetcher.wait();
        assert_eq!(fetcher.status().phase, Phase::Ready);
        assert!(fetcher.folder().is_some_and(|ours| ours != own), "the app has its own copy now");
        assert_eq!(read(&own, "server/content/a.json"), old);
        assert!(!own.join("server/terrain").exists() && fs::read_dir(own.join("client")).unwrap().next().is_none());
    }
    // Put right by the player: it is looked at again.
    fs::write(own.join("server/content/a.json"), b"{\"a\":1}").unwrap();
    assert!(!fetcher.foreign(&own));
    // Nothing is missing, and one file of the same size is another.
    let whole = game.root.join("whole");
    assert!(std::process::Command::new("cp").arg("-R").args([&fetcher.folder().unwrap(), &whole]).status().unwrap().success());
    assert!(!fetcher.foreign(&whole));
    fs::write(whole.join("server/content/a.json"), b"{\"a\":0}").unwrap();
    assert!(fetcher.lacks(&whole).is_none() && fetcher.foreign(&whole));
}

#[test]
fn a_hostile_host_gets_nothing_in() {
    let game = Game::new("hostile");
    let sources = game.version("v1.0.0", b"<blue/>", "");
    // With the list in place, every lie is about a file.
    fs::create_dir_all(&game.root).unwrap();
    for (name, kept) in [("server-manifest.json", "v1.0.0.json"), ("server-manifest.json.sig", "v1.0.0.sig")] {
        let list = game.host.files.lock().unwrap()[&format!("/releases/v1.0.0/{name}")].clone();
        fs::write(game.root.join(kept), list).unwrap();
    }
    for mood in [Mood::Damages, Mood::TooLong, Mood::Endless, Mood::EndlessHead] {
        game.host.set(mood);
        let (fetcher, status) = game.run(&sources);
        assert_eq!((status.phase, status.problem), (Phase::Failed, Problem::Damaged), "{mood:?}");
        assert_eq!(fetcher.folder(), None);
        assert!(game.host.asked().len() <= 9, "three tries for each of three files at once");
    }
    // Another address is never visited; pausing ends the tries.
    game.host.set(Mood::Redirects);
    let mut fetcher = Fetcher::with(&game.root, sources.clone()).unwrap();
    fetcher.start(false, false);
    std::thread::sleep(Duration::from_secs(2));
    fetcher.pause();
    fetcher.wait();
    assert_eq!(fetcher.status().phase, Phase::Idle);
    let asked = game.host.asked();
    assert!(!asked.is_empty() && asked.iter().all(|line| !line.starts_with("/elsewhere")), "{asked:?}");
    drop(fetcher);
    // A wrong part of a file that was begun.
    let mut folders = fs::read_dir(&game.root).unwrap().flatten().map(|entry| entry.path());
    let version = folders.find(|path| path.is_dir()).unwrap();
    fs::write(version.join("server/terrain/zone_0.obs.part"), vec![5; 1000]).unwrap();
    game.host.set(Mood::WrongRange);
    let (fetcher, status) = game.run(&sources);
    assert_eq!((status.phase, status.problem), (Phase::Failed, Problem::Damaged));
    drop(fetcher);
    game.host.set(Mood::Honest);
    let (fetcher, status) = game.run(&sources);
    assert_eq!(status.phase, Phase::Ready);
    // A file that lost its end afterwards is not played, and comes again alone.
    let folder = fetcher.folder().unwrap();
    fs::write(folder.join("server/content/a.json"), "{}").unwrap();
    assert_eq!(fetcher.folder(), None);
    drop(fetcher);
    game.host.set(Mood::Honest);
    let (fetcher, status) = game.run(&sources);
    assert_eq!((status.phase, game.host.asked().len()), (Phase::Ready, 1));
    assert_eq!(fetcher.folder(), Some(folder));
}

/// The same first half over and over is no progress, however many bytes it is.
#[test]
fn a_host_that_always_starts_over_is_given_up() {
    let game = Game::new("again");
    let sources = game.version("v1.0.0", b"<blue/>", "");
    game.host.set(Mood::StartsOver);
    fs::create_dir_all(&game.root).unwrap();
    let mut fetcher = Fetcher::with(&game.root, sources).unwrap();
    fetcher.start(false, false);
    std::thread::sleep(Duration::from_secs(10));
    let status = fetcher.status();
    assert_eq!((status.phase, status.problem), (Phase::Waiting, Problem::Host));
    fetcher.pause();
    fetcher.wait();
    let mut asked = game.host.asked();
    asked.retain(|line| !line.contains("chunks") && !line.contains("server-manifest"));
    // One for the short file. The pauses for the long one grow: 1, 2, 2, 4 seconds.
    assert!((4..=7).contains(&asked.len()), "{asked:?}");
}

/// A packed answer could fill the memory, so nothing may unpack one behind our back.
#[test]
fn an_answer_is_never_unpacked() {
    let game = Game::new("packed");
    let sources = game.version("v1.0.0", b"<blue/>", "");
    game.host.set(Mood::SaysPacked);
    let (_, status) = game.run(&sources);
    assert_eq!((status.phase, status.problem), (Phase::Ready, Problem::None));
}

#[test]
fn only_a_signed_list_with_safe_paths_counts() {
    let game = Game::new("list");
    let bad =
        ["content/../../x", "/etc/x", "content/.hidden", "state/x", "content/A.json", "content/a.json/x", "content/x\\\\y"];
    for (n, path) in bad.iter().enumerate() {
        let more = format!(r#",{{"path":"{path}","size":1,"sha256":"{}","asset":"x"}}"#, "0".repeat(64));
        let sources = game.version(&format!("v1.0.{n}"), b"<blue/>", &more);
        let (_, status) = game.run(&sources);
        assert_eq!((status.phase, status.problem), (Phase::Failed, Problem::Release), "{path}");
    }
    let sources = game.version("v2.0.0", b"<blue/>", "");
    let stranger = SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes();
    assert_eq!(game.run(&Sources { key: stranger, ..sources.clone() }).1.problem, Problem::Release);
    // An older release, validly signed, at the new one's address.
    game.version("v1.9.0", b"<blue/>", "");
    {
        let mut files = game.host.files.lock().unwrap();
        for name in ["server-manifest.json", "server-manifest.json.sig"] {
            let older = files[&format!("/releases/v1.9.0/{name}")].clone();
            files.insert(format!("/releases/v2.0.0/{name}"), older);
        }
    }
    assert_eq!(game.run(&sources).1.problem, Problem::Release);
    let left: Vec<_> = fs::read_dir(&game.root).unwrap().flatten().map(|entry| entry.file_name()).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// Installs from before the key was fetched keep their folder, and the program never reaches the disk.
#[test]
fn the_program_with_the_login_key_is_no_part_of_the_files() {
    let game = Game::new("program");
    let sources = game.version("v1.0.0", b"<blue/>", "");
    let (fetcher, _) = game.run(&sources);
    let text = include_str!("../client.plan");
    let on_disk = |line: &&str| !line.starts_with("program ") && !line.starts_with("server ");
    let without: String = text.split_inclusive('\n').filter(on_disk).collect();
    let plan = Plan::own();
    assert_eq!(plan.id, sha(without.as_bytes()));
    assert_eq!(plan.server.iter().map(|file| file.size).sum::<u64>(), plan.release_bytes);
    drop(fetcher);

    let program = b"code and a key".repeat(1000);
    let hash = sha(&program);
    let chunk = format!("{0} {0} raw {hash} {hash}", program.len());
    fs::write(game.root.join("plan"), format!("release v1.0.0 0\nprogram {chunk}\nchunk {chunk}\n")).unwrap();
    let lines = format!("host {}\nplan {}\n", game.host.address, game.root.join("plan").display());
    fs::write(game.root.join("test-sources"), lines).unwrap();
    game.host.files.lock().unwrap().insert(format!("/chunks/{hash}"), program.clone());
    let there = |folder: &Path| fs::read_dir(folder).unwrap().count();
    let before = there(&game.root);
    game.host.set(Mood::Damages);
    let stop = AtomicBool::new(false);
    assert_eq!(fr_fetch::program(&game.root, &stop), None);
    game.host.set(Mood::Honest);
    assert_eq!((fr_fetch::program(&game.root, &stop), there(&game.root)), (Some(program), before));
    // The player goes back while the host is silent.
    game.host.set(Mood::Silent);
    std::thread::scope(|scope| {
        let fetch = scope.spawn(|| fr_fetch::program(&game.root, &stop));
        while game.host.asked().is_empty() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let left = Instant::now();
        stop.store(true, Relaxed);
        assert_eq!(fetch.join().unwrap(), None);
        assert!(left.elapsed() < Duration::from_secs(5), "{:?}", left.elapsed());
    });
    assert!(game.host.asked().is_empty(), "asked again after the stop");
}

/// The app's own copies of what the launcher trusts.
#[test]
fn the_sources_are_the_launchers() {
    let sources = Sources::default();
    let launcher = |file: &str| fs::read_to_string(Path::new("../../launcher/src").join(file)).unwrap();
    let index = include_str!("../client.plan").lines().next().unwrap().strip_prefix("index ").unwrap();
    let r2 = launcher("patch/r2.rs");
    assert!(r2.contains(index) && r2.contains(sources.client.strip_suffix("/chunks").unwrap()));
    let release = launcher("release.rs");
    for base in [&sources.releases, &sources.upstream] {
        let repository = base.strip_prefix("https://github.com/").unwrap().strip_suffix("/releases/download").unwrap();
        assert!(release.contains(&format!("\"{repository}\"")), "{repository}");
    }
}
