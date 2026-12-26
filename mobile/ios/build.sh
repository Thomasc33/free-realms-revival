#!/bin/sh
# Build the iOS app: ios/build.sh simulator | device | archive
# Prints the path of the finished FreeRealms.app, or of the FreeRealms.xcarchive for App Store Connect, which only a
# committed state makes. The game's own files are never put into it, only pictures
# recorded in it (site/assets/game).
#   CARGO_TARGET_DIR   where to build (default: mobile/target); an archive in "archive" there, from nothing
#   FR_TEAM_ID         Apple team that signs a device build or an archive; without it that is unsigned
#   FR_BUNDLE_ID       bundle identifier, for a team that cannot use the default one
#   FR_BUILD_NUMBER    the build's number, higher for each upload (default: 1)
set -eu
case "${1:-}" in
    simulator) triple=aarch64-apple-ios-sim sdk=iphonesimulator features=scripts ;;
    device | archive) triple=aarch64-apple-ios sdk=iphoneos features= ;;
    *) sed -n '2,10p' "$0" >&2; exit 2 ;;
esac
made=$1
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/../target}
mkdir -p "$target"
target=$(cd "$target" && pwd)
if [ "$made" = archive ]; then
    # From nothing: in a folder that another checkout built in, Cargo can take that one's parts for these.
    target="$target/archive"
    rm -rf "${target:?}"
    mkdir "$target"
fi
export CARGO_TARGET_DIR="$target" IPHONEOS_DEPLOYMENT_TARGET=16.0

# What the app is built from, for its screen "Licences". Outside a checkout it says nothing.
unset FREEREALMS_COMMIT
if commit=$(git -C "$here" rev-parse HEAD 2>/dev/null); then
    if [ -n "$(git -C "$here/../.." status --porcelain)" ]; then
        if [ "$made" = archive ]; then echo "Refused: an archive is only made from a committed state." >&2; exit 1; fi
        commit="$commit-changed"
    fi
    export FREEREALMS_COMMIT="$commit"
fi

# No path of this computer in the app: it would name the builder's account.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~"
(cd "$here/.." && cargo rustc -p fr-app --lib --release --target "$triple" --features "$features" --crate-type staticlib)

# What only a debugger reads stays in the dSYM beside the app; in the app it would name this computer's folders.
set -- FR_LIBRARY_DIR="$target/$triple/release" DEPLOYMENT_POSTPROCESSING=YES STRIP_STYLE=debugging
if [ -n "${FR_BUILD_NUMBER:-}" ]; then set -- "$@" CURRENT_PROJECT_VERSION="$FR_BUILD_NUMBER"; fi
if [ -n "${FR_BUNDLE_ID:-}" ]; then set -- "$@" PRODUCT_BUNDLE_IDENTIFIER="$FR_BUNDLE_ID"; fi
if [ "$sdk" = iphonesimulator ]; then
    set -- "$@" CODE_SIGN_IDENTITY=-
elif [ -n "${FR_TEAM_ID:-}" ]; then
    set -- "$@" DEVELOPMENT_TEAM="$FR_TEAM_ID" -allowProvisioningUpdates
else
    set -- "$@" CODE_SIGNING_ALLOWED=NO
fi
if [ "$made" = archive ]; then
    archive="$target/FreeRealms.xcarchive"
    xcodebuild -quiet -project "$here/FreeRealms.xcodeproj" -scheme FreeRealms -configuration Release \
        -destination generic/platform=iOS -archivePath "$archive" -derivedDataPath "$target/xcode/derived" archive "$@"
    find "$archive/Products" -type f -exec python3 "$here/../../packaging/home_paths.py" {} + >&2
    # The dSYM belongs to this program, or no crash report could be read.
    app="$archive/Products/Applications/FreeRealms.app/FreeRealms"
    if [ "$(dwarfdump --uuid "$app" | cut -d' ' -f2)" != "$(dwarfdump --uuid "$archive/dSYMs/FreeRealms.app.dSYM" | cut -d' ' -f2)" ]; then
        echo "The archive lacks the program's dSYM." >&2; exit 1
    fi
    echo "$archive"
    exit
fi
# The library is an input Xcode does not know of, so the old program must go for it to link again.
rm -rf "$target/xcode/Release-$sdk/FreeRealms.app"
xcodebuild -quiet -project "$here/FreeRealms.xcodeproj" -target FreeRealms -configuration Release -sdk "$sdk" \
    SYMROOT="$target/xcode" OBJROOT="$target/xcode/obj" "$@"
find "$target/xcode/Release-$sdk/FreeRealms.app" -type f -exec python3 "$here/../../packaging/home_paths.py" {} + >&2
echo "$target/xcode/Release-$sdk/FreeRealms.app"
