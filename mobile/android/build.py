#!/usr/bin/env python3
"""Build the Android app: python android/build.py [--check | --java | --test-download | --release]
Prints the path of the finished APK, signed with a debug key. The game's own files are never put into it.
--check only compiles, and tests what the download screen says. --java does that without the Rust part.
--test-download makes an app for tests whose download may come from a server on this computer (README.md).
--release makes an app for players, which nobody can debug. It is not signed: that takes the real key, which is not here.

  ANDROID_HOME        the Android SDK, with build-tools and a platform (default: ANDROID_SDK_ROOT)
  ANDROID_NDK_HOME    the NDK, r28 or newer (default: the newest one in the SDK's "ndk" folder)
  JAVA_HOME           a JDK, 17 or newer (default: the one on the PATH)
  CARGO_TARGET_DIR    where to build (default: mobile/target)
  FR_APPLICATION_ID   the app's id on the device (default: org.freerealmsrevival.client.dev)
  FR_ANDROID_KEYSTORE a debug keystore, made if it is missing (default: in the build folder). Android
                      only updates an app signed with the same key; otherwise it must go first, with its save.

It needs the Rust target aarch64-linux-android, and no Gradle."""
import os, re, shutil, struct, subprocess, sys, tomllib, zipfile
from pathlib import Path

TRIPLE, ABI, MIN_API, TARGET_API = "aarch64-linux-android", "arm64-v8a", 29, 36
NDK, PAGE = 28, 0x4000  # The first NDK that links for phones whose memory pages have 16 KB.
HERE = Path(__file__).resolve().parent
MOBILE = HERE.parent
HOMELESS = MOBILE.parent / "packaging" / "home_paths.py"
WINDOWS = os.name == "nt"
EXE = ".exe" if WINDOWS else ""
BAT = ".bat" if WINDOWS else ""


def run(*command, **more):
    subprocess.run([str(part) for part in command], check=True, stdout=sys.stderr, **more)


def number(path):
    return [int(part) for part in re.findall(r"\d+", path.name)]


def newest(folder, pattern="*"):
    """The one with the highest number in its name."""
    found = sorted((path for path in folder.glob(pattern) if path.is_dir()), key=number)
    return found[-1] if found else None


def tools():
    sdk = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT")
    if not sdk:
        sys.exit("Set ANDROID_HOME to the Android SDK.")
    sdk = Path(sdk)
    ndk = os.environ.get("ANDROID_NDK_HOME")
    ndk = Path(ndk) if ndk else newest(sdk / "ndk")
    build, platform = newest(sdk / "build-tools"), sdk / "platforms" / f"android-{TARGET_API}" / "android.jar"
    if ndk is None or build is None or not platform.is_file():
        sys.exit(f"The SDK needs build-tools, platforms;android-{TARGET_API} and an NDK (or set ANDROID_NDK_HOME).")
    revision = re.search(r"Pkg\.Revision\s*=\s*(\d+)", (ndk / "source.properties").read_text("utf-8"))
    if not revision or int(revision[1]) < NDK:
        sys.exit(f"{ndk} is not the NDK r{NDK} or newer.")
    llvm = next((ndk / "toolchains/llvm/prebuilt").glob("*/bin"))
    home = os.environ.get("JAVA_HOME")
    java = (lambda name: Path(home) / "bin" / (name + EXE)) if home else (lambda name: shutil.which(name) or sys.exit(f"no {name}: set JAVA_HOME"))
    return llvm, build, platform, java


def commit():
    """What the app is built from, for its screen "Licences"; "" outside a checkout."""
    git = lambda *command: subprocess.run(["git", *command], cwd=MOBILE.parent, check=True, capture_output=True, text=True).stdout.strip()
    try:
        return git("rev-parse", "HEAD") + ("-changed" if git("status", "--porcelain") else "")
    except (OSError, subprocess.CalledProcessError):
        return ""


def library(llvm, target, check, features):
    """The Rust client. `scripts` is off, so neither the scripts nor the staff commands are in it."""
    # Panic messages name source files. Where they are on this computer is nobody's business.
    rust = subprocess.run(["rustc", "--print", "sysroot"], check=True, capture_output=True, text=True, cwd=MOBILE).stdout.strip()
    hidden = {Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo"): "cargo", Path(rust): "rust", MOBILE.parent: "source"}
    hidden = {Path.home(): "~", **hidden}  # The last that fits counts.
    flags = [f"-Clink-arg=--target={TRIPLE}{MIN_API}", *(f"--remap-path-prefix={path}={name}" for path, name in hidden.items())]
    # Clang by its own name: the NDK's wrappers are batch files on Windows, with a short command line.
    env = os.environ | {
        "CARGO_TARGET_DIR": str(target),
        "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER": str(llvm / f"clang{EXE}"),
        "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags),
    }
    env.pop("FREEREALMS_COMMIT", None)
    if made_from := commit():
        env["FREEREALMS_COMMIT"] = made_from
    command = ["cargo", "check" if check else "rustc", "-p", "fr-app", "--lib", "--release", "--locked", "--target", TRIPLE]
    run(*command, *features, *([] if check else ["--crate-type", "cdylib"]), cwd=MOBILE, env=env)
    return target / TRIPLE / "release" / "libfr_app.so"


def fits(file):
    """Stop when the finished library does not fit every phone."""
    data = file.read_bytes()
    table, (size, count) = struct.unpack_from("<Q", data, 32)[0], struct.unpack_from("<HH", data, 54)
    headers = [struct.unpack_from("<II6Q", data, table + i * size) for i in range(count)]
    loads = [header[7] for header in headers if header[0] == 1]
    if not loads or any(align < PAGE for align in loads):
        sys.exit(f"The library is not made for memory pages of 16 KB: {[hex(align) for align in loads]}")


def main():
    if sys.argv[1:] not in ([], ["--check"], ["--java"], ["--test-download"], ["--release"]):
        sys.exit(__doc__)
    test, final = "--test-download" in sys.argv, "--release" in sys.argv
    check = bool(sys.argv[1:]) and not test and not final
    llvm, build, platform, java = tools()
    target = Path(os.environ.get("CARGO_TARGET_DIR") or MOBILE / "target").resolve()
    built = None if "--java" in sys.argv else library(llvm, target, check, ["--features", "test-sources"] if test else [])
    out = target / "android"
    work = out / "work"
    shutil.rmtree(work, ignore_errors=True)
    for name in ("classes", "java", "dex"):
        (work / name).mkdir(parents=True)

    # Resources and manifest.
    manifest = (HERE / "AndroidManifest.xml").read_text("utf-8")
    if test:
        # The server on this computer has no certificate.
        manifest = manifest.replace('usesCleartextTraffic="false"', 'usesCleartextTraffic="true"')
    (work / "AndroidManifest.xml").write_text(manifest, "utf-8")
    version = tomllib.loads((MOBILE / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    major, minor, patch = (int(part) for part in version.split("."))
    run(build / f"aapt2{EXE}", "compile", "--dir", HERE / "res", "-o", work / "res.zip")
    run(build / f"aapt2{EXE}", "link", "-I", platform, "--manifest", work / "AndroidManifest.xml", "--java", work / "java",
        "--rename-manifest-package", os.environ.get("FR_APPLICATION_ID") or "org.freerealmsrevival.client.dev",
        "--version-name", version, "--version-code", major * 10000 + minor * 100 + patch, *([] if final else ["--debug-mode"]),
        "-o", work / "app.apk", work / "res.zip")

    # Java.
    sources = sorted([*(HERE / "src").rglob("*.java"), *(work / "java").rglob("*.java")])
    run(java("javac"), "--release", "17", "-encoding", "UTF-8", "-Xlint:all,-options", "-Werror", "-classpath", platform,
        "-d", work / "classes", *sources)
    if check:
        tests = work / "tests"
        run(java("javac"), "--release", "17", "-classpath", work / "classes", "-d", tests, *(HERE / "test").rglob("*.java"))
        run(java("java"), "-classpath", os.pathsep.join(map(str, (work / "classes", tests))), "org.freerealmsrevival.client.WordsTest")
        shutil.rmtree(work)
        return
    # d8's own script takes no JDK but the one on the PATH.
    run(java("java"), "-cp", build / "lib" / "d8.jar", "com.android.tools.r8.D8", "--release" if final else "--debug", "--min-api", MIN_API, "--lib", platform,
        "--output", work / "dex", *sorted((work / "classes").rglob("*.class")))

    # The library goes in unpacked and aligned, so Android maps it straight from the APK.
    stripped = work / "libfr_app.so"
    run(llvm / f"llvm-strip{EXE}", "--strip-unneeded", "-o", stripped, built)
    fits(stripped)
    run(sys.executable, HOMELESS, stripped, work / "dex" / "classes.dex")
    with zipfile.ZipFile(work / "app.apk", "a", zipfile.ZIP_DEFLATED) as apk:
        apk.write(work / "dex" / "classes.dex", "classes.dex")
        apk.write(stripped, f"lib/{ABI}/libfr_app.so", zipfile.ZIP_STORED)
    run(build / f"zipalign{EXE}", "-f", "-P", "16", "4", work / "app.apk", work / "aligned.apk")

    if final:
        finished = out / "FreeRealms-unsigned.apk"
        shutil.move(work / "aligned.apk", finished)
        shutil.rmtree(work)
        print(finished)
        return
    keys = Path(os.environ.get("FR_ANDROID_KEYSTORE") or out / "debug.keystore")
    if not keys.exists():
        run(java("keytool"), "-genkeypair", "-keystore", keys, "-storepass", "android", "-keypass", "android", "-alias", "debug",
            "-dname", "CN=Debug", "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000")
    finished = out / ("FreeRealms-test-download.apk" if test else "FreeRealms-debug.apk")
    run(java("java"), "-jar", build / "lib" / "apksigner.jar", "sign", "--ks", keys, "--ks-pass", "pass:android",
        "--v4-signing-enabled", "false", "--out", finished, work / "aligned.apk")
    shutil.rmtree(work)
    print(finished)


if __name__ == "__main__":
    main()
