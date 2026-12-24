# shellcheck shell=bash disable=SC2034 # read by the scripts that source this file
# Every program that the launcher or the builds may download, with the SHA-256 it must have. Nothing here is taken
# from "latest": to move to a newer build, change the address and the hash together. The three Wines are also in
# launcher/src/wine.rs, which does the download; a test there compares them.

# Wine 11.0 for Linux, 64-bit with the new WoW64 mode: runs 32-bit programs without 32-bit libraries.
WINE_LINUX_URL='https://github.com/Kron4ek/Wine-Builds/releases/download/11.0/wine-11.0-amd64-wow64.tar.xz'
WINE_LINUX_SHA256='39574efa1132c3ca0d5c77dd2eddbe4a49cca0d6cc2c290ff4924493a1c40314'
WINE_LINUX_MB=73

# Wine 11.0 for macOS, the build Homebrew's wine-stable cask installed (that cask is now disabled).
WINE_MACOS_URL='https://github.com/Gcenx/macOS_Wine_builds/releases/download/11.0_1/wine-stable-11.0_1-macos-x64.tar.xz'
WINE_MACOS_SHA256='b50dc50ec7f41d58b115a6b685d4d1315ba3c797bd3aa0f49213f2703cb82388'
WINE_MACOS_MB=185

# Mach9 0.8.1, a Wine for Apple Silicon that needs no Rosetta 2: the first choice on macOS 27 and later. It
# brings the FEX x86 emulator and mtld3d (Direct3D 9 on Metal). Needs macOS 27. Sources of its parts:
# share/licenses/SOURCES.md inside.
WINE_MACOS_ARM64_URL='https://github.com/athei/mach9/releases/download/v0.8.1/wine-v0.8.1-macos-arm64.tar.xz'
WINE_MACOS_ARM64_SHA256='8919bf14223fe977c82be975122d651f3c5d4e9508d28d2f9ad1a7598b933a25'
WINE_MACOS_ARM64_MB=115

# Checks only (packaging/tests/licenses.sh): cargo-about finds the licences of the Rust libraries. This one is for a Linux PC;
# on another computer: cargo install cargo-about --locked --version 0.9.3
CARGO_ABOUT_URL='https://github.com/EmbarkStudios/cargo-about/releases/download/0.9.3/cargo-about-0.9.3-x86_64-unknown-linux-musl.tar.gz'
CARGO_ABOUT_SHA256='3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4'

# Build time only (packaging/linux/build.sh). The tool runs on a PC and makes the AppImages for both processors.
APPIMAGETOOL_URL='https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage'
APPIMAGETOOL_SHA256='ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0'
APPIMAGE_RUNTIME_X86_64_URL='https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64'
APPIMAGE_RUNTIME_X86_64_SHA256='2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d'
APPIMAGE_RUNTIME_AARCH64_URL='https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-aarch64'
APPIMAGE_RUNTIME_AARCH64_SHA256='00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444'
# The source of that runtime and of the two libraries it brings, for our release (packaging/linux/build-runtime-source.sh).
# The versions of the libraries are those in its scripts/common/install-dependencies.sh.
APPIMAGE_RUNTIME_SOURCE_URL='https://github.com/AppImage/type2-runtime/archive/refs/tags/20251108.tar.gz'
APPIMAGE_RUNTIME_SOURCE_SHA256='4c4f6df4647c9f01f871d7edd3716d8aeeffda9d22ffbebe3fccd95a6ab52c95'
LIBFUSE_SOURCE_URL='https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz'
LIBFUSE_SOURCE_SHA256='70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0'
SQUASHFUSE_SOURCE_URL='https://github.com/vasi/squashfuse/archive/0.5.2.tar.gz'
SQUASHFUSE_SOURCE_SHA256='db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3'
