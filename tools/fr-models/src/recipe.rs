//! A recipe says which files to make from one glTF: `fr-models build kart.model.json OUT`.
use crate::{
    Error, Result, actor, fail, file_name,
    gltf::{self, Model},
    mesh::{self, Material, Mesh, Part, Use},
    skeleton,
};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    /// The files get this name.
    name: String,
    gltf: String,
    /// By the names the materials have in the glTF.
    materials: BTreeMap<String, Paint>,
    #[serde(default)]
    looks: Vec<Look>,
    #[serde(default)]
    tints: Vec<Tint>,
    /// Slot to a clip of the glTF, or to a `.gr2` that the player's game has.
    #[serde(default)]
    clips: BTreeMap<String, Slot>,
    /// By their names.
    #[serde(default)]
    sounds: BTreeMap<String, Sound>,
    seat: Option<Seat>,
    /// `Head`, `Chest` and so on, for what is worn.
    place: Option<String>,
    /// A joint of the wearer that carries this, for what does not bend.
    carried_by: Option<String>,
    #[serde(default)]
    hides: u32,
    hair: Option<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Paint {
    definition: String,
    diffuse: String,
    tint_mask: Option<String>,
    glow_map: Option<String>,
    #[serde(default)]
    glow: f32,
    #[serde(default)]
    scroll: [f32; 2],
    double_sided: Option<bool>,
    /// For `GhostRigid` and `GhostSkin`: range, fall-off, light, and how solid.
    ghost: Option<[f32; 4]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Look {
    name: String,
    material: String,
    diffuse: String,
    #[serde(default)]
    default: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tint {
    name: String,
    material: String,
    color: [f32; 3],
    #[serde(default)]
    default: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sound {
    files: Vec<String>,
    #[serde(default)]
    lasting: bool,
    #[serde(default)]
    always: bool,
    volume: f32,
    reach: f32,
    /// Slot to the seconds at which its clip starts the sound.
    #[serde(default)]
    starts: BTreeMap<String, Vec<f32>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Slot {
    Own(String),
    Game { file: String, seconds: f32 },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seat {
    joint: String,
    ride: String,
}

pub type Files = BTreeMap<String, Vec<u8>>;

/// Make every file of a recipe. Its folder is where the glTF is looked for. `rests` is a skeleton of
/// the player's game, for a mesh that hangs on it.
pub fn build(path: &Path, rests: Option<&[skeleton::Joint]>) -> Result<Files> {
    let text = std::fs::read(path).map_err(|e| Error(format!("{}: {e}", path.display())))?;
    let recipe: Recipe = serde_json::from_slice(&text).map_err(|e| Error(format!("{}: {e}", path.display())))?;
    file_name(&recipe.gltf, &["gltf"])?;
    let model = gltf::read(&path.with_file_name(&recipe.gltf))?;
    make(&recipe, model, rests)
}

fn make(recipe: &Recipe, model: Model, rests: Option<&[skeleton::Joint]>) -> Result<Files> {
    let name = &recipe.name;
    let names: Vec<&String> = recipe.materials.keys().collect();
    let place = |material: &str| {
        names.iter().position(|n| *n == material).ok_or_else(|| Error(format!("no material {material} in the recipe")))
    };
    let mut materials = Vec::new();
    for (key, paint) in &recipe.materials {
        let mut textures = vec![(Use::Diffuse, paint.diffuse.clone())];
        textures.extend(paint.tint_mask.clone().map(|t| (Use::TintMask, t)));
        textures.extend(paint.glow_map.clone().map(|t| (Use::Glow, t)));
        let mut material = Material::new(key, &paint.definition, textures)?;
        (material.glow, material.scroll) = (paint.glow, paint.scroll);
        material.double_sided = paint.double_sided.unwrap_or(material.double_sided);
        material.ghost = paint.ghost.unwrap_or(material.ghost);
        materials.push(material);
    }
    let mut parts = vec![Part { draws: Vec::new() }; materials.len()];
    for shape in model.shapes {
        parts[place(&shape.material)?].draws.extend(shape.draws);
    }
    if let Some(at) = parts.iter().position(|p| p.draws.is_empty()) {
        return fail(format!("nothing has the material {}", names[at]));
    }
    // A piece that is worn lies on its wearer's joints, at rest.
    let joints = match rests {
        Some(rests) => model
            .joints
            .iter()
            .map(|j| {
                let at = rests.iter().position(|r| r.name.eq_ignore_ascii_case(&j.name));
                at.map(|i| (rests[i].name.clone(), skeleton::world(rests)[i]))
                    .ok_or_else(|| Error(format!("the wearer has no joint {}", j.name)))
            })
            .collect::<Result<Vec<_>>>()?,
        None => model.joints.iter().map(|j| j.name.clone()).zip(skeleton::world(&model.joints)).collect(),
    };
    let bones = joints.iter().map(|(n, p)| mesh::Bone::new(n, skeleton::back(p))).collect::<Result<_>>()?;
    let mesh = Mesh { materials, parts, bones };

    let mut files = Files::new();
    let own_skeleton = !model.joints.is_empty() && rests.is_none();
    if own_skeleton {
        files.insert(format!("{name}.dsk"), skeleton::write(&model.joints)?);
    }
    files.insert(format!("{name}.dma"), mesh::write_materials(&mesh.materials)?);
    files.insert(format!("{name}.dme"), mesh.write()?);

    let mut animations = Vec::new();
    for (slot, clip) in &recipe.clips {
        let (file, seconds) = match clip {
            Slot::Game { file, seconds } => (file.clone(), *seconds),
            Slot::Own(own) => {
                let Some(clip) = model.clips.get(own) else {
                    return fail(format!("the glTF has no clip {own}"));
                };
                let file = format!("{name}_{own}.gr2");
                files.insert(file.clone(), clip.write()?);
                (file, clip.seconds)
            }
        };
        animations.push(actor::Animation { slot: slot.clone(), file, seconds });
    }
    let looks = recipe.looks.iter().map(|l| {
        let (name, file, default) = (l.name.clone(), l.diffuse.clone(), l.default);
        Ok(actor::Look { name, material: place(&l.material)? as u8, of: Use::Diffuse, file, default })
    });
    let tints = recipe.tints.iter().map(|t| {
        let (name, color, default) = (t.name.clone(), t.color, t.default);
        Ok(actor::Tint { name, material: place(&t.material)? as u8, color, default })
    });
    let sounds = recipe.sounds.iter().map(|(name, s)| actor::Sound {
        name: name.clone(),
        files: s.files.clone(),
        lasting: s.lasting,
        always: s.always,
        volume: s.volume,
        reach: s.reach,
        starts: s.starts.clone().into_iter().collect(),
    });
    let actor = actor::Actor {
        skeleton: own_skeleton.then(|| format!("{name}.dsk")),
        mesh: format!("{name}.dme"),
        materials: format!("{name}.dma"),
        looks: looks.collect::<Result<_>>()?,
        tints: tints.collect::<Result<_>>()?,
        animations,
        sounds: sounds.collect(),
        hides: recipe.hides,
        held: match (&recipe.carried_by, rests) {
            (Some(joint), _) => actor::Held::Carried(joint.clone()),
            (None, Some(_)) => actor::Held::Worn,
            (None, None) => actor::Held::Alone,
        },
        hair: recipe.hair,
        place: recipe.place.clone(),
        seat: recipe.seat.as_ref().map(|s| actor::Seat { joint: s.joint.clone(), ride: s.ride.clone() }),
    };
    files.insert(format!("{name}.adr"), actor.write()?);
    // Nothing leaves here that the check would refuse.
    for (file, bytes) in &files {
        crate::check(file, bytes).map_err(|e| Error(format!("{file}: {e}")))?;
    }
    Ok(files)
}
