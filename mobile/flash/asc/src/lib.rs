//! Stands in for Ruffle's `tools/asc`, which runs a Java program to compile Ruffle's ActionScript 3
//! library. `playerglobal.abc` is that program's output, made from Ruffle's own sources (MIT or
//! Apache-2.0) at the revision in `flash/Cargo.toml`. README.md says how to make it again.
use std::{
    fs,
    path::{Path, PathBuf},
};

const LIBRARY: &[u8] = include_bytes!("../playerglobal.abc");
/// `fingerprint` of the sources it was made from.
const SOURCES: u64 = 0x2781_7a3b_2186_5674;

pub struct AscConfig(Vec<String>);

impl AscConfig {
    pub fn new<I: IntoIterator<Item = A>, A: Into<String>>(args: I) -> Self {
        Self(args.into_iter().map(Into::into).collect())
    }

    pub fn custom_main_class<S: Into<String>>(&mut self, _: S) -> &mut Self {
        self
    }

    pub fn working_directory<P: Into<PathBuf>>(&mut self, _: P) -> &mut Self {
        self
    }
}

/// FNV-1a over names and contents, in order. Without carriage returns: a checkout may add them.
fn fingerprint(folder: &Path) -> std::io::Result<u64> {
    let (mut files, mut folders) = (Vec::new(), vec![folder.to_path_buf()]);
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(next)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|end| end == "as") {
                let name = path.strip_prefix(folder).unwrap_or(&path).to_string_lossy().replace('\\', "/");
                files.push((name, path));
            }
        }
    }
    files.sort();
    let mut sum = 0xcbf2_9ce4_8422_2325_u64;
    for (name, path) in files {
        for byte in name.into_bytes().into_iter().chain(fs::read(path)?).filter(|&byte| byte != b'\r') {
            sum = (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    Ok(sum)
}

/// What the real one leaves in `-outdir`: the library, and two files that Ruffle deletes.
pub fn run_asc(AscConfig(args): AscConfig) -> anyhow::Result<()> {
    let after = |option: &str| args.iter().skip_while(|arg| *arg != option).nth(1);
    let (Some(out), Some(sources)) = (after("-outdir"), args.last().and_then(|main| Path::new(main).parent())) else {
        anyhow::bail!("asc: Ruffle calls it in a new way; see mobile/flash/README.md");
    };
    let found = fingerprint(sources)?;
    if found != SOURCES {
        anyhow::bail!("asc: Ruffle's library has changed ({found:#x}); mobile/flash/README.md says how to renew it");
    }
    let out = Path::new(out);
    fs::write(out.join("playerglobal_avm2.abc"), LIBRARY)?;
    fs::write(out.join("playerglobal_avm2.cpp"), "")?;
    fs::write(out.join("playerglobal_avm2.h"), "")?;
    Ok(())
}
