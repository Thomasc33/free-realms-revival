# shellcheck shell=bash
# What the Linux and the macOS wrapper share: checked downloads, the private Wine folder ("prefix"),
# and keeping the launcher's own copy current. Written for bash 3.2, the version macOS ships.
#
# The caller sets: DATA (our writable folder), PACKAGE (folder with osfr-launcher.exe and VERSION),
# WINE_CANDIDATES, PRIVATE_WINE_BIN, WINE_WHAT, and the functions ui_busy, ui_error and offer_wine.
# The native launcher (launcher/src/wine.rs) keeps the same files by the same rules: change both together.
# It may set wine_fits, which says whether a Wine that was found may open our prefix.

use_data() { # FOLDER: keep everything there from now on
    DATA="$1"
    PREFIX="$DATA/prefix"
    PRIVATE_WINE="$DATA/wine"
    LAUNCHER_DIR="$PREFIX/drive_c/FreeRealmsRevival"
    LAUNCHER="$LAUNCHER_DIR/osfr-launcher.exe"
    STAMP="$LAUNCHER_DIR/installed-by-package"
    CLOSED="$PREFIX/closed-by-package"
    MAKER="$PREFIX/made-by-wine"
    LOG="$DATA/setup.log"
}
use_data "$DATA"

log() { printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >>"$LOG"; }

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum <"$1" | cut -d ' ' -f 1
    else
        shasum -a 256 <"$1" | cut -d ' ' -f 1
    fi
}

# fetch URL SHA256 FILE: FILE exists afterwards only if its SHA-256 is the pinned one.
fetch() {
    local part="$3.part"
    rm -f "$part" "$3"
    if command -v curl >/dev/null 2>&1; then
        curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$part" "$1" 2>>"$LOG" || return 1
    elif command -v wget >/dev/null 2>&1; then
        wget --https-only -q -O "$part" "$1" 2>>"$LOG" || return 1
    else
        log 'neither curl nor wget is installed'
        return 1
    fi
    if [ "$(sha256_of "$part")" != "$2" ]; then
        log "REFUSED: $1 does not have the expected SHA-256"
        rm -f "$part"
        return 1
    fi
    mv -f "$part" "$3"
}

# newer_version A B: A is a higher x.y.z than B. Anything that is not x.y.z is never newer.
newer_version() {
    local pattern='^[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}$' a b i
    [[ "$1" =~ $pattern ]] || return 1
    [[ "$2" =~ $pattern ]] || return 1
    IFS=. read -r -a a <<<"$1"
    IFS=. read -r -a b <<<"$2"
    for i in 0 1 2; do
        [ "$((10#${a[$i]}))" -gt "$((10#${b[$i]}))" ] && return 0
        [ "$((10#${a[$i]}))" -lt "$((10#${b[$i]}))" ] && return 1
    done
    return 1
}

little_endian_32() { # FILE OFFSET
    local bytes
    read -r -a bytes <<<"$(od -An -tu1 -j "$2" -N 4 "$1" 2>/dev/null)"
    [ "${#bytes[@]}" -eq 4 ] || return 1
    printf '%s\n' "$((bytes[0] + bytes[1] * 256 + bytes[2] * 65536 + bytes[3] * 16777216))"
}

# When a Windows program was linked, from its own header, in Unix seconds. The launcher has no
# version resource; this is the one thing in it that orders two builds. Fails on a value that is
# no plausible time (a reproducible build stores a hash or 0 there).
build_time() {
    local header time
    header="$(little_endian_32 "$1" 60)" || return 1
    [ "$header" -lt 4096 ] || return 1
    time="$(little_endian_32 "$1" "$((header + 8))")" || return 1
    if [ "$time" -lt 1735689600 ] || [ "$time" -gt 2524608000 ]; then
        return 1
    fi
    printf '%s\n' "$time"
}

# The launcher updates itself by replacing its own exe, so it runs from a writable copy.
#   no copy                                  -> install the packaged one
#   copy is what a package put there         -> replace it only with a higher version
#   copy updated itself since                -> replace it only if this package has a higher version
#                                               than the last one AND was built after the copy
# If in doubt the copy stays: it can always update itself.
sync_launcher() {
    local packaged="$PACKAGE/osfr-launcher.exe" version='' ours have old_version='' old_sha=''
    local why mine theirs backup backups=()
    read -r version <"$PACKAGE/VERSION" || true
    mkdir -p "$LAUNCHER_DIR" || return 1
    if [ ! -f "$LAUNCHER" ]; then
        # A self-update that was cut off between its two renames: put the old launcher back.
        for backup in "$LAUNCHER.osfr-update"/previous-for-*.exe; do
            [ -f "$backup" ] && backups+=("$backup")
        done
        if [ "${#backups[@]}" -eq 1 ]; then
            mv "${backups[0]}" "$LAUNCHER" && log 'restored the launcher after an unfinished self-update'
        fi
    fi
    ours="$(sha256_of "$packaged")" || return 1
    if [ -f "$STAMP" ]; then
        read -r old_version old_sha <"$STAMP" || true
    fi
    if [ ! -f "$LAUNCHER" ]; then
        why="first install, package $version"
    else
        have="$(sha256_of "$LAUNCHER")" || return 1
        if [ "$have" = "$ours" ]; then
            [ "$old_version $old_sha" = "$version $ours" ] || printf '%s %s\n' "$version" "$ours" >"$STAMP"
            return 0
        fi
        newer_version "$version" "$old_version" || return 0
        if [ "$have" = "$old_sha" ]; then
            why="package $version replaces package $old_version"
        else
            mine="$(build_time "$packaged")" || return 0
            theirs="$(build_time "$LAUNCHER")" || return 0
            [ "$mine" -gt "$theirs" ] || return 0
            why="package $version is newer than the self-updated launcher"
        fi
    fi
    cp "$packaged" "$LAUNCHER.package" || return 1
    chmod u+w "$LAUNCHER.package" || return 1
    [ "$(sha256_of "$LAUNCHER.package")" = "$ours" ] || return 1
    mv -f "$LAUNCHER.package" "$LAUNCHER" || return 1
    printf '%s %s\n' "$version" "$ours" >"$STAMP"
    log "launcher: $why"
}

# Runs WINE in our prefix. winemenubuilder would add its own menu entries and file types. Wine's
# harmless "fixme" chatter is off unless WINEDEBUG says otherwise. The Linux wrapper holds a lock
# on descriptor 9 during setup, which Wine's background server must not inherit.
run_wine() {
    local overrides='winemenubuilder.exe=d'
    [ -n "${WINEDLLOVERRIDES:-}" ] && overrides="$overrides;$WINEDLLOVERRIDES"
    WINEPREFIX="$PREFIX" WINEARCH=win64 WINEDLLOVERRIDES="$overrides" \
        WINEDEBUG="${WINEDEBUG-fixme-all}" "$WINE" "$@" 9>&-
}

wine_major() {
    local text
    text="$("$1" --version 2>/dev/null)" || return 1
    text="${text#wine-}"
    text="${text%%[!0-9]*}"
    [ -n "$text" ] && printf '%s\n' "$text"
}

# The game is a 32-bit program. Ask Wine itself instead of guessing from package names: run its
# 32-bit command prompt. Fails when only the 64-bit half of Wine is installed.
runs_32bit() {
    [ -f "$PREFIX/drive_c/windows/syswow64/cmd.exe" ] || return 1
    [ "$(run_wine 'C:\windows\syswow64\cmd.exe' /c 'echo frr-32bit-ok' 2>>"$LOG" | tr -d '\r\n')" = 'frr-32bit-ok' ]
}

# The folders that Wine makes as links to the player's own, for each Windows user.
WINE_LINKS=(Desktop Documents Downloads Music Pictures Videos AppData/Roaming/Microsoft/Windows/Templates)

wine_link() { # LINK: Wine made it, not the player
    local target
    target="$(readlink "$1")" || return 1
    case "$target" in /*) ;; *) return 1 ;; esac
    [ -s "$CLOSED" ] || return 0 # the player has not used this prefix yet
    case "$target" in
        "$HOME" | "$HOME"/Desktop | "$HOME"/Documents | "$HOME"/Downloads | "$HOME"/Music | "$HOME"/Pictures) return 0 ;;
        "$HOME"/Movies | "$HOME"/Videos | "$HOME"/Templates) return 0 ;;
    esac
    return 1
}

# Wine shows Windows programs the whole disk as Z: and the player's own Documents, Desktop and so on
# as folders of the Windows user. Take both away. Only in a prefix that make_prefix marked when it was
# new: in an older one the player may have files behind those links. This hides the player's files; it
# is no sandbox. Wine makes Z: only in a new prefix, and those links only for a missing folder. So every
# start puts missing ones back before Wine runs, also after a stop between "rm" and "mkdir" below.
close_prefix() {
    local link user name
    [ -f "$CLOSED" ] || return 0
    for link in "$PREFIX/dosdevices/"?:; do
        [ "$(readlink "$link")" = / ] || continue
        rm "$link" 2>>"$LOG" || return 1
    done
    for user in "$PREFIX/drive_c/users"/*; do
        if [ ! -d "$user" ] || [ "${user##*/}" = Public ]; then continue; fi
        for name in "${WINE_LINKS[@]}"; do
            link="$user/$name"
            # The player moved AppData to a disk that is not there now: leave it alone.
            case "$name" in AppData/*) if [ -L "$user/AppData" ] && [ ! -d "$user/AppData" ]; then continue; fi ;; esac
            if wine_link "$link"; then
                rm "$link" 2>>"$LOG" || return 1
            fi
            if [ ! -e "$link" ] && [ ! -L "$link" ]; then
                mkdir -p "$link" 2>>"$LOG" || return 1
            fi
        done
    done
}

wine_name_of() { # WINE: how the file made-by-wine names it
    if [ "$1" = "$PRIVATE_WINE_BIN" ]; then echo private; else printf '%s\n' "$1"; fi
}

# prefix_maker: prints the Wine that made our prefix. No other one may open it. A prefix from before there
# was that file belongs to the Wine that last worked with it.
prefix_maker() {
    local last
    if [ -s "$MAKER" ]; then
        cat "$MAKER"
        return
    fi
    [ -f "$PREFIX/system.reg" ] && [ -s "$DATA/wine-ok" ] || return 1
    last="$(cat "$DATA/wine-ok")"
    [ "${last% wine-*}" != "$last" ] || return 1
    wine_name_of "${last% wine-*}"
}

made_our_prefix() { # WINE: it did, or nobody has
    local maker
    maker="$(prefix_maker)" || return 0
    [ "$maker" = "$(wine_name_of "$1")" ] || [ "$maker" -ef "$1" ]
}

# make_prefix: fails, and leaves no half-made prefix, if this Wine cannot run 32-bit programs.
make_prefix() {
    local fresh=1
    [ -f "$PREFIX/system.reg" ] && fresh=0
    mkdir -p "$PREFIX"
    # Marked before Wine fills it, so that a setup that is cut off is closed the next time.
    if [ ! -e "$PREFIX/drive_c" ] && [ ! -L "$PREFIX/drive_c" ]; then
        : >"$CLOSED" && wine_name_of "$WINE" >"$MAKER" || return 1
    fi
    log "prefix with $WINE ($("$WINE" --version 2>/dev/null))"
    if [ "$fresh" -eq 1 ]; then
        # Without mscoree and mshtml Wine skips its offers to fetch .NET and a web engine.
        WINEDLLOVERRIDES='mscoree,mshtml=' run_wine wineboot -i >>"$LOG" 2>&1 || log "wineboot said $?"
    fi
    close_prefix || log 'the prefix could not be closed'
    if runs_32bit; then
        return 0
    fi
    log 'this Wine did not run a 32-bit program'
    # Only a folder that was marked as it was new, and that nobody has used.
    if [ "$fresh" -eq 1 ] && [ -f "$CLOSED" ] && [ ! -s "$CLOSED" ] && [ ! -e "$LAUNCHER_DIR" ]; then
        WINEPREFIX="$PREFIX" "$(dirname "$WINE")/wineserver" -k >/dev/null 2>&1 || true
        rm -rf "${DATA:?}/prefix"
    fi
    return 1
}

# download_wine URL SHA256: unpack a pinned Wine into our own folder, without its top folder.
download_wine() {
    local archive="$DATA/wine.tar.xz" new="$DATA/wine.new"
    fetch "$1" "$2" "$archive" || return 1
    rm -rf "${DATA:?}/wine.new"
    mkdir -p "$new"
    tar -xJf "$archive" -C "$new" --strip-components=1 2>>"$LOG" || return 1
    rm -f "$archive"
    rm -rf "${DATA:?}/wine"
    mv "$new" "$PRIVATE_WINE" || return 1
    log "unpacked $1"
}

find_wine() { # sets WINE; a Wine from the system comes first, our private copy second
    local candidate major refused
    refused="$(cat "$DATA/wine-refused" 2>/dev/null)"
    for candidate in "${FRR_WINE:-}" "${WINE_CANDIDATES[@]}" "$PRIVATE_WINE_BIN"; do
        if [ ! -x "$candidate" ] || [ "$candidate" = "$refused" ]; then continue; fi
        if declare -F wine_fits >/dev/null && ! wine_fits "$candidate"; then
            log "$candidate is not the kind of Wine for this prefix"
            continue
        fi
        if ! made_our_prefix "$candidate"; then
            log "$candidate did not make this prefix"
            continue
        fi
        major="$(wine_major "$candidate")" || continue
        if [ "$major" -lt 8 ]; then
            log "$candidate is Wine $major: too old"
            continue
        fi
        WINE="$candidate"
        return 0
    done
    return 1
}

# A Wine that works and, if the prefix is one of the closed ones, a prefix that is closed.
ready_wine() {
    find_working_wine || return 1
    if close_prefix; then
        # From now on, other links in there are the player's.
        if [ -f "$CLOSED" ] && [ ! -s "$CLOSED" ]; then echo closed >"$CLOSED"; fi
        [ -s "$MAKER" ] || wine_name_of "$WINE" >"$MAKER"
        return 0
    fi
    ui_error "Your own folders could not be taken out of the Windows folder. Details: $LOG"
    return 1
}

# offer_wine, unless our prefix belongs to a Wine that a download cannot bring back.
offer_other_wine() { # REASON
    local maker
    if maker="$(prefix_maker)" && [ "$maker" != private ]; then
        ui_error "Your Free Realms folder was made with another Wine, and that one was not found or does not work now: $maker

A different Wine could damage the folder, and your characters are in it. So nothing was changed. Please install that Wine again.

The folder: $PREFIX"
        return 1
    fi
    offer_wine "$1"
}

# Find a Wine that runs 32-bit programs and make the prefix with it, asking the player as needed.
find_working_wine() {
    local tries now
    for tries in 1 2 3; do
        if ! find_wine; then
            offer_other_wine "No usable Wine was found. $WINE_WHAT" || return 1
            continue
        fi
        now="$WINE $("$WINE" --version 2>/dev/null)"
        if [ -f "$PREFIX/system.reg" ] && [ "$(cat "$DATA/wine-ok" 2>/dev/null)" = "$now" ]; then
            return 0
        fi
        if ui_busy 'Preparing the Windows folder. The first time takes a minute or two…' make_prefix; then
            printf '%s\n' "$now" >"$DATA/wine-ok"
            return 0
        fi
        log "attempt $tries failed"
        [ "$WINE" != "$PRIVATE_WINE_BIN" ] || break
        printf '%s\n' "$WINE" >"$DATA/wine-refused"
        find_wine && continue # there is another one
        offer_other_wine "The Wine on this computer ($WINE) cannot run 32-bit programs, and the game is a 32-bit program." || return 1
    done
    ui_error "Wine did not start. Details: $LOG"
    return 1
}

# Microsoft's own d3dx9_31.dll in place of Wine's. Only for a game that shows broken graphics.
install_directx() {
    local script="$DATA/winetricks"
    command -v cabextract >/dev/null 2>&1 || return 2
    fetch "$WINETRICKS_URL" "$WINETRICKS_SHA256" "$script" || return 1
    WINEPREFIX="$PREFIX" WINE="$WINE" WINESERVER="$(dirname "$WINE")/wineserver" \
        sh "$script" -q d3dx9_31 >>"$LOG" 2>&1 9>&-
}

start_launcher() {
    # Not from the package's folder: an AppImage's folder goes away when this script ends.
    cd "$LAUNCHER_DIR" || return 1
    log "start with $WINE"
    run_wine 'C:\FreeRealmsRevival\osfr-launcher.exe' "$@" >"$DATA/launcher.log" 2>&1
}
