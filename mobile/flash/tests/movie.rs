//! A movie made here, in the shape of the client's own: a compressed `.gfx` with its picture in a
//! DDS file, a function the game calls, a command back, and an import that is in no pack.
use fr_flash::{Bridge, Files, Movie, Sources, Stage, Stopped, Touch, Value, to_swf};
use ruffle_core::swf::{
    SwfStr,
    avm1::{
        types::{Action, DefineFunction, GetUrl2, Jump, SendVarsMethod, Value as Push},
        write::Writer,
    },
};
use std::rc::Rc;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn text(s: &str) -> Push<'_> {
    Push::Str(SwfStr::from_utf8_str(s))
}

fn tag(code: u16, data: &[u8]) -> Vec<u8> {
    let mut out = (code << 6 | 63).to_le_bytes().to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

/// `function OnMessage(t) { heard = t; fscommand("FR_event", t); }`
fn script(deep: bool) -> Vec<u8> {
    let mut body = Vec::new();
    let mut w = Writer::new(&mut body);
    w.write_push(&[text("heard"), text("t")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_action(&Action::SetVariable).unwrap();
    w.write_push(&[text("FSCommand:FR_event"), text("t")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_action(&Action::GetUrl2(GetUrl2::for_get_url(SendVarsMethod::None))).unwrap();
    // function OnAsk(t) { _root.mLastString = "##"; fscommand("FR_event", t); heard = _root.mLastString; }
    let mut ask = Vec::new();
    let mut w = Writer::new(&mut ask);
    w.write_push(&[text("_root")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_push(&[text("mLastString"), text("##")]).unwrap();
    w.write_action(&Action::SetMember).unwrap();
    w.write_push(&[text("FSCommand:FR_event"), text("t")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_action(&Action::GetUrl2(GetUrl2::for_get_url(SendVarsMethod::None))).unwrap();
    w.write_push(&[text("heard"), text("_root")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_push(&[text("mLastString")]).unwrap();
    w.write_action(&Action::GetMember).unwrap();
    w.write_action(&Action::SetVariable).unwrap();
    let mut out = b"\x88\x0f\0\x01\0S##Main_Menu\0".to_vec();
    // title = the constant above
    out.extend(b"\x96\x09\0\0title\0\x08\0\x1d");
    // function OnLoop() { for (;;); }
    let mut forever = Vec::new();
    Writer::new(&mut forever).write_action(&Action::Jump(Jump { offset: -5 })).unwrap();
    // function OnRing(t) { heard.list = heard; }
    let mut ring = Vec::new();
    let mut w = Writer::new(&mut ring);
    w.write_push(&[text("heard")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_push(&[text("list"), text("heard")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_action(&Action::SetMember).unwrap();
    // function OnSpin(t) { onEnterFrame = OnLoop; }
    let mut spin = Vec::new();
    let mut w = Writer::new(&mut spin);
    w.write_push(&[text("onEnterFrame"), text("OnLoop")]).unwrap();
    w.write_action(&Action::GetVariable).unwrap();
    w.write_action(&Action::SetVariable).unwrap();
    // function OnDeep(t) { OnDeep(); }
    let mut again = Vec::new();
    let mut w = Writer::new(&mut again);
    w.write_push(&[Push::Int(0), text("OnDeep")]).unwrap();
    w.write_action(&Action::CallFunction).unwrap();
    let mut w = Writer::new(&mut out);
    let functions = [("OnMessage", &body), ("OnAsk", &ask), ("OnLoop", &forever), ("OnRing", &ring)];
    for (name, actions) in functions.into_iter().chain([("OnSpin", &spin), ("OnDeep", &again)]) {
        let params = vec![SwfStr::from_utf8_str("t")];
        let name = SwfStr::from_utf8_str(name);
        w.write_action(&Action::DefineFunction(DefineFunction { name, params, actions })).unwrap();
    }
    if deep {
        w.write_push(&[Push::Int(0), text("OnDeep")]).unwrap();
        w.write_action(&Action::CallFunction).unwrap();
    }
    w.write_action(&Action::End).unwrap();
    out
}

/// A 20x10 stage, 24 frames a second, whose one external image is `red.dds`. `deep.gfx` calls
/// itself without end in its first frame, `self.gfx` imports itself.
fn gfx(name: &str) -> Vec<u8> {
    // Four 10-bit fields in twips: 0, 400, 0, 200.
    let bits = 10u64 << 40 | 400 << 20 | 200;
    let mut body = (bits << 3).to_be_bytes()[2..].to_vec();
    body.extend([0, 24, 1, 0]);
    let mut image = Vec::new();
    for field in [1u16, 14, 3, 3] {
        image.extend(field.to_le_bytes());
    }
    image.extend(b"\x03red\x07red.dds");
    let import = if name == "self.gfx" { name } else { "nowhere.swf" };
    body.extend(tag(71, &[import.as_bytes(), b"\0\x01\0\x01\0\x09\0font\0"].concat()));
    body.extend(tag(1000, b"exporter"));
    body.extend(tag(1001, &image));
    body.extend(tag(12, &script(name == "deep.gfx")));
    body.extend(tag(1, &[]));
    body.extend(tag(0, &[]));
    let mut out = b"CFX\x08\0\0\0\0".to_vec();
    out.extend(miniz_oxide::deflate::compress_to_vec_zlib(&body, 6));
    out
}

/// 4x4, uncompressed, all half-clear red.
fn dds() -> Vec<u8> {
    let mut words = [0u32; 32];
    words[0] = u32::from_le_bytes(*b"DDS ");
    (words[1], words[3], words[4], words[19]) = (124, 4, 4, 32);
    (words[20], words[22]) = (0x41, 32);
    words[23..27].copy_from_slice(&[0xff0000, 0xff00, 0xff, 0xff00_0000]);
    let mut out: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    out.extend([0, 0, 255, 128].repeat(16));
    out
}

struct Pack;

impl Files for Pack {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        match name {
            "test.gfx" | "deep.gfx" | "self.gfx" => Some(gfx(name)),
            "red.dds" => Some(dds()),
            _ => None,
        }
    }

    fn text(&self, name: &str) -> Option<String> {
        (name == "Main_Menu").then(|| "Hauptmenü".into())
    }

    fn text_by_id(&self, id: i32) -> Option<String> {
        assert_ne!(id, 13, "a panic in the middle of a script");
        (id == 7).then(|| "Sieben".into())
    }
}

const NOTHING: Sources = Sources { image: &|_| None, text: &|_| None };

#[test]
fn converts_the_pictures_and_drops_scaleforms_own_tags() {
    let swf = to_swf(&gfx("test.gfx"), false, &Sources { image: &|name| Pack.read(name), ..NOTHING }).unwrap();
    assert_eq!(&swf[..4], b"FWS\x08");
    assert_eq!(swf[4..8], (swf.len() as u32).to_le_bytes());
    // Behind the stage and an import is the bitmap: number 1, 32-bit, resampled to the 3x3 the
    // shapes expect.
    let first = &swf[8 + 6 + 4 + 6 + 23..];
    assert_eq!(first[..2], (36u16 << 6 | 63).to_le_bytes());
    assert_eq!(first[6..13], [1, 0, 5, 3, 0, 3, 0]);
    let length = u32::from_le_bytes(first[2..6].try_into().unwrap()) as usize;
    let pixels = miniz_oxide::inflate::decompress_to_vec_zlib(&first[13..6 + length]).unwrap();
    assert_eq!(pixels, [128, 128, 0, 0].repeat(9), "premultiplied ARGB");
}

#[test]
fn a_damaged_movie_is_an_error() {
    let whole = to_swf(&gfx("test.gfx"), true, &NOTHING).unwrap();
    for end in 0..whole.len() {
        let _ = to_swf(&whole[..end], true, &NOTHING);
    }
    assert!(to_swf(b"GFX\x08\0\0\0\0\xff", true, &NOTHING).is_err());
    assert!(to_swf(b"PNG\x08\0\0\0\0", true, &NOTHING).is_err());
    // Sprites in sprites, which a reader follows until the stack ends.
    let sprite = |inside: Vec<u8>| tag(39, &[&[1, 0, 1, 0], &inside[..], &tag(0, &[])].concat());
    for (tags, right) in [(sprite(Vec::new()), true), (sprite(sprite(Vec::new())), false)] {
        let head = b"GFX\x08\0\0\0\0\0\0\x18\x01\0";
        assert_eq!(to_swf(&[&head[..], &tags, &tag(0, &[])].concat(), true, &NOTHING).is_ok(), right);
    }
}

#[derive(Default)]
struct Heard(Vec<(String, String)>);

impl Bridge for Heard {
    fn command(&mut self, _: &mut Movie, command: &str, argument: &str) {
        self.0.push((command.into(), argument.into()));
    }
}

/// Needs a graphics device, and passes without a word where there is none.
#[test]
fn the_game_calls_the_movie_and_the_movie_answers() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else { return };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let stage = Stage::new(&instance, &adapter, &device, &queue, FORMAT, 1, None);
    assert!(Movie::open(&stage, Rc::new(Pack), "missing.gfx", (20, 10)).is_err());

    let mut movie = Movie::open(&stage, Rc::new(Pack), "test.gfx", (40, 20)).unwrap();
    assert_eq!(movie.size(), (20, 10));
    let mut heard = Heard::default();
    movie.call("_root.OnMessage", &["OnBoardMsg\t1".to_string().into()]);
    movie.call("_root.nothing.here", &[]);
    movie.advance(0.1, &mut heard);
    assert_eq!(heard.0, [("FR_event".to_string(), "OnBoardMsg\t1".to_string())]);
    assert_eq!(movie.get("_root.heard"), "OnBoardMsg\t1".to_string().into());
    assert_eq!(movie.get("_root.title"), "Hauptmenü".to_string().into());
    // A script has its text before its next line; the command goes to the game as well.
    for (ask, answer, commands) in [("StringById(7)", "Sieben", 2), ("StringById(8)", "##", 3)] {
        movie.call("_root.OnAsk", &[ask.to_string().into()]);
        movie.advance(0.1, &mut heard);
        assert_eq!(movie.get("_root.heard"), answer.to_string().into());
        assert_eq!(heard.0.len(), commands);
    }
    // An object that contains itself, as in chess, is cut instead of ending the app.
    movie.set("_root.heard", Value::Object([("list".to_string(), Value::List(vec![1.0.into()]))].into()));
    assert_eq!(movie.get("heard.list"), Value::List(vec![1.0.into()]));
    movie.call("_root.OnRing", &[]);
    let (mut ring, mut deep) = (movie.get("_root.heard"), 0);
    while let Value::Object(mut fields) = ring {
        ring = fields.remove("list").filter(|_| fields.is_empty()).expect("one field");
        deep += 1;
    }
    assert_eq!((ring, deep), (Value::Undefined, 8));
    // So is a list with a far place: the host would get all the empty ones before it.
    movie.set("_root.heard", Value::List(vec![1.0.into(), Value::List(vec![2.0.into()])]));
    movie.set("_root.heard.1.2000000000", 3.0.into());
    assert_eq!(movie.get("_root.heard"), Value::List(vec![1.0.into(), Value::Undefined]));
    movie.set("_root.heard", 7.0.into());
    assert_eq!(movie.get("heard"), 7.0.into());
    let player = movie.get("System.capabilities.manufacturer");
    assert_eq!(player, "Scaleform Windows".to_string().into(), "or the movies show sample data");
    assert!(!movie.touch(Touch::Down, 5.0, 5.0), "an empty movie leaves the touch to the game");
    movie.render();
    assert_eq!(movie.stopped(), None);

    // One that is dead or without end from the start is an error.
    for (name, why) in [("deep.gfx", "Scripts"), ("self.gfx", "too much")] {
        let error = Movie::open(&stage, Rc::new(Pack), name, (40, 20)).err().unwrap();
        assert!(error.contains(why), "{error}");
    }
    // Every frame of this one runs into the limit. The first may be a slow phone's, the second is not.
    movie.call("_root.OnSpin", &[]);
    movie.advance(0.05, &mut heard);
    assert_eq!(movie.stopped(), None);
    movie.advance(0.05, &mut heard);
    assert_eq!(movie.stopped(), Some(Stopped::Scripts));

    // Whatever ends a movie, the game hears of it, and may go on calling and drop it.
    for (path, argument, why) in [
        ("_root.OnLoop", "", Stopped::Scripts),
        ("_root.OnAsk", "StringById(13)", Stopped::Panic),
        ("_root.OnMessage", "OnBuildMapMsg\t2000000000\t13\t", Stopped::Message),
    ] {
        let mut movie = Movie::open(&stage, Rc::new(Pack), "test.gfx", (40, 20)).unwrap();
        movie.call("_root.OnMessage", &["OnBuildMapMsg\t13\t13\t".to_string().into()]);
        movie.advance(0.1, &mut heard);
        assert_eq!(movie.stopped(), None);
        movie.call(path, &[argument.to_string().into()]);
        movie.advance(0.1, &mut heard);
        assert_eq!(movie.stopped(), Some(why));
        assert_eq!(movie.get("_root.title"), Value::Undefined);
        assert!(!movie.touch(Touch::Down, 5.0, 5.0) && !movie.render());
    }
}
