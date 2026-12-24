//! What a phone does to a solo game, without a screen: play, get suspended, lose the sockets, get
//! killed, come back. `phone.sh` runs it on this Mac and in an iPhone simulator.
//!
//! `phone <fixture> <folder> play|away|lost|restarts|kill|check [x z]`: `fixture` as in `tests/solo.rs`,
//! `folder` keeps the save between runs. Every way ends with the line `RESULT ok` or a panic.
#[cfg(not(target_vendor = "apple"))]
fn main() {
    eprintln!("only for Apple systems");
}

#[cfg(target_vendor = "apple")]
fn main() {
    apple::main();
}

#[cfg(target_vendor = "apple")]
mod apple {
    use freerealms_net::*;
    use std::{
        path::PathBuf,
        time::{Duration, Instant, SystemTime},
    };

    unsafe extern "C" {
        /// In `libproc.h`; the `libc` crate has it for macOS only.
        fn proc_pid_rusage(pid: libc::c_int, flavor: libc::c_int, into: *mut u64) -> libc::c_int;
    }

    /// Memory as the system counts it against an app: now, and the most so far.
    fn memory() -> String {
        /// `rusage_info_v4` is 296 bytes; these are its fields' places in 8-byte words.
        const V4: libc::c_int = 4;
        const NOW: usize = 9;
        const MOST: usize = 30;
        let mut words = [0u64; 64];
        assert_eq!(unsafe { proc_pid_rusage(libc::getpid(), V4, words.as_mut_ptr()) }, 0);
        let mb = |at: usize| words[at] / 1_000_000;
        format!("{} MB, at most {} MB", mb(NOW), mb(MOST))
    }

    /// What iOS does to the sockets of a suspended app, by the same system call.
    fn lose_sockets() {
        const SHUTDOWN_SOCKETS: libc::c_int = 436;
        const ALL: libc::c_int = 2;
        #[allow(deprecated)]
        let done = unsafe { libc::syscall(SHUTDOWN_SOCKETS, libc::getpid(), ALL) };
        assert_eq!(done, 0, "pid_shutdown_sockets: {}", std::io::Error::last_os_error());
        println!("sockets taken");
    }

    /// Events for a while: the last own place, how many actors came, how many moved, and why it ended.
    #[derive(Default)]
    struct Seen {
        place: Option<[f32; 3]>,
        own: Option<Box<Actor>>,
        npcs: usize,
        moved: usize,
        animated: usize,
        chat: usize,
        ended: Option<Event>,
    }

    fn listen(client: &Client, seconds: f32) -> Seen {
        let (began, mut seen) = (Instant::now(), Seen::default());
        while began.elapsed().as_secs_f32() < seconds {
            match client.next_event(Duration::from_millis(20)) {
                Some(Event::SelfMoved { position, .. }) => seen.place = Some(position),
                Some(Event::Own(body)) => seen.own = Some(body),
                Some(Event::Added(actor)) if actor.kind == ActorKind::Npc => seen.npcs += 1,
                Some(Event::Moved { .. }) => seen.moved += 1,
                Some(Event::Animated { .. }) => seen.animated += 1,
                Some(Event::Chat { .. }) => seen.chat += 1,
                Some(end @ (Event::Expired | Event::Disconnected(_))) => {
                    seen.ended = Some(end);
                    break;
                }
                _ => {}
            }
        }
        seen
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (a[0] - b[0]).hypot(a[2] - b[2]) < 0.5
    }

    fn enter(solo: &Solo, config: &SoloConfig) -> (Client, [f32; 3]) {
        let began = Instant::now();
        let new = new_character(&config.client, StartingLook::HumanFemale, "Willow", "Tester").unwrap();
        let client = Client::connect(solo.realm(), Character::FirstOrNew(new)).unwrap();
        println!("in the world after {:?}", began.elapsed());
        let seen = listen(&client, 3.0);
        assert_eq!(seen.ended, None);
        let own = seen.own.expect("the player's own body");
        assert!(own.guid == client.guid() && own.model != 0 && !own.attachments.is_empty());
        println!(
            "own body: {:?} model {} head {} hair {} wears {:?}",
            own.name,
            own.model,
            own.head,
            own.hair,
            own.attachments.iter().map(|worn| &worn.model_name).collect::<Vec<_>>()
        );
        println!("{} NPCs, {} moves, {} animations", seen.npcs, seen.moved, seen.animated);
        assert!(seen.npcs > 10 && seen.animated > 0);
        (client, seen.place.expect("placed by the server"))
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [fixture, folder, way, rest @ ..] = &args[..] else {
            panic!("usage: phone <fixture> <folder> play|away|lost|restarts|kill|check [x z]");
        };
        let (fixture, folder) = (PathBuf::from(fixture), PathBuf::from(folder));
        let config = SoloConfig {
            content: fixture.join("content"),
            terrain: Some(fixture.join("terrain")),
            client: fixture.join("client"),
            state: folder.join("state"),
            device: folder.join("device"),
        };
        let began = Instant::now();
        let mut solo = Solo::start(&config).unwrap();
        println!("server ready after {:?}; {}", began.elapsed(), memory());
        let (mut client, start) = enter(&solo, &config);
        println!("playing: {}", memory());
        if way == "check" {
            let [x, z] = rest else { panic!("check needs x and z") };
            let left = [x.parse().unwrap(), 0.0, z.parse().unwrap()];
            println!("left {left:?}, back at {start:?}");
            assert!(near(left, start), "the save survived the kill");
        }

        let mut here = start;
        let (mut npcs, mut moved) = (0, 0);
        for _ in 0..300 {
            here[0] += 0.1;
            client.walk(here, std::f32::consts::FRAC_PI_2);
            let seen = listen(&client, 0.016);
            assert_eq!(seen.ended, None);
            (npcs, moved) = (npcs + seen.npcs, moved + seen.moved);
        }
        client.chat("hello from the phone");
        let heard = listen(&client, 1.5);
        assert!(heard.chat > 0, "the player's own line comes back");
        println!("walked 30 m: {npcs} more NPCs, {moved} moves; {}", memory());

        // `didEnterBackground`.
        let began = Instant::now();
        solo.save().unwrap();
        println!("saved in {:?}", began.elapsed());

        match way.as_str() {
            "kill" => {
                println!("KILLED AT {} {}", here[0], here[2]);
                unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            }
            "away" | "lost" => {
                if way == "lost" {
                    lose_sockets();
                }
                let slept = SystemTime::now();
                println!("SUSPENDED {}", std::process::id());
                unsafe { libc::kill(libc::getpid(), libc::SIGSTOP) };
                // A stop signal takes effect a moment later.
                std::thread::sleep(Duration::from_millis(50));
                println!("continued after {:?}", slept.elapsed().unwrap());
                let seen = listen(&client, 5.0);
                // The two notice lost sockets each on their own.
                let noticing = Instant::now();
                while way == "lost" && solo.running() && noticing.elapsed().as_secs() < 5 {
                    std::thread::sleep(Duration::from_millis(5));
                }
                println!("server looked at for {:?} more", noticing.elapsed());
                println!("client: {:?}; server running: {}", seen.ended, solo.running());
                if way == "lost" {
                    assert!(seen.ended.is_some(), "the client noticed");
                    assert!(!solo.running(), "the server noticed");
                } else {
                    // Client and server woke together: the session is over, or it goes on.
                    assert!(matches!(seen.ended, None | Some(Event::Expired)));
                }
                drop(client);
                if !solo.running() {
                    solo.stop().unwrap();
                    let began = Instant::now();
                    solo = Solo::start(&config).unwrap();
                    println!("server again after {:?}", began.elapsed());
                }
                let back;
                (client, back) = enter(&solo, &config);
                println!("left {here:?}, back at {back:?}; {}", memory());
                assert!(near(here, back));
            }
            "restarts" => {
                client.leave();
                for _ in 0..6 {
                    solo.stop().unwrap();
                    print!("stopped: {}; ", memory());
                    solo = Solo::start(&config).unwrap();
                    drop(Client::connect(solo.realm(), Character::First).unwrap());
                    println!("played again: {}", memory());
                }
                client = Client::connect(solo.realm(), Character::First).unwrap();
            }
            _ => {}
        }
        client.leave();
        let began = Instant::now();
        solo.stop().unwrap();
        println!("stopped in {:?}; {}", began.elapsed(), memory());
        println!("RESULT ok");
    }
}
