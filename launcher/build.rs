#[path = "build_icon.rs"]
mod build_icon;

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=LAUNCHER_FLIGHT");
    // The moving scenery behind the window; `assets/ui/backdrop.png` works here too, as a still.
    // Index once at build time, not on every launch.
    let path = env::var_os("LAUNCHER_FLIGHT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets/ui/flight.mjpg"));
    let path = path.canonicalize().expect("missing launcher backdrop");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rustc-env=BACKDROP_PATH={}", path.display());
    let bytes = fs::read(path).expect("read launcher backdrop");
    let mut offsets = vec![0];
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        offsets.push(bytes.len());
    } else {
        // The supplied ffmpeg export is a sequence of metadata-free JPEGs.
        for (i, pair) in bytes.windows(2).enumerate() {
            if pair == [0xff, 0xd9] {
                assert!(bytes[*offsets.last().unwrap()..].starts_with(&[0xff, 0xd8]), "invalid MJPEG frame");
                offsets.push(i + 2);
            }
        }
        assert!(offsets.len() > 1 && offsets.last() == Some(&bytes.len()), "empty or truncated MJPEG");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("frame_offsets.rs"), format!("&{offsets:?}")).unwrap();

    // The exe icon. Without the repository's packaging folder the build goes on without it.
    let icon = "../packaging/icon/icon.ico";
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed=build_icon.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        match fs::read(icon).ok().and_then(|ico| build_icon::object(&ico, &arch)) {
            Some(object) => {
                let path = out.join("icon.o");
                fs::write(&path, object).unwrap();
                println!("cargo:rustc-link-arg-bins={}", path.display());
            }
            None => println!("cargo:warning=no {icon}: the launcher exe gets no icon"),
        }
    }
}
