//! One `OSFROBS1` zone read cell by cell from its file. The overworld mesh alone is 255 MB, more
//! than a phone should give a solo server; a body only ever asks about the cells around it.
use super::*;
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    sync::{Arc, Mutex, PoisonError},
};

/// (R) Triangles kept per zone, about 0.6 MB: several times the densest cell the format allows.
const KEPT_TRIANGLES: usize = 16_384;
/// (R) What a cell costs at least, so walking over open ground stays bounded too.
const CELL_COST: usize = 16;

/// (R) What one read from the file costs a [`Work`], in triangles looked at.
const READ_WORK: usize = 200;
/// (R) The same for each triangle such a read brings.
const FACE_WORK: usize = 4;
/// (R) A gap between two runs of a cell's triangles that is read through (about 1 KB) instead of
/// starting another read.
const READ_THROUGH: u32 = 32;

type Faces = Arc<Vec<[[f32; 3]; 3]>>;

#[derive(Debug)]
pub(super) struct PagedZone {
    /// The checked header; its triangle and bucket lists stay empty.
    grid: ZoneObstacles,
    triangles: usize,
    items: usize,
    pages: Mutex<Pages>,
}

#[derive(Debug)]
struct Pages {
    file: File,
    /// Cells read lately, the latest last.
    recent: VecDeque<(usize, Faces)>,
    kept: usize,
    failed: bool,
}

impl PagedZone {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|error| error.to_string())?;
        let length = file.metadata().map_err(|error| error.to_string())?.len();
        let mut header = [0; HEADER];
        file.read_exact(&mut header).map_err(|_| "not an OSFROBS1 obstacle file")?;
        let length = usize::try_from(length).map_err(|_| "obstacle file is over the size limit")?;
        let (grid, triangles, items) = ZoneObstacles::grid_from_header(&header, length)?;
        check(&mut file, grid.cols as usize * grid.rows as usize, triangles, items)?;
        Ok(Self {
            grid,
            triangles,
            items,
            pages: Mutex::new(Pages { file, recent: VecDeque::new(), kept: 0, failed: false }),
        })
    }

    pub(super) fn segment_blocked(
        &self,
        a: [f32; 3],
        b: [f32; 3],
        clearance: f32,
        body_height: f32,
    ) -> bool {
        self.segment_blocked_within(a, b, clearance, body_height, &mut { MAX_QUERY_TRIANGLES }).0
    }

    /// The answer, and what reading the cells for it cost.
    pub(super) fn segment_blocked_within(
        &self,
        a: [f32; 3],
        b: [f32; 3],
        clearance: f32,
        body_height: f32,
        budget: &mut usize,
    ) -> (bool, usize) {
        let mut cost = 0;
        let hit = self.grid.segment_blocked_in(a, b, clearance, body_height, budget, |col, row, budget| {
            let (faces, reads) = self.faces(col, row);
            if reads > 0 {
                cost += reads * READ_WORK + faces.len() * FACE_WORK;
            }
            faces_hit(faces.iter(), a, b, clearance, body_height, budget)
        });
        (hit, cost)
    }

    pub(super) fn surface_below_where(
        &self,
        x: f32,
        z: f32,
        from_y: f32,
        step_down: f32,
        accept: impl Fn(&[[f32; 3]; 3]) -> bool,
        prefer: impl Fn(f32, f32) -> bool,
    ) -> Option<f32> {
        let (col, row) = self.grid.cell_of(x, z)?;
        best_surface(self.faces(col, row).0.iter(), x, z, from_y, step_down, accept, prefer)
    }

    /// A cell's triangles, and how many reads of the file they took: none for a cell still kept.
    /// A cell that cannot be read holds nothing, as a zone whose file was refused at load.
    fn faces(&self, col: u32, row: u32) -> (Faces, usize) {
        let bucket = row as usize * self.grid.cols as usize + col as usize;
        let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let known = pages.recent.iter().rposition(|(kept, _)| *kept == bucket);
        if let Some(page) = known.and_then(|at| pages.recent.remove(at)) {
            let faces = page.1.clone();
            pages.recent.push_back(page);
            return (faces, 0);
        }
        let (faces, reads) = match self.read(&mut pages.file, bucket) {
            Ok((faces, reads)) => (Arc::new(faces), reads),
            Err(error) => {
                if !std::mem::replace(&mut pages.failed, true) {
                    eprintln!("obstacles: cell {bucket}: {error}");
                }
                return (Faces::default(), 1);
            }
        };
        pages.kept += faces.len().max(CELL_COST);
        pages.recent.push_back((bucket, faces.clone()));
        while pages.kept > KEPT_TRIANGLES {
            let Some((_, dropped)) = pages.recent.pop_front() else {
                break;
            };
            pages.kept -= dropped.len().max(CELL_COST);
        }
        (faces, reads)
    }

    fn read(&self, file: &mut File, bucket: usize) -> Result<(Vec<[[f32; 3]; 3]>, usize), String> {
        let mut at = |offset: usize, bytes: &mut [u8]| {
            file.seek(SeekFrom::Start(offset as u64))
                .and_then(|_| file.read_exact(bytes))
                .map_err(|error| error.to_string())
        };
        let words = |bytes: &[u8]| -> Vec<u32> {
            bytes.chunks_exact(4).filter_map(|word| crate::le::u32(word, 0)).collect()
        };
        let starts = HEADER + self.triangles * 36;
        let items = starts + (self.grid.cols as usize * self.grid.rows as usize + 1) * 4;
        let mut range = [0; 8];
        at(starts + bucket * 4, &mut range)?;
        let [start, end] = words(&range)[..] else {
            return Err("truncated obstacle table".into());
        };
        let (start, end) = (start as usize, end as usize);
        if start > end || end > self.items || end - start > MAX_BUCKET_ITEMS {
            return Err("obstacle bucket starts are inconsistent".into());
        }
        let mut ids = vec![0; (end - start) * 4];
        at(items + start * 4, &mut ids)?;
        let ids = words(&ids);
        if ids.iter().any(|id| *id as usize >= self.triangles) {
            return Err("obstacle bucket names a missing triangle".into());
        }
        let mut faces = Vec::with_capacity(ids.len());
        // The baker writes an object's triangles together, so a cell is a few runs of ids.
        let mut reads = 2;
        for run in ids.chunk_by(|a, b| b.checked_sub(*a).is_some_and(|gap| (1..=READ_THROUGH).contains(&gap))) {
            let (first, last) = (run[0], run[run.len() - 1]);
            let mut bytes = vec![0; (last - first + 1) as usize * 36];
            at(HEADER + first as usize * 36, &mut bytes)?;
            reads += 1;
            for id in run {
                let from = (id - first) as usize * 36;
                let face = &bytes[from..from + 36];
                let mut triangle = [[0.0f32; 3]; 3];
                for (value, bytes) in triangle.as_flattened_mut().iter_mut().zip(face.chunks_exact(4)) {
                    *value = crate::le::f32(bytes, 0)
                        .filter(|value| value.is_finite())
                        .ok_or("obstacle triangle is not finite")?;
                }
                faces.push(triangle);
            }
        }
        Ok((faces, reads))
    }
}

/// The rules of `ZoneObstacles::from_bytes` for all that follows the header, so a damaged zone is
/// refused as a whole here too and not one cell at a time. Reads the file once, a piece at a time.
fn check(file: &mut File, buckets: usize, triangles: usize, items: usize) -> Result<(), String> {
    let mut buffer = vec![0; 1 << 18];
    let mut words = |count: usize, good: &mut dyn FnMut(&[[u8; 4]]) -> bool| {
        let mut left = count * 4;
        while left > 0 {
            let part = left.min(buffer.len());
            file.read_exact(&mut buffer[..part]).map_err(|error| error.to_string())?;
            if !good(buffer[..part].as_chunks().0) {
                return Ok(false);
            }
            left -= part;
        }
        Ok::<_, String>(true)
    };
    let finite = |part: &[[u8; 4]]| {
        part.iter().fold(true, |good, word| good & f32::from_le_bytes(*word).is_finite())
    };
    if !words(triangles * 9, &mut |part| finite(part))? {
        return Err("obstacle triangle is not finite".into());
    }
    let mut before = None;
    let rising = words(buckets + 1, &mut |part| {
        part.iter().all(|word| {
            let start = u32::from_le_bytes(*word) as usize;
            match before.replace(start) {
                None => start == 0,
                Some(last) => (last..=last + MAX_BUCKET_ITEMS).contains(&start),
            }
        })
    })?;
    if !rising || before != Some(items) {
        return Err("obstacle bucket starts are inconsistent".into());
    }
    let known = |part: &[[u8; 4]]| {
        part.iter().fold(true, |good, word| good & ((u32::from_le_bytes(*word) as usize) < triangles))
    };
    if !words(items, &mut |part| known(part))? {
        return Err("obstacle bucket names a missing triangle".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A town of boxes and decks from a fixed sequence, over many cells.
    fn town() -> ZoneObstacles {
        let mut seed = 7u32;
        let mut next = |span: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * span
        };
        let mut triangles = Vec::new();
        for _ in 0..1500 {
            let (x, y, z) = (next(200.0), next(6.0), next(200.0));
            let (w, h, d) = (next(9.0), next(3.0), next(9.0));
            let corner = |dx: f32, dy: f32, dz: f32| [x + dx, y + dy, z + dz];
            triangles.push([corner(0.0, 0.0, 0.0), corner(w, 0.0, 0.0), corner(w, 0.0, d)]);
            triangles.push([corner(0.0, 0.0, 0.0), corner(w, h, 0.0), corner(0.0, h, 0.0)]);
        }
        ZoneObstacles::from_world_triangles(triangles, CELL_M).unwrap()
    }

    #[test]
    fn a_paged_zone_answers_as_the_loaded_one_and_keeps_little() {
        let dir = std::env::temp_dir().join(format!("osfr-obstacles-paged-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("zone_7.obs"), town().to_bytes()).unwrap();
        fs::write(dir.join("zone_8.obs"), b"OSFROBS1 but damaged").unwrap();
        let (loaded, paged) = (Obstacles::load(&dir), Obstacles::load_paged(&dir));
        assert!(paged.has(7) && !paged.has(8) && !paged.has(9));
        // Damage that only shows far into the file refuses the zone in both.
        let good = town().to_bytes();
        let starts = HEADER + town().triangle_count() * 36;
        let last = good.len() - 4;
        for (at, word) in [(HEADER, 0x7fc0_0000u32), (starts, 1), (starts + 40, u32::MAX), (last, u32::MAX)] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&word.to_le_bytes());
            fs::write(dir.join("zone_8.obs"), bad).unwrap();
            assert!(!Obstacles::load(&dir).has(8) && !Obstacles::load_paged(&dir).has(8), "{at}");
        }
        let (mut blocked, mut floors) = (0, 0);
        for step in 0..12_000 {
            let (x, z) = ((step % 217) as f32 - 4.0, (step * 7 % 219) as f32 - 5.0);
            let y = (step % 9) as f32;
            let (a, b) = ([x, y, z], [x + (step % 23) as f32 - 11.0, y + 0.3, z + (step % 5) as f32]);
            let hit = loaded.segment_blocked(7, a, b, 1.0, 1.8);
            assert_eq!(hit, paged.segment_blocked(7, a, b, 1.0, 1.8), "{a:?} {b:?}");
            let floor = loaded.surface_below(7, x, z, y, 3.0);
            assert_eq!(floor, paged.surface_below(7, x, z, y, 3.0));
            assert_eq!(
                loaded.dry_surface_below(7, x, z, y, 3.0),
                paged.dry_surface_below(7, x, z, y, 3.0)
            );
            assert_eq!(loaded.room_floor(7, a, 2.0), paged.room_floor(7, a, 2.0));
            blocked += usize::from(hit);
            floors += usize::from(floor.is_some());
        }
        assert!(blocked > 100 && floors > 100, "the walk met walls and decks");
        assert_eq!(paged.surface_below(7, f32::NAN, 1.0, 1.0, 3.0), None);
        let Some(Zone::Paged(zone)) = paged.zones.get(&7) else {
            panic!("zone 7 is paged")
        };
        let pages = zone.pages.lock().unwrap();
        assert!(!pages.failed && pages.kept <= KEPT_TRIANGLES);
        drop(pages);
        drop(paged);
        fs::remove_dir_all(&dir).unwrap();
    }
}
