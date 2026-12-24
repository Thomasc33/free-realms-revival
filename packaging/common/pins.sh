# shellcheck shell=bash disable=SC2034 # read by the scripts that source this file
# Every program these packages may download, with the SHA-256 it must have. Nothing here is taken
# from "latest": to move to a newer build, change the address and the hash together.

# Wine 11.0 for Linux, 64-bit with the new WoW64 mode: runs 32-bit programs without 32-bit libraries.
WINE_LINUX_URL='https://github.com/Kron4ek/Wine-Builds/releases/download/11.0/wine-11.0-amd64-wow64.tar.xz'
WINE_LINUX_SHA256='39574efa1132c3ca0d5c77dd2eddbe4a49cca0d6cc2c290ff4924493a1c40314'
WINE_LINUX_MB=73

# Wine 11.0 for macOS, the build Homebrew's wine-stable cask installed (that cask is now disabled).
WINE_MACOS_URL='https://github.com/Gcenx/macOS_Wine_builds/releases/download/11.0_1/wine-stable-11.0_1-macos-x64.tar.xz'
WINE_MACOS_SHA256='b50dc50ec7f41d58b115a6b685d4d1315ba3c797bd3aa0f49213f2703cb82388'
WINE_MACOS_MB=185

# EXPERIMENTAL, only with FRR_ARM64_WINE=1: Mach9 0.8.1, a Wine for Apple Silicon that needs no Rosetta 2. It
# brings the FEX x86 emulator and mtld3d (Direct3D 9 on Metal). Needs macOS 27. Sources of its parts:
# share/licenses/SOURCES.md inside.
WINE_MACOS_ARM64_URL='https://github.com/athei/mach9/releases/download/v0.8.1/wine-v0.8.1-macos-arm64.tar.xz'
WINE_MACOS_ARM64_SHA256='8919bf14223fe977c82be975122d651f3c5d4e9508d28d2f9ad1a7598b933a25'
WINE_MACOS_ARM64_MB=115

# EXPERIMENTAL, tests only (packaging/tests/linux-arm64.sh): Hangover 11.16, Wine with x86 emulators for Linux on ARM.
HANGOVER_NOBLE_URL='https://github.com/AndreRH/hangover/releases/download/hangover-11.16/hangover_11.16_ubuntu2404_noble_arm64.tar'
HANGOVER_NOBLE_SHA256='94611dad2b23978d35825a018c81b3947caaec174aa04c052849d37bc6a39e72'

# winetricks 20260125. It checks the SHA-256 of what it downloads from Microsoft itself.
WINETRICKS_URL='https://raw.githubusercontent.com/Winetricks/winetricks/20260125/src/winetricks'
WINETRICKS_SHA256='431f82fc74000e6c864409f1d8fb495d696c03928808e3e8acffc45179312a7b'

# Build time only (packaging/linux/build.sh).
APPIMAGETOOL_URL='https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage'
APPIMAGETOOL_SHA256='ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0'
APPIMAGE_RUNTIME_URL='https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64'
APPIMAGE_RUNTIME_SHA256='2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d'
