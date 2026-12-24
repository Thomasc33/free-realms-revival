#!/bin/bash
# Build free-realms-server-macos-universal.zip on a Mac: one program for Apple Silicon and Intel.
# Usage: packaging/macos/build-server.sh VERSION OUTPUT-FOLDER
# Needs Apple's command line tools, Rust, and a python3 with "cryptography" (PYTHON names another one).
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
if [ $# -ne 2 ] || ! [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Usage: $0 VERSION(x.y.z) OUTPUT-FOLDER" >&2
    exit 2
fi
version="$1"
mkdir -p "$2"
out="$(cd "$2" && pwd)"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cd "$repo/prototype/osfr-tools"
target="${CARGO_TARGET_DIR:-target}"
export MACOSX_DEPLOYMENT_TARGET=11.0 OSFR_RELEASE_VERSION="$version"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~" # no path of this computer in the programs
cargo "+${RUST_TOOLCHAIN:-1.99.0}" build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin \
    --bin freerealms-server --bin osfr-gateway --bin osfr-login --bin osfr-account
for name in freerealms-server osfr-gateway osfr-login osfr-account; do
    lipo -create -output "$work/$name" "$target/aarch64-apple-darwin/release/$name" "$target/x86_64-apple-darwin/release/$name"
    strip "$work/$name"
    codesign --force --sign - "$work/$name" # ad hoc: Apple Silicon starts nothing without a signature
    codesign --verify --strict "$work/$name"
done
cd "$repo"
"${PYTHON:-python3}" packaging/server_zip.py --version "$version" --programs "$work" --out "$out/free-realms-server-macos-universal.zip"
