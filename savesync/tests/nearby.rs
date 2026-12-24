//! Pairing over loopback; the phone is a second process.
mod common;
use common::*;
use savesync::{
    Choice, Done, Error, Plan, World, carry_out,
    nearby::{Event, Offer, is_nearby, join},
    plan,
};
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const LONG: Duration = Duration::from_secs(60);

fn offer(life: Duration) -> Offer {
    Offer::open(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], life).unwrap()
}

fn serve(offer: Offer, pc: &World) -> (Result<(), Error>, Vec<Event>) {
    let mut events = Vec::new();
    let done = offer.serve(pc, &AtomicBool::new(false), &mut |event| events.push(event), &mut |_| true);
    (done, events)
}

/// This test program again, as the phone (`the_phone_process` below).
fn phone(root: &Path, code: &str, choice: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_phone_process", "--ignored", "--nocapture"])
        .env("SAVESYNC_PHONE", root)
        .env("SAVESYNC_CODE", code)
        .env("SAVESYNC_CHOICE", choice)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

fn said(child: Child) -> String {
    let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    // The test runner may write its own words on the same line.
    out.lines().find_map(|line| line.split_once("PHONE ")).map(|(_, said)| said.trim().to_owned()).unwrap_or(out)
}

#[test]
#[ignore = "started by the other tests"]
fn the_phone_process() {
    let Some(root) = std::env::var_os("SAVESYNC_PHONE") else { return };
    let world = open(Path::new(&root), "Phone", 2);
    let run = || -> Result<String, Error> {
        let mut there = join(&std::env::var("SAVESYNC_CODE").unwrap(), "Phone")?;
        assert_eq!(there.device(), "PC");
        let seen = plan(&world, &mut there)?;
        let choice = match (std::env::var("SAVESYNC_CHOICE").unwrap().as_str(), &seen) {
            ("mine", _) => Some(Choice::Mine),
            ("theirs", Plan::Choose { theirs, .. }) => Some(Choice::Theirs(theirs[0].revision)),
            _ => None,
        };
        Ok(match carry_out(&world, &mut there, &seen, choice)? {
            Done::Nothing => "nothing".into(),
            Done::Sent => "sent".into(),
            Done::Received { untold: None, .. } => "received".into(),
            Done::Received { untold: Some(error), .. } => format!("received, but {error}"),
        })
    };
    println!("PHONE {}", run().unwrap_or_else(|error| format!("{error:?}")));
}

fn session(scratch: &Scratch, pc: &World, choice: &str) -> (String, Vec<Event>) {
    let offer = offer(LONG);
    let child = phone(&scratch.join("phone"), offer.code(), choice);
    let (done, events) = serve(offer, pc);
    done.unwrap();
    (said(child), events)
}

#[test]
fn two_processes_carry_a_world_there_and_back() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let (pc_root, phone_root) = (scratch.join("pc"), scratch.join("phone"));
    let (words, events) = session(&scratch, &pc, "");
    assert_eq!(words, "received");
    assert_eq!(events, [Event::Connected { device: "Phone".into() }, Event::Sent]);
    assert_eq!(coins(&phone_root), coins(&pc_root));
    assert_eq!(accounts(&phone_root).public_keys(1).unwrap(), [key(2)]);
    assert_eq!(session(&scratch, &pc, "").0, "nothing");

    play(&phone_root, 25);
    let (words, events) = session(&scratch, &pc, "");
    assert_eq!((words.as_str(), events.last()), ("sent", Some(&Event::Received)));
    assert_eq!(coins(&pc_root), coins(&phone_root));

    // Both played: nothing happens without a choice, and then the choice holds on both.
    for (choice, words) in [("mine", "sent"), ("theirs", "received")] {
        play(&pc_root, 3);
        play(&phone_root, 4);
        let (on_pc, on_phone) = (coins(&pc_root), coins(&phone_root));
        assert_eq!(session(&scratch, &pc, "").0, "NeedsChoice");
        assert_eq!((coins(&pc_root), coins(&phone_root)), (on_pc, on_phone));
        assert_eq!(session(&scratch, &pc, choice).0, words);
        let kept = if choice == "mine" { on_phone } else { on_pc };
        assert_eq!((coins(&pc_root), coins(&phone_root)), (kept, kept));
        assert_eq!(session(&scratch, &pc, "").0, "nothing");
    }
}

#[test]
fn a_code_works_once() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let offer = offer(LONG);
    let code = offer.code().to_owned();
    let child = phone(&scratch.join("phone"), &code, "");
    serve(offer, &pc).0.unwrap();
    assert_eq!(said(child), "received");
    assert_eq!(said(phone(&scratch.join("thief"), &code, "")), "OfferClosed");
    assert!(!scratch.join("thief/state").exists());
}

#[test]
fn a_wrong_secret_or_key_gets_nothing_and_the_right_phone_still_does() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let offer = offer(LONG);
    let code = offer.code().to_owned();
    let change = |part: usize| {
        let mut parts: Vec<String> = code.split('/').map(str::to_owned).collect();
        let other = if parts[part].starts_with('0') { "1" } else { "0" };
        parts[part].replace_range(..1, other);
        parts.join("/")
    };
    let wrong = [change(2), change(3)];
    // A phone tries for 20 seconds: both at once.
    let (thief, root) = (scratch.join("thief"), scratch.join("phone"));
    let phones = std::thread::spawn(move || {
        let refused = wrong.map(|code| phone(&thief, &code, "")).map(said);
        (refused, said(phone(&root, &code, "")))
    });
    let (done, events) = serve(offer, &pc);
    done.unwrap();
    let (refused, received) = phones.join().unwrap();
    assert_eq!(refused, ["OfferClosed", "OfferClosed"]);
    assert_eq!(received, "received");
    assert!(events.iter().filter(|event| **event == Event::Refused).count() >= 2);
}

#[test]
fn a_phone_that_is_turned_away_tries_again() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let offer = offer(LONG);
    // Hangs up on the first three, as the PC does when others crowd in, and then it is gone.
    let crowded = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let first = crowded.local_addr().unwrap();
    let turned_away = std::thread::spawn(move || (0..3).for_each(|_| drop(crowded.accept().unwrap())));
    let place = offer.code().split('/').nth(1).unwrap().to_owned();
    let code = offer.code().replace(&place, &first.to_string());
    let late = std::thread::spawn(move || matches!(join(&code, "Phone"), Err(Error::OfferClosed)));
    turned_away.join().unwrap();
    assert!(late.join().unwrap(), "it ends as soon as nobody listens");
    // One address that leads nowhere does not hide the other.
    let code = offer.code().replace(&place, &format!("{first}-{place}"));
    let phone = std::thread::spawn(move || join(&code, "Phone").map(drop));
    serve(offer, &pc).0.unwrap();
    phone.join().unwrap().unwrap();
}

/// `SAVESYNC_WAIT=290` seconds is a player who thinks for almost as long as they may.
#[test]
#[ignore = "slow; for sockets that wait and fill up"]
fn the_largest_world_and_a_player_who_thinks() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&pc.snapshot().unwrap().unwrap(), savesync::Replace::IfNewer).unwrap();
    // Digits of a simple generator: they do not get much smaller.
    let mut seed = 1u64;
    let mut digits = String::from("\"");
    while digits.len() < 31 << 20 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        digits.push_str(&format!("{seed:016x}"));
    }
    digits.push('"');
    std::fs::write(scratch.join("phone/state/large.json"), digits).unwrap();
    let wait = std::env::var("SAVESYNC_WAIT").map_or(0, |wait| wait.parse().unwrap());
    let offer = offer(LONG);
    let code = offer.code().to_owned();
    std::thread::scope(|threads| {
        threads.spawn(|| {
            let mut there = join(&code, "Phone").unwrap();
            let since = Instant::now();
            let seen = plan(&phone, &mut there).unwrap();
            assert!(matches!(carry_out(&phone, &mut there, &seen, None).unwrap(), Done::Sent));
            println!("sent in {:?}, {wait} s of it the question", since.elapsed());
            // And back, to a phone that has none.
            let new = open(&scratch.join("new"), "New phone", 3);
            let seen = plan(&new, &mut there).unwrap();
            let since = Instant::now();
            assert!(matches!(carry_out(&new, &mut there, &seen, None).unwrap(), Done::Received { .. }));
            println!("received in {:?}", since.elapsed());
        });
        let accept = &mut |_: &savesync::nearby::Incoming| {
            std::thread::sleep(Duration::from_secs(wait));
            true
        };
        offer.serve(&pc, &AtomicBool::new(false), &mut |_| (), accept).unwrap();
    });
}

#[test]
fn an_expired_or_stopped_offer_is_gone() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let short = offer(Duration::from_millis(200));
    let code = short.code().to_owned();
    assert!(matches!(serve(short, &pc).0, Err(Error::OfferClosed)));
    assert_eq!(said(phone(&scratch.join("phone"), &code, "")), "OfferClosed");
    assert!(matches!(offer(LONG).serve(&pc, &AtomicBool::new(true), &mut |_| (), &mut |_| true), Err(Error::Stopped)));
}

#[test]
fn noise_from_the_network_does_not_end_or_hold_an_offer() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let offer = offer(LONG);
    let code = offer.code().to_owned();
    let place = code.split('/').nth(1).unwrap().to_owned();
    let (root, thief) = (scratch.join("phone"), scratch.join("thief"));
    let others = std::thread::spawn(move || {
        TcpStream::connect(&place).unwrap().write_all(&[0xFF; 70_000]).ok();
        TcpStream::connect(&place).unwrap().write_all(b"GET / HTTP/1.1\r\n\r\n").ok();
        drop(TcpStream::connect(&place).unwrap());
        // Many that say nothing do not hold up the phone, more than are greeted at once.
        let _idle: Vec<_> = (0..40).map(|_| TcpStream::connect(&place).unwrap()).collect();
        assert_eq!(said(phone(&thief, &code.replace(&code[code.len() - 64..], &"0".repeat(64)), "")), "OfferClosed");
        // One that says nothing is dropped after a few seconds.
        let mut silent = TcpStream::connect(&place).unwrap();
        let since = Instant::now();
        assert_eq!(silent.read(&mut [0; 8]).unwrap_or(0), 0);
        assert!(since.elapsed() < Duration::from_secs(12));
        let _idle: Vec<_> = (0..5).map(|_| TcpStream::connect(&place).unwrap()).collect();
        said(phone(&root, &code, ""))
    });
    serve(offer, &pc).0.unwrap();
    assert_eq!(others.join().unwrap(), "received");
}

#[test]
fn a_code_leads_only_to_the_home_network() {
    for near in ["192.168.1.4", "10.0.0.2", "100.100.1.2", "127.0.0.1", "fd00::1"] {
        assert!(is_nearby(near.parse().unwrap()), "{near}");
    }
    for far in ["8.8.8.8", "100.200.1.1", "0.0.0.0", "2001:db8::1"] {
        assert!(!is_nearby(far.parse().unwrap()), "{far}");
    }
    let rest = format!("{}/{}", "AB".repeat(32), "CD".repeat(32));
    for bad in [
        String::new(),
        "https://example.com".into(),
        format!("FRW1/8.8.8.8:80/{rest}"),
        format!("FRW1/192.168.1.2:80-8.8.8.8:80/{rest}"),
        format!("FRW2/127.0.0.1:80/{rest}"),
        format!("FRW1/127.0.0.1:80/{}", "AB".repeat(32)),
        format!("FRW1/home:80/{rest}"),
    ] {
        assert!(matches!(join(&bad, "Phone"), Err(Error::BadCode)), "{bad}");
    }
    assert!(Offer::open(&["8.8.8.8".parse().unwrap()], LONG).is_err());
}
