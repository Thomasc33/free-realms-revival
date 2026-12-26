//! Pictures for the interface from the client's packs, by file name or by the ids the server sends.
//! They are read on a thread; until one is there nothing is drawn in its place. One that the client
//! does not have shows its question mark.
use crate::{cast, library::{Library, guarded}, scene::Layouts};
use fr_assets::dds::{Image, mip_size};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Icon {
    /// A row of `Images.txt`.
    Image(i32),
    /// A row of `ImageSets.txt`: the server's `icon id` mostly. The largest picture of the set.
    Set(i32),
    /// A set whose dyed parts have a colour of `Tints.xml`, see [`Icon::item`].
    Tinted(i32, i32),
    File(String),
}

impl Icon {
    pub fn file(name: &str) -> Self {
        Self::File(name.into())
    }

    /// An item's picture in its colour. `dye` is the tint of the player's own piece, `usual` the one of
    /// the item's definition, which counts when the piece has none (0), as on the body.
    pub fn item(set: i32, dye: i32, usual: i32) -> Self {
        match if dye != 0 { dye } else { usual } {
            tint if tint > 0 => Self::Tinted(set, tint),
            _ => Self::Set(set),
        }
    }

    /// Whether it says that there is a picture: the server's id 0 is none.
    fn named(&self) -> bool {
        matches!(self, Self::Image(id) | Self::Set(id) | Self::Tinted(id, _) if *id > 0)
    }
}

/// A texture the interface or the world can be painted with.
pub struct Picture {
    pub group: wgpu::BindGroup,
    /// Width over height.
    pub aspect: f32,
}

struct Known {
    picture: Option<Arc<Picture>>,
    used: u64,
}

pub struct Icons {
    jobs: Sender<Icon>,
    done: Receiver<(Icon, Option<Arc<Picture>>)>,
    known: RefCell<HashMap<Icon, Known>>,
    frame: u64,
}

/// (R) More pictures than this, and those not shown lately go.
const KEPT: usize = 400;
const LATELY: u64 = 600;
/// What the client shows for a picture it does not have.
const MISSING: &str = "icon_questionmark_128.dds";

impl Icons {
    pub fn new(library: Arc<Library>, layouts: Arc<Layouts>) -> Self {
        let (jobs, queue) = mpsc::channel::<Icon>();
        let (finished, done) = mpsc::channel();
        std::thread::spawn(move || {
            let tables = guarded(|| Ok(Tables::load(&library))).unwrap_or_default();
            let read = |icon: &Icon| {
                let image = tables.image(&library, icon)?;
                let view = library.gpu.texture(&image).ok()?;
                let aspect = image.width as f32 / image.height.max(1) as f32;
                Some(Arc::new(Picture { group: layouts.picture(&library.gpu, &view), aspect }))
            };
            let load = |icon: &Icon| guarded(|| Ok(read(icon))).ok().flatten();
            let missing = std::cell::LazyCell::new(|| load(&Icon::file(MISSING)));
            for icon in queue {
                let picture = load(&icon).or_else(|| if icon.named() { (*missing).clone() } else { None });
                if finished.send((icon, picture)).is_err() {
                    return;
                }
            }
        });
        Self { jobs, done, known: RefCell::default(), frame: 0 }
    }

    /// Once per frame.
    pub fn collect(&mut self) {
        self.frame += 1;
        let known = self.known.get_mut();
        for (icon, picture) in self.done.try_iter() {
            known.insert(icon, Known { picture, used: self.frame });
        }
        if known.len() > KEPT {
            known.retain(|_, one| one.used + LATELY > self.frame);
        }
    }

    /// The picture, once it is loaded.
    pub fn get(&self, icon: &Icon) -> Option<Arc<Picture>> {
        let mut known = self.known.borrow_mut();
        if let Some(one) = known.get_mut(icon) {
            one.used = self.frame;
            return one.picture.clone();
        }
        known.insert(icon.clone(), Known { picture: None, used: self.frame });
        let _ = self.jobs.send(icon.clone());
        None
    }
}

/// Which file a picture is in.
#[derive(Default)]
pub(crate) struct Tables {
    images: HashMap<i32, String>,
    sets: HashMap<i32, i32>,
    /// The mask of a set's picture: which parts are dyed.
    masks: HashMap<i32, i32>,
    tints: HashMap<i32, [f32; 3]>,
}

impl Tables {
    pub fn load(library: &Library) -> Self {
        let read = |name: &str| {
            let bytes = library.read_loose(&format!("Resources/{name}"));
            bytes.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
        };
        let tables = Self::parse(&read("Images/Images.txt"), &read("Images/ImageSetMappings.txt"));
        Self { tints: cast::tints(&read("Tints.xml")), ..tables }
    }

    /// The picture, dyed. The client lays the mask over it, filled with the tint, and multiplies
    /// (`frSetTintableIcon` in its movies: `setRGB` and `blendMode` 3).
    fn image(&self, library: &Library, icon: &Icon) -> Option<Image> {
        // Of some sets, such as the flags of the ships, the largest picture never came with the client.
        let smaller = |file: &str| library.image(&file.replace("_128", "_64")).ok().filter(|_| file.contains("_128"));
        let read = |file: &str| {
            library.image(file).or_else(|error| smaller(file).ok_or(error)).inspect_err(|error| library.failed(file, error)).ok()
        };
        let Some(file) = self.file(icon) else {
            if icon.named() {
                library.failed(&format!("{icon:?}"), &fr_assets::Error::Invalid("picture id"));
            }
            return None;
        };
        let image = read(file)?;
        let Icon::Tinted(set, tint) = icon else { return Some(image) };
        let mask = self.masks.get(set).and_then(|mask| self.images.get(mask));
        match (mask.and_then(|mask| read(mask)), self.tints.get(tint)) {
            (Some(mask), Some(tint)) => Some(dye(&image, &mask, *tint)),
            _ => Some(image),
        }
    }

    fn parse(images: &str, sets: &str) -> Self {
        /// `ImageSetTypes.txt`, best first: large, medium, small, then a button's look when up.
        const TYPES: [i32; 4] = [7, 6, 5, 1];
        let cells = |line: &str| line.split('^').map(|cell| cell.trim().to_owned()).collect::<Vec<_>>();
        let number = |cells: &[String], at: usize| cells.get(at)?.parse::<i32>().ok();
        let image = |line| {
            let cells = cells(line);
            Some((number(&cells, 0)?, cells.get(1)?.clone()))
        };
        let mut best: HashMap<i32, (usize, i32)> = HashMap::new();
        let mut kinds = HashMap::new();
        for cells in sets.lines().map(cells) {
            let (Some(set), Some(kind), Some(image)) = (number(&cells, 0), number(&cells, 1), number(&cells, 2)) else {
                continue;
            };
            kinds.insert((set, kind), image);
            let rank = TYPES.iter().position(|t| *t == kind).unwrap_or(TYPES.len());
            let entry = best.entry(set).or_insert((rank, image));
            if rank < entry.0 {
                *entry = (rank, image);
            }
        }
        // The types of the masks (8 to 10) follow those of the pictures (5 to 7).
        let mask = |(set, (rank, _)): (&i32, &(usize, i32))| {
            let kind = TYPES.get(*rank).filter(|kind| **kind >= 5)? + 3;
            Some((*set, *kinds.get(&(*set, kind))?))
        };
        Self {
            masks: best.iter().filter_map(mask).collect(),
            tints: HashMap::new(),
            images: images.lines().filter_map(image).collect(),
            sets: best.into_iter().map(|(set, (_, image))| (set, image)).collect(),
        }
    }

    pub fn file<'a>(&'a self, icon: &'a Icon) -> Option<&'a str> {
        match icon {
            Icon::Image(id) => self.images.get(id).map(String::as_str),
            Icon::Set(id) | Icon::Tinted(id, _) => self.images.get(self.sets.get(id)?).map(String::as_str),
            Icon::File(name) => Some(name),
        }
    }
}

/// Multiply a picture by a colour where its mask is.
fn dye(image: &Image, mask: &Image, tint: [f32; 3]) -> Image {
    let (mut image, mask) = (image.to_rgba(), mask.to_rgba());
    for (level, texels) in image.mips.iter_mut().enumerate() {
        let from = level.min(mask.mips.len() - 1);
        let ((w, h), (mw, mh)) = (mip_size(image.width, image.height, level), mip_size(mask.width, mask.height, from));
        for (i, texel) in (0u32..).zip(texels.chunks_exact_mut(4)) {
            // The two have one size but for a single pair of the client's.
            let at = (i / w * mh / h * mw + i % w * mw / w) as usize * 4;
            let share = mask.mips[from].get(at + 3).map_or(0.0, |a| f32::from(*a) / 255.0);
            for (channel, tint) in texel.iter_mut().zip(tint) {
                *channel = (f32::from(*channel) * (1.0 + (tint - 1.0) * share)).round() as u8;
            }
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_gives_its_largest_picture() {
        let images = "#ID^FILE_NAME^CONTENT_ID^\n1^a.dds^0^\n2^b.dds^0^\n3^c.dds^0^\n";
        let tables = Tables::parse(images, "#x\n9^5^1^\n9^7^3^\n9^6^2^\n9^8^2^\n9^10^1^\n8^3^2^\n8^6^2^\n8^8^1^\n");
        assert_eq!(tables.masks, HashMap::from([(9, 1)]), "the mask of the same size, or none");
        assert_eq!(tables.file(&Icon::Set(9)), Some("c.dds"));
        assert_eq!(tables.file(&Icon::Set(8)), Some("b.dds"));
        assert_eq!(tables.file(&Icon::Image(1)), Some("a.dds"));
        assert_eq!(tables.file(&Icon::Set(7)), None);
    }

    #[test]
    fn a_dye_colours_only_what_the_mask_covers() {
        let picture = |width, texels: &[[u8; 4]]| {
            Image { format: fr_assets::dds::Format::Rgba8, width, height: 1, mips: vec![texels.concat()] }
        };
        let grey = picture(2, &[[200, 200, 200, 255], [200, 100, 50, 90]]);
        let tint = [0.5, 1.0, 0.0];
        let dyed = dye(&grey, &picture(2, &[[0, 0, 0, 255], [255, 255, 255, 0]]), tint);
        assert_eq!(dyed.mips[0], [100, 200, 0, 255, 200, 100, 50, 90]);
        // A smaller mask covers it all.
        assert_eq!(dye(&grey, &picture(1, &[[9, 9, 9, 255]]), tint).mips[0], [100, 200, 0, 255, 100, 100, 0, 90]);
        assert_eq!([Icon::item(5, 0, 7), Icon::item(5, 3, 7)], [Icon::Tinted(5, 7), Icon::Tinted(5, 3)]);
        assert_eq!((Icon::item(5, 0, 0), Icon::Set(0).named()), (Icon::Set(5), false));
    }
}
