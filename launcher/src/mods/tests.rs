use super::*;
use crate::assets::crc32;

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".test-data")
            .join(format!("mods-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("client/custom")).unwrap();
        fs::create_dir_all(root.join("mods")).unwrap();
        let names = ["Sun_Flare.dds", "bell.mp3", "ui.gfx", "banner.dds", "sign.png"];
        let rows: String = names.iter().map(|name| format!("{name}.z,1,2\r\n")).collect();
        fs::write(root.join("client").join(LIST), rows).unwrap();
        Self(root)
    }
    fn client(&self) -> PathBuf {
        self.0.join("client")
    }
    fn mods(&self) -> PathBuf {
        self.0.join("mods")
    }
    fn make(&self, id: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let folder = self.mods().join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(MANIFEST), manifest(id)).unwrap();
        for (name, bytes) in files {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        folder
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn manifest(id: &str) -> Vec<u8> {
    let id = id.trim_end_matches(".off");
    format!(r#"{{"format":1,"id":"{id}","name":"Mod {id}","version":"1.0"}}"#).into_bytes()
}

fn png(side: u32) -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(side, side, image::Rgba([10, 20, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let packed = miniz_oxide::deflate::compress_to_vec(bytes, 6);
        let mut head = vec![20, 0, 0, 0, 8, 0, 0, 0, 0, 0];
        head.extend(crc32(bytes).to_le_bytes());
        head.extend((packed.len() as u32).to_le_bytes());
        head.extend((bytes.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0, 0]);
        let from = (out.len() as u32).to_le_bytes();
        index.extend([&b"PK\x01\x02\x14\0"[..], &head, &[0; 10], &from, name.as_bytes()].concat());
        out.extend([&b"PK\x03\x04"[..], &head, name.as_bytes(), &packed].concat());
    }
    let (at, count) = ((out.len() as u32).to_le_bytes(), (files.len() as u16).to_le_bytes());
    let size = (index.len() as u32).to_le_bytes();
    out.extend(&index);
    out.extend([&b"PK\x05\x06\0\0\0\0"[..], &count, &count, &size, &at, &[0, 0]].concat());
    out
}

#[test]
fn a_png_becomes_a_whole_dds_with_its_smaller_copies() {
    let made = to_dds(picture(&png(8), Kind::Png).unwrap());
    assert_eq!(dds(&made), Some((8, 8)));
    assert_eq!(made.len(), 128 + 4 * (64 + 16 + 4 + 1));
    assert_eq!(made[128..132], [30, 20, 10, 255], "blue first");
    assert_eq!(dds(&made[..made.len() - 1]), None, "a cut file is refused");
    let mut huge = made.clone();
    huge[16..20].copy_from_slice(&1_000_000_u32.to_le_bytes());
    assert_eq!(dds(&huge), None);
    let mut cube = made;
    cube[112..116].copy_from_slice(&0x200_u32.to_le_bytes());
    assert_eq!(dds(&cube), None);
}

#[test]
fn mods_dress_the_client_and_leave_no_trace() {
    let scratch = Scratch::new("dress");
    let first = scratch.make("aaa", &[("client/sky/sun_flare.png", &png(4)), ("client/bell.mp3", b"ID3xx")]);
    let second = scratch.make(
        "bbb",
        &[("client/SUN_FLARE.png", &png(2)), ("client/sign.png", &png(2)), ("client/no-such.png", &png(2))],
    );
    let done = dress(&scratch.client(), &[first.clone(), second]).unwrap();
    assert_eq!(done.files, 3);
    assert_eq!(done.notes.len(), 2, "{:?}", done.notes);
    let put = |name: &str| fs::read(scratch.client().join(DRESSED).join(name));
    assert_eq!(dds(&put("Sun_Flare.dds").unwrap()), Some((2, 2)), "the later mod, in the game's spelling");
    assert!(put("sign.png").unwrap().starts_with(b"\x89PNG"), "a real .png stays one");
    assert!(put("bell.mp3").is_ok());
    // One mod fewer, then none: nothing stays behind.
    dress(&scratch.client(), &[first]).unwrap();
    assert!(put("sign.png").is_err());
    assert_eq!(dress(&scratch.client(), &[]).unwrap(), Dressed::default());
    assert!(!scratch.client().join(DRESSED).exists());
}

#[test]
fn only_pictures_and_sounds_get_in() {
    let scratch = Scratch::new("kinds");
    for (name, bytes) in [("client/ui.gfx", &b"CFX"[..]), ("client/run.exe", b"MZ"), ("client/script.lua", b"x")] {
        let folder = scratch.make("bad", &[(name, bytes)]);
        let done = dress(&scratch.client(), std::slice::from_ref(&folder)).unwrap();
        assert_eq!((done.files, done.notes.len()), (0, 1), "{name}");
        fs::remove_dir_all(folder).unwrap();
    }
    // A name that lies, and a file of our own that a mod may not hide.
    fs::write(scratch.client().join("custom/banner.dds"), "ours").unwrap();
    let folder = scratch.make("liar", &[("client/sun_flare.dds", b"MZ"), ("client/banner.png", &png(2))]);
    let done = dress(&scratch.client(), &[folder]).unwrap();
    assert_eq!((done.files, done.notes.len()), (0, 2), "{:?}", done.notes);
}

#[test]
fn the_list_shows_what_is_on_and_what_is_wrong() {
    let scratch = Scratch::new("list");
    scratch.make("looks", &[("client/bell.mp3", b"ID3xx")]);
    scratch.make("world", &[("server/stores.json", b"{}")]);
    scratch.make("resting.off", &[("server/stores.json", b"{}")]);
    fs::create_dir_all(scratch.mods().join("empty")).unwrap();
    let found = list(&scratch.mods());
    let shown: Vec<_> =
        found.iter().map(|f| (f.title.as_str(), f.on, f.looks, f.world, f.problem.is_some())).collect();
    assert_eq!(
        shown,
        [
            ("empty", true, 0, false, true),
            ("looks", true, 1, false, false),
            ("resting", false, 0, true, false),
            ("world", true, 0, true, false)
        ]
    );
    assert_eq!(world_folders(&scratch.mods()), [scratch.mods().join("world")]);
    turn(&found[2], true).unwrap();
    assert_eq!(world_folders(&scratch.mods()).len(), 2);
    assert_eq!(look_folders(&scratch.mods()), [scratch.mods().join("looks")]);
}

#[test]
fn a_zip_adds_one_mod_and_nothing_outside_it() {
    let scratch = Scratch::new("zip");
    let file = scratch.0.join("x.zip");
    let add = |files: &[(&str, &[u8])]| {
        fs::write(&file, zip(files)).unwrap();
        add_zip(&file, &scratch.mods())
    };
    let good = manifest("nice");
    let folder =
        [("nice-main/mod.json", &good[..]), ("nice-main/client/bell.mp3", b"ID3xx"), ("nice-main/README.md", b"hi")];
    assert_eq!(add(&folder).unwrap().id, "nice");
    assert!(scratch.mods().join("nice/client/bell.mp3").is_file());
    assert!(add(&[("mod.json", &good)]).unwrap_err().contains("already have"));
    let other = manifest("other");
    for bad in [
        "client/../../evil.mp3",
        "../evil.mp3",
        "client/run.exe",
        "C:/evil.mp3",
        "/evil.mp3",
        "client/con.mp3",
        "start.bat",
        "client\\..\\..\\evil.mp3",
    ] {
        assert!(add(&[("mod.json", &other), (bad, b"ID3xx")]).is_err(), "{bad}");
    }
    assert!(add(&[("client/bell.mp3", b"ID3xx")]).unwrap_err().contains("no mod.json"));
    assert_eq!(fs::read_dir(scratch.mods()).unwrap().count(), 1, "nothing half added");
    assert!(!scratch.0.join("evil.mp3").exists());
}

#[test]
fn damaged_zips_are_refused_without_a_panic() {
    let good = zip(&[("mod.json", &manifest("nice")), ("client/bell.mp3", &[7; 3_000])]);
    assert_eq!(unzip(&good).unwrap().len(), 2);
    let mut random = 0x9E37_79B9_7F4A_7C15_u64;
    for round in 0..20_000 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let mut bad = good.clone();
        let at = random as usize % bad.len();
        if round % 3 == 0 {
            bad.truncate(at);
        } else {
            bad[at] ^= (random >> 40) as u8 | 1;
        }
        let _ = unzip(&bad);
        let _ = dds(&bad);
    }
}

#[test]
fn a_server_offer_is_cleaned_and_checked() {
    let hash = "AB".repeat(32);
    let row = |id: &str, url: &str, size: u64| {
        format!(
            r#"{{"id":"{id}","name":"Sky\u001b","version":"1","sha256":"{hash}","size":{size},"url":"{url}"}}"#
        )
    };
    let offer = [
        row("sky", "https://example.com/a.zip", 9),
        row("sky", "https://example.com/b.zip", 9),
        row("plain-http", "http://example.com/a.zip", 9),
        row("big", "https://example.com/a.zip", 1 << 40),
        row("../up", "https://example.com/a.zip", 9),
    ];
    let packs = parse_offer(format!("[{}]", offer.join(",")).as_bytes()).unwrap();
    assert_eq!(packs.len(), 1);
    assert_eq!((packs[0].name.as_str(), packs[0].url.as_str()), ("Sky", "https://example.com/a.zip"));
    assert!(parse_offer(b"").unwrap().is_empty());
    assert!(parse_offer(b"nonsense").is_err());
}

#[test]
fn a_pack_with_anything_else_in_it_is_not_unpacked() {
    let scratch = Scratch::new("pack");
    let to = scratch.0.join("to");
    fs::create_dir_all(&to).unwrap();
    let files =
        |name: &str, bytes: &[u8]| vec![(MANIFEST.to_owned(), manifest("sky")), (name.to_owned(), bytes.to_vec())];
    unpack(&files("client/sky/bell.mp3", b"ID3xx"), &to).unwrap();
    for bad in ["server/stores.json", "client/ui.gfx", "client/../x.mp3", "x.mp3"] {
        assert!(unpack(&files(bad, b"ID3xx"), &to).is_err(), "{bad}");
    }
    assert!(unpack(&files("client/bell.mp3", b"MZ"), &to).is_err());
}

#[test]
fn the_games_pictures_come_out_as_png_and_go_back_in() {
    let ours = to_dds(picture(&png(8), Kind::Png).unwrap());
    let back = pictures::to_picture(&ours).unwrap();
    assert_eq!((back.dimensions(), back.get_pixel(7, 7).0), ((8, 8), [10, 20, 30, 255]));
    // A DXT5 block: pure red, half see-through; and the DXT1 kind of block with a hole in it.
    let block = |kind: &[u8; 4], body: &[u8]| {
        let mut out = ours[..128].to_vec();
        for (at, value) in [(12, 4_u32), (16, 4), (28, 1), (80, 4)] {
            out[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        out[84..88].copy_from_slice(kind);
        out.extend(body);
        out
    };
    let red = pictures::to_picture(&block(b"DXT5", &[128, 0, 0, 0, 0, 0, 0, 0, 0, 0xf8, 0, 0, 0, 0, 0, 0])).unwrap();
    assert_eq!(red.get_pixel(3, 3).0, [255, 0, 0, 128]);
    let hole = pictures::to_picture(&block(b"DXT1", &[0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff])).unwrap();
    assert_eq!(hole.get_pixel(0, 0).0, [0; 4]);
    // Out of a pack, by a part of the name.
    let scratch = Scratch::new("take-out");
    let mut pack = [&0_u32.to_be_bytes()[..], &1_u32.to_be_bytes(), &11_u32.to_be_bytes(), b"Sg_Leaf.dds"].concat();
    for value in [200, ours.len() as u32, 0] {
        pack.extend(value.to_be_bytes());
    }
    pack.resize(200, 0);
    let mut shiny = ours.clone();
    shiny[128..].iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 40);
    pack.extend(&shiny);
    fs::write(scratch.client().join("Assets_000.pack"), pack).unwrap();
    let to = scratch.0.join("out");
    assert_eq!(take_out(&scratch.client(), "leaf SG", &to).unwrap(), 1);
    assert!(to.join("sg_leaf.png").is_file());
    assert_eq!(take_out(&scratch.client(), "nothing", &to).unwrap(), 0);
    assert!(take_out(&scratch.client(), "a", &to).is_err());
    // A picture without a see-through part gets the game's shine; one that has its own keeps it.
    let originals = pictures::Originals::default();
    let mut plain = picture(&png(4), Kind::Png).unwrap();
    originals.lend_shine(&scratch.client(), "sg_LEAF.dds", &mut plain);
    assert_eq!(plain.get_pixel(2, 2).0, [10, 20, 30, 40]);
    plain.put_pixel(0, 0, image::Rgba([1, 2, 3, 4]));
    originals.lend_shine(&scratch.client(), "Sg_Leaf.dds", &mut plain);
    assert_eq!(plain.get_pixel(0, 0).0, [1, 2, 3, 4]);
}

/// `OSFR_CLIENT=<game folder> OSFR_SEARCH=sg_grass OSFR_OUT=<folder> cargo test -- --ignored real_pictures`
#[test]
#[ignore = "needs a real game folder"]
fn real_pictures_come_out_of_the_packs() {
    let var = |name| std::env::var(name).unwrap();
    println!("{:?}", take_out(Path::new(&var("OSFR_CLIENT")), &var("OSFR_SEARCH"), Path::new(&var("OSFR_OUT"))));
}
