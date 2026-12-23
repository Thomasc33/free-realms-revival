//! The index maps two ordered partitions of one byte stream (files and chunks).
//! Only one decoded chunk is cached, including across adjacent small files.
use super::*;

const BASE: &str = "https://pub-f0b656c4b01b48439bebf20f98ac0e83.r2.dev/client/v1";
const PIN: &str = "47f50c9f17da31885be9244029fbe94028a83a1fbef27b969bdea37ba2892335";
const BLOCK: usize = 8 << 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Index {
    version: u32,
    files: Vec<Entry>,
    chunks: Vec<Chunk>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chunk {
    key: String,
    size: usize,
    zlib: bool,
    sha256: String,
}

fn parse_index(bytes: &[u8], pin: &str) -> Result<Index> {
    if sha256(bytes)? != pin {
        return Err("Client index failed its SHA-256 check.".into());
    }
    let index: Index = serde_json::from_slice(bytes).map_err(|_| "Invalid client index.")?;
    check(&index.files, &CLIENT_LIMITS)?;
    if index.version != 1
        || index
            .files
            .iter()
            .any(|f| crate::welcome::is_override(&f.path))
        || index.chunks.iter().any(|c| {
            !(1..=BLOCK).contains(&c.size) || !valid_hash(&c.key) || !valid_hash(&c.sha256)
        })
        || index.chunks.iter().map(|c| c.size as u64).sum::<u64>()
            != index.files.iter().map(|f| f.size).sum::<u64>()
    {
        return Err("Invalid client chunk layout.".into());
    }
    Ok(index)
}

impl Chunk {
    fn decode(&self, body: Vec<u8>) -> Result<Vec<u8>> {
        if body.len() > BLOCK || sha256(&body)? != self.key {
            return Err("Damaged client download.".into());
        }
        let raw = if self.zlib {
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&body, self.size)
                .map_err(|_| "Invalid compressed client chunk.")?
        } else {
            body
        };
        if raw.len() != self.size || sha256(&raw)? != self.sha256 {
            return Err("Client chunk failed verification.".into());
        }
        Ok(raw)
    }

    fn reuse(&self, file: &mut File, at: u64) -> Result<bool> {
        file.seek(SeekFrom::Start(at)).map_err(io_error)?;
        let mut data = vec![0; self.size];
        Ok(file.read_exact(&mut data).is_ok() && sha256(&data)? == self.sha256)
    }
}

pub(super) fn load(cancel: &AtomicBool, empty: bool) -> Result<Option<Index>> {
    let url = Url::parse(&format!("{BASE}/{PIN}.json"))?;
    for attempt in 0..3 {
        cancelled(cancel)?;
        match fetch_bytes(&url, MANIFEST_LIMIT, cancel) {
            Ok(bytes) => return parse_index(&bytes, PIN).map(Some),
            Err(_) if attempt < 2 => backoff(attempt, cancel)?,
            Err(e) => {
                cancelled(cancel)?;
                // Legacy pack assembly deletes partial packs and assigns different pack numbers.
                if !empty {
                    return Err(format!(
                        "Could not load the client index. Resume to retry. {e}"
                    ));
                }
                log::warn!("R2 index unavailable, using legacy client mirrors: {e}");
            }
        }
    }
    Ok(None)
}

fn fetch_chunk(key: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let url = Url::parse(&format!("{BASE}/chunks/{key}"))?;
    fetch_optional(&url, BLOCK as u64, Duration::from_secs(180), cancel)?
        .ok_or_else(|| "Missing client chunk.".into())
}

pub(super) fn install_index(
    root: &Path,
    index: &Index,
    cancel: &AtomicBool,
    progress: impl FnMut(&Progress),
) -> Result<PatchReport> {
    install_from(root, index, cancel, progress, |key| {
        fetch_chunk(key, cancel)
    })
}

fn install_from(
    root: &Path,
    index: &Index,
    cancel: &AtomicBool,
    mut progress: impl FnMut(&Progress),
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<PatchReport> {
    for file in &index.files {
        cancelled(cancel)?;
        target(root, &file.path)?;
        target(root, &format!("{}{PART}", file.path))?;
    }
    let mut status = Progress {
        files_total: index.files.len(),
        bytes_total: index.files.iter().map(|f| f.size).sum(),
        ..Default::default()
    };
    let mut report = PatchReport::default();
    let mut cursor = 0;
    let mut offset = 0;
    let mut cached = Vec::new();
    for entry in &index.files {
        cancelled(cancel)?;
        status.phase = "Verifying";
        status.current_file.clone_from(&entry.path);
        progress(&status);
        let dest = target(root, &entry.path)?;
        let name = format!("{}{PART}", entry.path);
        let partial = target(root, &name)?;
        let mut output = if matches(&dest, entry, cancel)? {
            None
        } else {
            Some(
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&partial)
                    .map_err(io_error)?,
            )
        };
        let mut old = output.as_ref().and_then(|_| File::open(&dest).ok());
        let mut pos = 0;
        while pos < entry.size {
            cancelled(cancel)?;
            let chunk = &index.chunks[cursor];
            let n = (chunk.size - offset).min((entry.size - pos) as usize);
            if let Some(file) = &mut output {
                let whole = n == chunk.size;
                if !(whole && chunk.reuse(file, pos)?) {
                    file.seek(SeekFrom::Start(pos)).map_err(io_error)?;
                    if whole
                        && let Some(source) = &mut old
                        && chunk.reuse(source, pos)?
                    {
                        source.seek(SeekFrom::Start(pos)).map_err(io_error)?;
                        std::io::copy(&mut source.take(n as u64), file).map_err(io_error)?;
                    } else {
                        if cached.is_empty() {
                            status.phase = "Downloading";
                            progress(&status);
                            for attempt in 0..3 {
                                cancelled(cancel)?;
                                match fetch(&chunk.key).and_then(|body| {
                                    report.bytes_downloaded += body.len() as u64;
                                    chunk.decode(body)
                                }) {
                                    Ok(data) => {
                                        cached = data;
                                        break;
                                    }
                                    Err(e) if attempt == 2 => return Err(e),
                                    Err(_) => backoff(attempt, cancel)?,
                                }
                            }
                        }
                        file.write_all(&cached[offset..offset + n])
                            .map_err(io_error)?;
                    }
                }
            }
            offset += n;
            if offset == chunk.size {
                cursor += 1;
                offset = 0;
                cached.clear();
            }
            pos += n as u64;
            status.bytes_done += n as u64;
            progress(&status);
        }
        drop(old);
        if let Some(mut file) = output {
            file.set_len(entry.size).map_err(io_error)?;
            file.rewind().map_err(io_error)?;
            if !verified(&mut file, entry, cancel)? {
                return Err(format!("Client file failed verification: {}", entry.path));
            }
            file.sync_all().map_err(io_error)?;
            drop(file);
            cancelled(cancel)?;
            fs::rename(target(root, &name)?, target(root, &entry.path)?).map_err(io_error)?;
            report.files_downloaded += 1;
        }
        status.files_done += 1;
        progress(&status);
    }
    status.phase = "Ready";
    status.current_file.clear();
    progress(&status);
    report.includes_assets = true;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires public R2 access"]
    fn live_snapshot() {
        let cancel = AtomicBool::new(false);
        let index = load(&cancel, false).unwrap().unwrap();
        for compressed in [false, true] {
            let chunk = index.chunks.iter().find(|c| c.zlib == compressed).unwrap();
            chunk
                .decode(fetch_chunk(&chunk.key, &cancel).unwrap())
                .unwrap();
        }
    }

    fn folder(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("osfr-r2-{label}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        root(&dir).unwrap()
    }

    fn sample() -> (Vec<u8>, Vec<Vec<u8>>) {
        let data = [b"abc".as_slice(), b"def", b"ghi"];
        let bodies = vec![
            miniz_oxide::deflate::compress_to_vec_zlib(data[0], 3),
            data[1].to_vec(),
            data[2].to_vec(),
        ];
        let chunks: Vec<_> = data
            .iter()
            .enumerate()
            .map(|(i, raw)| {
                serde_json::json!({
                    "key": sha256(&bodies[i]).unwrap(), "sha256": sha256(raw).unwrap(),
                    "size": raw.len(), "zlib": i == 0
                })
            })
            .collect();
        let index = serde_json::json!({"version":1,"chunks":chunks,"files":[
            {"path":"a","size":1,"sha256":sha256(b"a").unwrap()},
            {"path":"sub/b","size":2,"sha256":sha256(b"bc").unwrap()},
            {"path":"c.pack","size":6,"sha256":sha256(b"defghi").unwrap()}
        ]});
        (serde_json::to_vec(&index).unwrap(), bodies)
    }

    #[test]
    fn rejects_invalid_layout_pin_and_compressed_data() {
        let (bytes, bodies) = sample();
        assert!(parse_index(&bytes, PIN).is_err());
        let mut index = parse_index(&bytes, &sha256(&bytes).unwrap()).unwrap();
        assert!(index.chunks[0].decode(vec![1]).is_err());
        index.chunks[0].size = 2;
        assert!(index.chunks[0].decode(bodies[0].clone()).is_err());
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        value["chunks"][0]["size"] = 2.into();
        let bad = serde_json::to_vec(&value).unwrap();
        assert!(parse_index(&bad, &sha256(&bad).unwrap()).is_err());
    }

    #[test]
    fn bundles_resumes_and_repairs_only_missing_chunks() {
        let dir = folder("repair");
        let cancel = AtomicBool::new(false);
        let (bytes, bodies) = sample();
        let index = parse_index(&bytes, &sha256(&bytes).unwrap()).unwrap();
        let mut calls = 0;
        fs::write(dir.join("c.pack"), b"oldold").unwrap();
        assert!(
            install_from(
                &dir,
                &index,
                &cancel,
                |_| {},
                |_| {
                    calls += 1;
                    if calls == 2 {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    Ok(bodies[calls - 1].clone())
                }
            )
            .is_err()
        );
        assert_eq!(fs::read(dir.join("sub/b")).unwrap(), b"bc");
        assert_eq!(fs::read(dir.join("c.pack")).unwrap(), b"oldold");
        cancel.store(false, Ordering::Relaxed);
        for _ in 0..2 {
            let report = install_from(
                &dir,
                &index,
                &cancel,
                |_| {},
                |key| {
                    assert_eq!(key, index.chunks[2].key);
                    Ok(bodies[2].clone())
                },
            )
            .unwrap();
            assert_eq!(report.bytes_downloaded, 3);
            assert_eq!(fs::read(dir.join("c.pack")).unwrap(), b"defghi");
            fs::write(dir.join("c.pack"), b"defxxx").unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "requires a staged snapshot and 5 GB of scratch space"]
    fn staged_snapshot_round_trip() {
        let path = PathBuf::from(std::env::var_os("OSFR_R2_STAGE").unwrap());
        let index = parse_index(&fs::read(path.join(format!("{PIN}.json"))).unwrap(), PIN).unwrap();
        let dir = folder("snapshot");
        let cancel = AtomicBool::new(false);
        let report = install_from(
            &dir,
            &index,
            &cancel,
            |_| {},
            |key| fs::read(path.join("chunks").join(key)).map_err(io_error),
        )
        .unwrap();
        assert_eq!(report.files_downloaded, index.files.len());
        assert!(crate::fill::installed(&dir));
        assert!(dir.join("FreeRealms.exe").is_file());
        install_from(
            &dir,
            &index,
            &cancel,
            |_| {},
            |_| panic!("unexpected download"),
        )
        .unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
