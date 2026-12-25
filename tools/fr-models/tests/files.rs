//! A small model goes in as glTF; what comes out is checked, damaged, and checked again.
use fr_models::{check, recipe};
use std::path::PathBuf;

/// A triangle on two joints, with one clip that moves the second.
fn sample(name: &str, recipe: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let mut data: Vec<u8> = Vec::new();
    let floats = |data: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|f| data.extend(f.to_le_bytes()));
    floats(&mut data, &[0., 0., 0., 1., 0., 0., 0., 1., 0.]); // places, at 0
    floats(&mut data, &[0., 0., 1., 0., 0., 1., 0., 0., 1.]); // normals, at 36
    floats(&mut data, &[0., 0., 1., 0., 0., 1.]); // pictures, at 72
    floats(&mut data, &[1., 0., 0., 0., 0.5, 0.5, 0., 0., 1., 0., 0., 0.]); // weights, at 96
    data.extend([0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0]); // joints, at 144
    floats(&mut data, &[0., 0.5]); // times, at 156
    floats(&mut data, &[0., 0., 0., 1., 0., 1., 0., 0.]); // turns, at 164
    std::fs::write(dir.join("m.bin"), &data).unwrap();
    let view = |at: usize, size: usize| format!(r#"{{"buffer":0,"byteOffset":{at},"byteLength":{size}}}"#);
    let views =
        [(0, 36), (36, 36), (72, 24), (96, 48), (144, 12), (156, 8), (164, 32)].map(|(a, s)| view(a, s)).join(",");
    let list = |view: usize, kind: u32, count: usize| {
        format!(r#"{{"bufferView":{view},"componentType":{kind},"count":{count},"type":"X"}}"#)
    };
    let lists = [(0, 5126, 3), (1, 5126, 3), (2, 5126, 3), (3, 5126, 3), (4, 5121, 3), (5, 5126, 2), (6, 5126, 2)]
        .map(|(v, k, c)| list(v, k, c))
        .join(",");
    let gltf = format!(
        r#"{{"buffers":[{{"uri":"m.bin"}}],"bufferViews":[{views}],"accessors":[{lists}],
        "nodes":[{{"name":"ROOT","children":[1]}},{{"name":"HEAD","translation":[0,0.5,0]}},{{"name":"x","mesh":0,"skin":0}}],
        "meshes":[{{"primitives":[{{"material":0,"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2,"WEIGHTS_0":3,"JOINTS_0":4}}}},
            {{"material":1,"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2,"WEIGHTS_0":3,"JOINTS_0":4}}}}]}}],
        "materials":[{{"name":"paint"}},{{"name":"lace"}}],"skins":[{{"joints":[0,1]}}],
        "animations":[{{"name":"nod","channels":[{{"sampler":0,"target":{{"node":1,"path":"rotation"}}}}],"samplers":[{{"input":5,"output":6}}]}}]}}"#
    );
    std::fs::write(dir.join("m.gltf"), gltf).unwrap();
    std::fs::write(dir.join("m.model.json"), recipe).unwrap();
    dir.join("m.model.json")
}

const RIDE: &str = r#"{"name":"plus_a_b","gltf":"m.gltf","materials":{"paint":{"definition":"SimpleSkin","diffuse":"plus_a_b.dds"},"lace":{"definition":"SimpleSkinAlphaTest","diffuse":"plus_a_b.dds"}},
    "looks":[{"name":"blue","material":"paint","diffuse":"plus_a_blue.dds"}],
    "seat":{"joint":"HEAD","ride":"tractor"},"clips":{"loc_stand":"nod","tractor_loc_stand":"nod"},
    "sounds":{"hum":{"files":["plus_a_hum.ogg"],"lasting":true,"always":true,"volume":0.5,"reach":20},
    "hoot":{"files":["plus_a_hoot_1.wav","plus_a_hoot_2.wav"],"volume":1,"reach":32,"starts":{"loc_stand":[0,0.25],"tractor_loc_stand":[0.1]}}}}"#;

#[test]
fn a_model_with_its_own_skeleton_comes_out_the_same_and_checked() {
    let path = sample("ride", RIDE);
    let files = recipe::build(&path, None).unwrap();
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        ["plus_a_b.adr", "plus_a_b.dma", "plus_a_b.dme", "plus_a_b.dsk", "plus_a_b_nod.gr2"]
    );
    assert_eq!(files, recipe::build(&path, None).unwrap());
    let needs = check("PLUS_A_B.ADR", &files["plus_a_b.adr"]).unwrap();
    assert_eq!(
        needs,
        [
            "plus_a_b.dma",
            "plus_a_b.dme",
            "plus_a_b.dsk",
            "plus_a_b_nod.gr2",
            "plus_a_blue.dds",
            "plus_a_hoot_1.wav",
            "plus_a_hoot_2.wav",
            "plus_a_hum.ogg"
        ]
    );
    assert_eq!(check("x.dme", &files["plus_a_b.dme"]).unwrap(), ["plus_a_b.dds"]);
    let mut actor = fr_models::actor::Actor::read(&files["plus_a_b.adr"]).unwrap();
    actor.looks[0].material = 200;
    assert!(actor.write().is_err(), "a look for a material no mesh can have");
}

fn record_ends(bytes: &[u8]) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let short = usize::from(bytes[at + 1]);
        at += if short < 0x80 { 2 + short } else { 3 + ((short & 0x7f) << 8 | usize::from(bytes[at + 2])) };
        ends.push(at);
    }
    ends
}

#[test]
fn damaged_files_are_refused_and_never_crash_the_check() {
    for (name, bytes) in recipe::build(&sample("damage", RIDE), None).unwrap() {
        // An actor is a list of records without a length: cut between two, it can be a good file that has less.
        let between = if name.ends_with(".adr") { record_ends(&bytes) } else { Vec::new() };
        for end in 0..bytes.len() {
            assert!(between.contains(&end) || check(&name, &bytes[..end]).is_err(), "{name} cut at {end}");
        }
        assert!(check(&name, &[&bytes[..], &[0]].concat()).is_err(), "{name} with a tail");
        for at in 0..bytes.len() {
            for value in [0, 1, 0x7f, 0x80, 0xff] {
                let mut bad = bytes.clone();
                bad[at] = value;
                let _ = check(&name, &bad); // Some are other good files; none may panic.
            }
        }
    }
}

#[test]
fn a_hat_hangs_on_its_wearer() {
    let path = sample(
        "hat",
        &RIDE.replace(
            r#""seat":{"joint":"HEAD","ride":"tractor"},"clips":{"loc_stand":"nod","tractor_loc_stand":"nod"},"#,
            r#""place":"Head","hair":2,"#,
        ),
    );
    let ride = recipe::build(&path, None).unwrap();
    let wearer = fr_models::skeleton::read(&ride["plus_a_b.dsk"]).unwrap();
    let hat = recipe::build(&path, Some(&wearer)).unwrap();
    assert!(!hat.contains_key("plus_a_b.dsk"));
    assert_eq!(hat["plus_a_b.dme"], ride["plus_a_b.dme"], "the same places at rest");
    let actor = fr_models::actor::Actor::read(&hat["plus_a_b.adr"]).unwrap();
    assert_eq!((actor.held, actor.place.as_deref(), actor.hair), (fr_models::actor::Held::Worn, Some("Head"), Some(2)));
}
