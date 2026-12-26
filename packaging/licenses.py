"""Write the licence texts of everything inside each program: the Rust libraries of its Cargo.lock, and the other parts.

    python3 packaging/licenses.py [--check] [launcher] [server] [phone]

Without a name: every program that this checkout has. The files are packaging/licenses/THIRD-PARTY-LICENSES-NAME.txt and
are committed; the packages hold a copy. Run it after every change to a Cargo.lock. --check writes nothing and
fails when a file is missing or old. Both fail when a library has no licence, has one that is not accepted in
packaging/licenses/about.toml, or comes without the text. Needs cargo and cargo-about (CARGO_ABOUT names its
program; pins.sh has the version). Our own crates (AGPL-3.0-or-later, in this repository) are left out.
Fonts, pictures, sounds and other files that are built in must stand in packaging/licenses/embedded.toml.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib
from fnmatch import fnmatchcase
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
# rust-dispatch and intl_pluralrules have no such file anywhere: theirs is the MIT text with the authors that their Cargo.toml names.
UPSTREAM = {
    "accesskit-apache": "accesskit_winit", "accesskit": "accesskit.*", "atspi": "atspi.*", "clipboard-win": "clipboard-win",
    "egui": "ecolor|eframe|egui.*|emath|epaint", "gilrs": "gilrs.*", "objc2": "objc2.*|objc-sys|block2|dispatch2",
    "profiling": "profiling", "rust-dispatch": "dispatch", "zune-image": "zune-.*",
    "android-ndk-rs": "ndk-context", "dasp": "dasp_.*", "jni": "jni|jni-macros", "jni-sys": "jni-sys.*",
    "ndk": "ndk|ndk-sys", "rspirv": "spirv", "bitter": "bitter", "fluent-langneg": "fluent-langneg",
    "fluent-templates": "fluent-template-macros", "gc-arena": "gc-arena-derive", "intl-pluralrules": "intl_pluralrules", "lyon": "lyon.*",
}
MORE = {"epaint_default_fonts": "fonts/*.txt"}  # {library: licence files of the things inside it}
# What is not from Rust: {program: the texts, put together by hand from the official sources}. The phone app has none of these.
PARTS = {"launcher": ("parts-windows", "parts-installer", "parts-appimage"), "server": ("parts-windows",)}
# (Such a text, what it must name, where the version that we use is written.)
MINGW = ("parts-windows", "llvm-mingw {},", r"LLVM_MINGW: llvm-mingw-(\d+)-")
VERSIONS = [
    ("rust-std", "Rust {}:", r"RUSTUP_TOOLCHAIN: (\S+)", ".github/workflows/native-launchers.yml"),
    (*MINGW, ".github/workflows/build-windows.yml"),
    (*MINGW, ".github/workflows/native-launchers.yml"),
    (*MINGW, ".github/workflows/package-server.yml"),
    ("parts-installer", "Inno Setup {} ", r"INNO_VERSION: (\S+)", ".github/workflows/package-windows.yml"),
    ("parts-installer", "WiX {} ", r"WIX_VERSION: (\S+)", ".github/workflows/package-windows.yml"),
    ("parts-appimage", "runtime {},", r"type2-runtime/(?:releases/download|archive/refs/tags)/(\d+)", "packaging/common/pins.sh"),
    ("parts-appimage", "libfuse {},", r"/fuse-([\d.]+)\.tar", "packaging/common/pins.sh"),
    ("parts-appimage", "squashfuse {} ", r"squashfuse/archive/([\d.]+)\.tar", "packaging/common/pins.sh"),
]
# Where a program's own files and those of its packages are. The files of its Rust source that say what else it holds are there too.
FOLDERS = {
    "launcher": ("launcher", "playcount", "savesync", "tools/client-fixes", "tools/fr-models", "packaging/icon", "packaging/windows/art"),
    "server": ("prototype/osfr-tools", "packaging/linux/server", "packaging/macos/server"),
    "phone": ("mobile",),
}
CODE = {".rs", ".toml", ".lock", ".md", ".py", ".ps1", ".sh", ""}  # never built in as they are, unless the source names them
FONTS = {".ttf", ".otf", ".ttc", ".woff", ".woff2"}
MEDIA = FONTS | set(".png .jpg .jpeg .gif .webp .bmp .ico .icns .svg .tga .dds .avif .mp3 .ogg .wav "
            ".flac .m4a .opus .mid .mp4 .mjpg .webm .mov .swf .gfx .glb .gltf .obj .fbx".split())
# How such files begin, for one with another name.
# TrueType: 0x00010000, the number of tables n, and 16 times the largest power of two in n.
FONT_STARTS = tuple(b"\0\1\0\0" + n.to_bytes(2, "big") + (8 << n.bit_length()).to_bytes(2, "big") for n in range(1, 64)) + (
    b"OTTO", b"true\0", b"ttcf", b"wOFF", b"wOF2")
MEDIA_STARTS = FONT_STARTS + (b"\x89PNG", b"\xff\xd8\xff", b"GIF8", b"RIFF", b"OggS", b"ID3", b"\xff\xfb", b"\xff\xf3", b"fLaC", b"DDS ",
                              b"FWS", b"CWS", b"GFX", b"CFX", b"glTF")
INCLUDED = re.compile(r'include_(?:bytes|str)!\(\s*"([^"]+)"')
LINE = "-" * 78


def fail(message):
    raise SystemExit(f"::error::{message}")


def read(path):
    return Path(path).read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")


def shipped(crate, *beginnings):
    return beside(Path(crate["manifest_path"]).parent, *beginnings)


def beside(folder, *beginnings):
    return sorted(path for path in folder.iterdir() if path.is_file() and path.name.lower().startswith(beginnings))


def missing_text(crate, licence):
    """The licence of a library for which cargo-about knows only the general wording, without its authors."""
    own = shipped(crate, "licen", "copying")
    if not own and (crate["source"] or "").startswith("git+"):
        # A part of a repository that keeps its licence at the top: .../checkouts/NAME/COMMIT.
        top = next(folder for folder in Path(crate["manifest_path"]).parents if folder.parent.parent.name == "checkouts")
        own = beside(top, "licen", "copying")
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


def looks_like(file, endings, starts):
    if Path(file).suffix.lower() in endings:
        return True
    if not (ROOT / file).is_file():
        return False
    with open(ROOT / file, "rb") as data:
        return data.read(8).startswith(starts)


def embedded(name):
    """The texts for what is in the program besides libraries. Fails for a file that nobody has looked at."""
    groups = tomllib.loads(read(HERE / "embedded.toml"))[name]
    tracked = subprocess.run(["git", "ls-files", "-z", "--", *FOLDERS[name]], cwd=ROOT, check=True, capture_output=True)
    found = set()
    for file in filter(None, tracked.stdout.decode().split("\0")):
        path = Path(file)
        if path.suffix.lower() not in CODE or looks_like(file, MEDIA, MEDIA_STARTS):
            found.add(file)
        elif path.suffix == ".rs" and "tests" not in path.parts:  # test programs are not shipped
            for other in INCLUDED.findall(read(ROOT / file)):
                target = Path(os.path.normpath((ROOT / file).parent / other))
                if target.suffix != ".rs":
                    found.add(target.relative_to(ROOT).as_posix())
    names = {pattern for group in groups for pattern in group["files"]}
    unknown = sorted(file for file in found if file not in names and (
        looks_like(file, MEDIA, MEDIA_STARTS) or not any(fnmatchcase(file, pattern) for pattern in names)))
    if unknown:
        fail(f"the {name} may hold these, and packaging/licenses/embedded.toml does not say whose they are: {', '.join(unknown)}")
    for group in groups:
        if "text" in group:
            continue
        if any(looks_like(file, FONTS, FONT_STARTS) for file in group["files"]):
            fail(f"packaging/licenses/embedded.toml names a font without its licence text: {group['what']}")
        if "no_text" not in group and any(looks_like(file, MEDIA, MEDIA_STARTS) for file in group["files"]):
            fail(f"packaging/licenses/embedded.toml needs text, or no_text with the reason, for: {group['what']}")
    return [f"{LINE}\n{group['what']}\n{LINE}\n\n{read(ROOT / group['text']).strip()}\n" for group in groups if "text" in group]


def source(crate):
    """Where the code of a library came from."""
    address, _, commit = (crate["source"] or "").removeprefix("git+").partition("#")
    if commit:
        return f"{address.partition('?')[0].removesuffix('.git')}/tree/{commit}"
    return f"https://crates.io/crates/{crate['name']}/{crate['version']}"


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
    listed = sorted({f"{crate['name']} {crate['version']}: {crate['license'] or 'see below'}. {source(crate)}" for crate in crates})
    out = [f"The {'phone game' if name == 'phone' else name} of Free Realms Revival contains the Rust libraries below, on one kind of computer or another.\n"
           "Each stays under its own licence; the texts follow the list, and then those of the parts that are not in the list. The project's own licence is AGPL-3.0-or-later.\n"
           "Written by packaging/licenses.py. Do not edit.\n", "\n".join(listed) + "\n"]
    for text, users in sorted(texts.values(), key=lambda entry: (sorted(entry[1]), entry[0])):
        out.append(f"{LINE}\n{', '.join(sorted(users))}\n{LINE}\n\n{text}\n")
    return "\n".join(out + embedded(name) + [f"{LINE}\n{read(HERE / f'{part}.txt')}" for part in ("rust-std", *PARTS.get(name, ()))])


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
