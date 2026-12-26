//! `.adr` actor definitions (nested type-length-value records, big-endian values) and `.agr`
//! actor sets, the outfits built from them.
use crate::{Error, Reader, Result, effects::Row, reader::latin1, xml};

/// A named texture that can replace one material parameter: skin tones, clothing patterns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextureAlias {
    pub name: String,
    pub material: u8,
    /// Material parameter hash, see [`crate::dme::param`].
    pub param: u32,
    pub texture: String,
    /// Body zones ([`crate::dme::Draw::zones`]) this piece covers.
    pub hides: u32,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TintAlias {
    pub name: String,
    pub material: u8,
    pub color: [f32; 3],
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Animation {
    pub slot: String,
    pub file: String,
}

/// Something that happens at a moment of an animation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Moment {
    pub slot: String,
    /// A row of [`Actor::emitters`], or the name of a trigger such as `ap_contact`.
    pub emitter: i32,
    pub trigger: String,
    /// Seconds into the animation; an emitter may stop again.
    pub start: f32,
    pub stop: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Actor {
    pub skeleton: Option<String>,
    pub model: Option<String>,
    pub materials: Option<String>,
    pub textures: Vec<TextureAlias>,
    pub tints: Vec<TintAlias>,
    pub animations: Vec<Animation>,
    pub collision: Option<String>,
    /// Body zones this piece covers while it wears no texture by name, see [`Actor::covers`].
    pub hides: u32,
    /// The joint of the wearer that carries this piece, for what does not bend with the body.
    pub carried_by: Option<String>,
    /// The particles it brings along, by id: rows like those of the particle table.
    pub emitters: Vec<(i32, Row)>,
    /// Those of its emitters that always play: fires, smoke, waterfalls.
    pub standing: Vec<i32>,
    /// Emitters and triggers that go with an animation.
    pub moments: Vec<Moment>,
}

impl Actor {
    /// The body zones that this piece covers in the textures `names`: those of the textures it wears, added up.
    /// The piece's own zones count only while it wears none; they are neither added nor a fallback for a texture
    /// without zones, which covers nothing (an invisible shirt, thin bracelets).
    ///
    /// This is what the 2014 client does. `007c6fc5` gives a new actor the piece's zones, and `00773de0` puts the
    /// sum over its textures (`007b63d5`) in their place. A texture without zones asks for the piece's at `007e25bb`,
    /// but those are still 0 then: all 2,116 files with both list the textures (section 5) before them (section 14).
    /// (R) A name that the piece does not know leaves the piece's own zones.
    pub fn covers(&self, names: &[String]) -> u32 {
        let worn = |a: &&TextureAlias| names.iter().any(|name| name.eq_ignore_ascii_case(&a.name));
        let zones = self.textures.iter().filter(worn).map(|a| a.hides).reduce(|sum, zones| sum | zones);
        zones.unwrap_or(self.hides)
    }

    /// The pictures for one parameter of a material, best first: those of the named aliases, then the default ones.
    pub fn pictures<'a>(&'a self, material: usize, param: u32, names: &'a [String]) -> impl Iterator<Item = &'a str> {
        let fits = move |a: &&TextureAlias| usize::from(a.material) == material && a.param == param;
        let named = move |a: &&TextureAlias| names.iter().any(|name| name.eq_ignore_ascii_case(&a.name));
        let aliases = || self.textures.iter().filter(fits);
        aliases().filter(named).chain(aliases().filter(|a| a.default)).map(|a| a.texture.as_str())
    }
}

/// Split a payload into its records. The length is one byte, two (high bit set), or `0xff` and
/// four. The whole payload must be used up.
pub fn records(bytes: &[u8]) -> Result<Vec<(u8, &[u8])>> {
    let mut r = Reader::new(bytes, "ADR");
    let mut out = Vec::new();
    while r.remaining() > 0 {
        let kind = r.u8()?;
        let length = match r.u8()? {
            0xff => r.u32_be()? as usize,
            high @ 0x80.. => usize::from(high & 0x7f) << 8 | usize::from(r.u8()?),
            short => short.into(),
        };
        out.push((kind, r.take(length)?));
    }
    Ok(out)
}

pub fn text(bytes: &[u8]) -> String {
    latin1(bytes.split(|&b| b == 0).next().unwrap_or_default())
}

/// Numbers drop their leading zero bytes.
pub fn number(bytes: &[u8]) -> u32 {
    bytes.iter().take(4).fold(0, |n, &b| n << 8 | u32::from(b))
}

pub fn float(bytes: &[u8]) -> Result<f32> {
    let value = f32::from_bits(number(bytes));
    if value.is_finite() { Ok(value) } else { Err(Error::Invalid("ADR")) }
}

/// Section 3's particle rows; the fields are the table's (`ActorParticleEmitterDefinitions.xml`).
fn emitter(bytes: &[u8]) -> Result<(i32, Row)> {
    let (mut id, mut row) = (0, Row { scale: 1.0, color: [1.0; 4], intensity: 1.0, ..Row::default() });
    for (kind, value) in records(bytes)? {
        match kind {
            1 => id = number(value) as i32,
            2 => row.name = text(value),
            3 => row.bone = Some(text(value)).filter(|bone| !bone.is_empty()),
            4 | 5 => row.turn[usize::from(kind) - 4] = float(value)?,
            6 => row.scale = float(value)?,
            7..=9 => row.offset[usize::from(kind) - 7] = float(value)?,
            10 => row.file = text(value).to_lowercase(),
            // (R) Set on 54 rows; field 12, on two, would then be `localSpaceDerived`.
            13 => row.world = true,
            _ => {}
        }
    }
    Ok((id, row))
}

/// Sections 11 (emitters) and 12 (triggers): for each animation, what happens when.
fn moments(section: u8, bytes: &[u8], out: &mut Vec<Moment>) -> Result<()> {
    for (_, bytes) in records(bytes)?.iter().filter(|(kind, _)| *kind == 1) {
        let fields = records(bytes)?;
        let slot = fields.iter().find(|(kind, _)| *kind == 2).map(|(_, value)| text(value)).unwrap_or_default();
        for (_, bytes) in fields.iter().filter(|(kind, _)| *kind == 1) {
            let new = || Moment { slot: slot.to_lowercase(), ..Moment::default() };
            if section == 12 {
                for (_, bytes) in records(bytes)? {
                    let mut moment = new();
                    for (kind, value) in records(bytes)? {
                        match kind {
                            1 => moment.trigger = text(value),
                            2 => moment.start = float(value)?,
                            _ => {}
                        }
                    }
                    out.push(moment);
                }
                continue;
            }
            let mut moment = new();
            for (kind, value) in records(bytes)? {
                match kind {
                    5 => moment.emitter = number(value) as i32,
                    1 => {
                        for (kind, value) in records(value)? {
                            match kind {
                                1 => moment.start = float(value)?,
                                2 => moment.stop = Some(float(value)?),
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            out.push(moment);
        }
    }
    Ok(())
}

pub fn parse_actor(bytes: &[u8]) -> Result<Actor> {
    let mut actor = Actor::default();
    let first_text = |bytes| -> Result<Option<String>> {
        Ok(records(bytes)?.iter().find(|(kind, _)| *kind == 1).map(|(_, value)| text(value)))
    };
    for (section, bytes) in records(bytes)? {
        match section {
            1 => actor.skeleton = first_text(bytes)?,
            2 => {
                for (kind, value) in records(bytes)? {
                    match kind {
                        1 => actor.model = Some(text(value)),
                        2 => actor.materials = Some(text(value)),
                        _ => {}
                    }
                }
            }
            3 => {
                for (_, bytes) in records(bytes)?.iter().filter(|(kind, _)| *kind == 2) {
                    for (_, row) in records(bytes)?.iter().filter(|(kind, _)| *kind == 1) {
                        actor.emitters.push(emitter(row)?);
                    }
                }
            }
            7 => {
                for (_, bytes) in records(bytes)?.iter().filter(|(kind, _)| *kind == 1) {
                    let fields = records(bytes)?;
                    // With a kind (1) it is a sound, without one a row of section 3.
                    if !fields.iter().any(|(kind, _)| *kind == 2) {
                        let id = fields.iter().find(|(kind, _)| *kind == 5).map(|(_, id)| number(id) as i32);
                        actor.standing.extend(id);
                    }
                }
            }
            11 | 12 => moments(section, bytes, &mut actor.moments)?,
            5 | 6 => {
                for (_, bytes) in records(bytes)?.iter().filter(|(kind, _)| *kind == 1) {
                    let (mut texture, mut tint) = (TextureAlias::default(), TintAlias::default());
                    for (kind, value) in records(bytes)? {
                        match (section, kind) {
                            (_, 2) => texture.material = number(value) as u8,
                            (_, 3) => texture.param = number(value),
                            (_, 4) => texture.name = text(value),
                            (5, 5) => texture.texture = text(value),
                            (5, 6) => texture.hides = number(value),
                            (5, 7) | (6, 8) => texture.default = true,
                            // Black channels are left out.
                            (6, 5..=7) => tint.color[usize::from(kind) - 5] = float(value)?,
                            _ => {}
                        }
                    }
                    if section == 5 {
                        actor.textures.push(texture);
                    } else {
                        (tint.name, tint.material) = (texture.name, texture.material);
                        tint.default = texture.default;
                        actor.tints.push(tint);
                    }
                }
            }
            9 => {
                for (_, bytes) in records(bytes)?.iter().filter(|(kind, _)| *kind == 1) {
                    let mut animation = Animation::default();
                    for (kind, value) in records(bytes)? {
                        match kind {
                            1 => animation.slot = text(value),
                            2 => animation.file = text(value),
                            _ => {}
                        }
                    }
                    actor.animations.push(animation);
                }
            }
            13 => actor.collision = first_text(bytes)?,
            14 => {
                for (_, value) in records(bytes)?.iter().filter(|(kind, _)| *kind == 2) {
                    actor.hides |= number(value);
                }
            }
            15 => {
                let joint = records(bytes)?.iter().find(|(kind, _)| *kind == 2).map(|(_, value)| text(value));
                actor.carried_by = joint.filter(|joint| !joint.is_empty());
            }
            _ => {}
        }
    }
    Ok(actor)
}

/// One actor of an `.agr` set, see [`parse_actor_set`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Member {
    pub actor: String,
    pub tint: Option<String>,
    pub textures: Vec<String>,
}

/// The actors of a set. The body that carries the others comes first: 79 sets of the client list a head,
/// wings or clothes before it.
pub fn parse_actor_set(text: &str) -> Vec<Member> {
    /// The `actorUsage` of a body.
    const BODY: &str = "1";
    let mut members: Vec<Member> = Vec::new();
    let mut body = None;
    for tag in xml::tags(text) {
        match (tag.name, tag.get("name")) {
            ("Actor", Some(name)) => {
                if body.is_none() && tag.get("actorUsage") == Some(BODY) {
                    body = Some(members.len());
                }
                members.push(Member {
                    actor: name.to_lowercase(),
                    tint: tag.get("tintAlias").map(Into::into),
                    textures: Vec::new(),
                });
            }
            ("TextureAlias", Some(name)) => {
                members.last_mut().into_iter().for_each(|m| m.textures.push(name.into()));
            }
            _ => {}
        }
    }
    // The others keep their order.
    if let Some(body) = body {
        members[..=body].rotate_right(1);
    }
    members
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: u8, value: &[u8]) -> Vec<u8> {
        [&[kind, value.len() as u8], value].concat()
    }

    fn actor() -> Vec<u8> {
        let model = [record(1, b"a.dme\0"), record(2, b"a.dma\0")].concat();
        let alias = [
            record(3, &[0xcd, 0xc7, 0x5f, 0x30]),
            record(4, b"red\0"),
            record(5, b"red.dds\0"),
            record(6, &[3, 0]),
        ]
        .concat();
        let tint = [record(4, b"dark\0"), record(6, &0.5f32.to_be_bytes())].concat();
        let long = [&[9, 0xff, 0, 0, 0, 4, 1, 2][..], &[1, 0]].concat();
        [record(2, &model), record(5, &record(1, &alias)), record(6, &record(1, &tint)), long].concat()
    }

    #[test]
    fn sections_aliases_and_long_lengths_read() {
        let actor = parse_actor(&actor()).unwrap();
        assert_eq!(actor.model.as_deref(), Some("a.dme"));
        assert_eq!(actor.materials.as_deref(), Some("a.dma"));
        let alias = &actor.textures[0];
        assert_eq!((alias.param, alias.hides), (crate::dme::param::DIFFUSE, 0x300));
        assert_eq!(alias.texture, "red.dds");
        assert_eq!(actor.tints[0].color, [0.0, 0.5, 0.0]);
        assert_eq!(actor.animations.len(), 1);
    }

    #[test]
    fn a_piece_covers_what_its_textures_say() {
        let alias = |name: &str, hides| TextureAlias { name: name.into(), hides, ..TextureAlias::default() };
        let piece = |hides, textures| Actor { textures, hides, ..Actor::default() };
        let covers = |piece: &Actor, name: &str| piece.covers(&[String::new(), name.into()]);
        // Zones in common: a shirt with short sleeves in one cloth and long ones in another.
        let shirt = piece(0x37ffc, vec![alias("Plain", 0x300fc), alias("Plaid", 0x37ffc), alias("Unseen", 0)]);
        assert_eq!(["plain", "PLAID", "unseen", "other"].map(|name| covers(&shirt, name)), [0x300fc, 0x37ffc, 0, 0x37ffc]);
        assert_eq!(shirt.covers(&[]), 0x37ffc);
        // None in common: lava boots cover ankles and feet, not the shins as well.
        assert_eq!(covers(&piece(0x20_0000, vec![alias("Lava", 0xc0_0000)]), "lava"), 0xc0_0000);
        // One cloth on two materials.
        assert_eq!(covers(&piece(2, vec![alias("Ninja", 0), alias("Ninja", 0xc0_0000)]), "ninja"), 0xc0_0000);
    }

    #[test]
    fn pictures_go_from_the_named_alias_to_the_default_one() {
        let alias = |name: &str, material, default| TextureAlias {
            name: name.into(),
            material,
            param: 7,
            texture: format!("{name}{material}.dds"),
            default,
            ..TextureAlias::default()
        };
        // As the pet Spaz has it: its spots are in no pack, and the default comes first in the file.
        let textures = vec![alias("gold", 0, true), alias("spots", 0, false), alias("spots", 1, false)];
        let actor = Actor { textures, ..Actor::default() };
        let pictures = |material, param, names: &[&str]| {
            let names: Vec<_> = names.iter().map(|name| name.to_string()).collect();
            actor.pictures(material, param, &names).map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(pictures(0, 7, &["Spots"]), ["spots0.dds", "gold0.dds"]);
        assert_eq!(pictures(0, 7, &["none"]), ["gold0.dds"]);
        assert!(pictures(1, 7, &[]).is_empty() && pictures(0, 8, &["spots"]).is_empty());
    }

    #[test]
    fn particles_and_the_moments_of_animations_read() {
        let row = [record(1, &[0x41, 0x1a]), record(2, b"flies\0"), record(8, &0.5f32.to_be_bytes()), record(10, b"Flies.xml\0")];
        let plays = [record(1, &[record(2, &[1]), record(5, &[9])].concat()), record(1, &record(5, &[0x41, 0x1a]))].concat();
        let times = [record(1, &1.5f32.to_be_bytes()), record(2, &2.0f32.to_be_bytes())].concat();
        let dust = record(1, &[record(2, b"Kick\0"), record(1, &[record(5, &[7]), record(1, &times)].concat())].concat());
        let hit = [record(1, b"ap_contact\0"), record(2, &0.25f32.to_be_bytes())].concat();
        let hit = record(1, &[record(2, b"kick\0"), record(1, &record(1, &hit))].concat());
        let file = [record(3, &record(2, &record(1, &row.concat()))), record(7, &plays), record(11, &dust), record(12, &hit)];
        let actor = parse_actor(&file.concat()).unwrap();
        let (id, flies) = &actor.emitters[0];
        assert_eq!((*id, &flies.file[..], flies.offset, flies.scale), (0x411a, "flies.xml", [0.0, 0.5, 0.0], 1.0));
        assert_eq!(actor.standing, [0x411a]);
        let [dust, hit] = &actor.moments[..] else { panic!("{:?}", actor.moments) };
        assert_eq!((&dust.slot[..], dust.emitter, dust.start, dust.stop), ("kick", 7, 1.5, Some(2.0)));
        assert_eq!((&hit.slot[..], &hit.trigger[..], hit.start), ("kick", "ap_contact", 0.25));
    }

    #[test]
    fn a_length_past_the_end_is_an_error() {
        let file = actor();
        assert!(parse_actor(&file[..file.len() - 1]).is_err());
        assert!(parse_actor(&[2, 0xff, 255, 255, 255, 255]).is_err());
        assert!(parse_actor(&[2, 0x80]).is_err());
    }

    #[test]
    fn an_actor_set_lists_members_with_their_aliases() {
        let set = parse_actor_set(
            r#"<ActorSet><Actor name="Body.adr"><TextureAlias name="skin2" /></Actor>
               <Actor name="hat.adr" tintAlias="plum"/></ActorSet>"#,
        );
        assert_eq!((set[0].actor.as_str(), &set[0].textures[0][..]), ("body.adr", "skin2"));
        assert_eq!(set[1].tint.as_deref(), Some("plum"));
    }

    #[test]
    fn the_first_body_of_a_set_leads_it_and_a_set_without_one_keeps_its_order() {
        let names = |rows: &[(&str, &str)]| {
            let actor = |(name, usage): &(&str, &str)| format!(r#"<Actor name="{name}" actorUsage="{usage}"><TextureAlias name="{name}"/></Actor>"#);
            let set = parse_actor_set(&rows.iter().map(actor).collect::<String>());
            assert!(set.iter().all(|member| member.textures == [member.actor.clone()]));
            set.into_iter().map(|member| member.actor).collect::<Vec<_>>()
        };
        assert_eq!(names(&[("head", "2"), ("legs", "2"), ("body", "1"), ("feet", "2"), ("twin", "1")]), ["body", "head", "legs", "feet", "twin"]);
        assert_eq!(names(&[("ore", "0"), ("rock", "0")]), ["ore", "rock"]);
    }
}
