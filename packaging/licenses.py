"""Write the licence texts of everything inside each program: the Rust libraries of its Cargo.lock, and the other parts.

    python3 packaging/licenses.py [--check] [launcher] [server] [phone]

Without a name: every program that this checkout has. The files are packaging/licenses/THIRD-PARTY-LICENSES-NAME.txt and
are committed; the packages hold a copy. Run it after every change to a Cargo.lock. --check writes nothing and
fails when a file is missing or old. Both fail when a library has no licence, has one that is not accepted in
packaging/licenses/about.toml, or comes without the text. Needs cargo and cargo-about (CARGO_ABOUT names its
program; pins.sh has the version). Our own crates (AGPL-3.0-or-later, in this repository) are left out.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HERE = ROOT / "packaging" / "licenses"
DESKTOP = [f"{cpu}-{system}" for system in ("pc-windows-gnullvm", "unknown-linux-gnu", "apple-darwin")
           for cpu in ("x86_64", "aarch64")]
# {name: (its Cargo.toml, the computers it is for)}
PROGRAMS = {
    "launcher": ("launcher/Cargo.toml", DESKTOP),
    "server": ("prototype/osfr-tools/Cargo.toml", DESKTOP),
    "phone": ("mobile/app/Cargo.toml", ["aarch64-apple-ios", "aarch64-linux-android"]),
}
# Libraries published without their licence text: {file in upstream/, from the library's own repository: its libraries}.
# rust-dispatch has no such file anywhere, so that one is the MIT text with the author that its Cargo.toml names.
UPSTREAM = {
    "accesskit-apache": "accesskit_winit", "accesskit": "accesskit.*", "atspi": "atspi.*", "clipboard-win": "clipboard-win",
    "egui": "ecolor|eframe|egui.*|emath|epaint", "gilrs": "gilrs.*", "objc2": "objc2.*|objc-sys|block2|dispatch2",
    "profiling": "profiling", "rust-dispatch": "dispatch", "zune-image": "zune-.*",
    "android-ndk-rs": "ndk-context", "dasp": "dasp_.*", "jni": "jni|jni-macros", "jni-sys": "jni-sys.*",
    "ndk": "ndk|ndk-sys", "rspirv": "spirv",
}
MORE = {"epaint_default_fonts": "fonts/*.txt"}  # {library: licence files of the things inside it}
# What is not from Rust: {program: the texts, put together by hand from the official sources}. The phone app has none of these.
PARTS = {"launcher": ("parts-windows", "parts-installer", "parts-appimage"), "server": ("parts-windows",)}
# (Such a text, what it must name, where the version that we use is written.)
MINGW = ("parts-windows", "llvm-mingw {},", r"LLVM_MINGW: llvm-mingw-(\d+)-")
VERSIONS = [
    ("rust-std", "Rust {}:", r"RUSTUP_TOOLCHAIN: (\S+)", ".github/workflows/native-launchers.yml"),
    (*MINGW, ".github/workflows/release.yml"),
    (*MINGW, ".github/workflows/native-launchers.yml"),
    (*MINGW, ".github/workflows/package-server.yml"),
    ("parts-installer", "WiX {} ", r"WIX_VERSION: (\S+)", ".github/workflows/package-windows.yml"),
    ("parts-appimage", "runtime {},", r"type2-runtime/releases/download/(\d+)/", "packaging/common/pins.sh"),
]
LINE = "-" * 78


def fail(message):
    raise SystemExit(f"::error::{message}")


def read(path):
    return Path(path).read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")


def shipped(crate, *beginnings):
    folder = Path(crate["manifest_path"]).parent
    return sorted(path for path in folder.iterdir() if path.is_file() and path.name.lower().startswith(beginnings))


def missing_text(crate, licence):
    """The licence of a library for which cargo-about knows only the general wording, without its authors."""
    own = shipped(crate, "licen", "copying")
    named = [path for path in own if licence.split("-")[0].lower() in path.name.lower()]
    if own:
        return [read(path) for path in named or own]
    for name, crates in UPSTREAM.items():
        if re.fullmatch(crates, crate["name"]):
            return [read(HERE / "upstream" / f"{name}.txt")]
    fail(f"{crate['name']} {crate['version']} ({licence}) comes without its licence text. Put the text from "
         f"{crate['repository'] or 'its repository'} in packaging/licenses/upstream and name it in packaging/licenses.py.")


def libraries(manifest, targets):
    """What cargo-about finds, with a failure for every licence that about.toml does not accept."""
    with tempfile.TemporaryDirectory() as temp:
        out = Path(temp, "about.json")
        subprocess.run(["cargo", "fetch", "--locked", "--quiet", "--manifest-path", manifest], check=True)
        command = [os.environ.get("CARGO_ABOUT", "cargo-about"), "generate", "--offline", "--locked", "--fail",
                   "--format", "json", "--config", HERE / "about.toml", "--manifest-path", manifest, "--output-file", out]
        for target in targets:
            command += ["--target", target]
        if subprocess.run(command).returncode or not out.is_file():
            fail(f"{manifest}: a licence is unknown or not accepted; see above and packaging/licenses/about.toml")
        return json.loads(out.read_text(encoding="utf-8"))


def ours(crate):
    return crate["source"] is None and crate["license"] == "AGPL-3.0-or-later"


def render(name):
    path, targets = PROGRAMS[name]
    found = libraries(ROOT / path, targets)
    crates = [entry["package"] for entry in found["crates"] if not ours(entry["package"])]
    texts = {}  # the text without its spacing: (the text, the libraries it is for)

    def add(text, crate):
        texts.setdefault(" ".join(text.split()), (text.strip("\n"), set()))[1].add(f"{crate['name']} {crate['version']}")

    for licence in found["licenses"]:
        for crate in (user["crate"] for user in licence["used_by"] if not ours(user["crate"])):
            for text in [licence["text"].replace("\r\n", "\n")] if licence["source_path"] else missing_text(crate, licence["id"]):
                add(text, crate)
    for crate in crates:
        inside = Path(crate["manifest_path"]).parent.glob(MORE[crate["name"]]) if crate["name"] in MORE else ()
        for notice in (*shipped(crate, "notice", "copyright", "thirdparty"), *sorted(inside)):
            add(read(notice), crate)
    covered = set().union(*(users for _, users in texts.values()))
    for crate in crates:
        if f"{crate['name']} {crate['version']}" not in covered:
            fail(f"{crate['name']} {crate['version']} has no licence text")
    listed = sorted({f"{crate['name']} {crate['version']}: {crate['license'] or 'see below'}. "
                     f"https://crates.io/crates/{crate['name']}/{crate['version']}" for crate in crates})
    out = [f"The {name} of Free Realms Revival contains the Rust libraries below, on one kind of computer or another.\n"
           "Each stays under its own licence; the texts follow the list, and then those of the parts that are not in the list. The project's own licence is AGPL-3.0-or-later.\n"
           "Written by packaging/licenses.py. Do not edit.\n", "\n".join(listed) + "\n"]
    for text, users in sorted(texts.values(), key=lambda entry: (sorted(entry[1]), entry[0])):
        out.append(f"{LINE}\n{', '.join(sorted(users))}\n{LINE}\n\n{text}\n")
    return "\n".join(out + [f"{LINE}\n{read(HERE / f'{part}.txt')}" for part in ("rust-std", *PARTS.get(name, ()))])


def check_other_sources():
    """What the lock files do not show: the versions of the other parts, and the two web services, which use no library."""
    for name, says, pattern, file in VERSIONS:
        used = set(re.findall(pattern, read(ROOT / file)))
        if len(used) != 1 or says.format(*used) not in read(HERE / f"{name}.txt"):
            fail(f"{name}.txt is not for the version in {file}: {', '.join(sorted(used))}. Update the texts in it too.")
    for service in ("identity", "relay"):
        if "dependencies" in json.loads(read(ROOT / service / "package.json")):
            fail(f"{service} uses libraries now: its licences need a file too")


def main(arguments):
    check = "--check" in arguments
    names = [name for name in arguments if name != "--check"]
    if any(name not in PROGRAMS for name in names):
        raise SystemExit(__doc__)
    check_other_sources()
    old = []
    for name in names or [name for name, (path, _) in PROGRAMS.items() if (ROOT / path).is_file()]:
        file = HERE / f"THIRD-PARTY-LICENSES-{name}.txt"
        text = render(name)
        if not check:
            file.write_text(text, encoding="utf-8", newline="\n")
        elif not file.is_file() or read(file) != text:
            old.append(file.name)
        print(f"{file.name}: {len(text):,} characters")
    if old:
        fail(f"missing or not of these lock files: {', '.join(old)}. Run python3 packaging/licenses.py and commit.")


if __name__ == "__main__":
    main(sys.argv[1:])
