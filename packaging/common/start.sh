# shellcheck shell=bash
# What the start scripts of the Mac app and of the Linux packages share. Written for bash 3.2, the version macOS ships.
#
# The package holds the native launcher as plain data. The program that runs is a copy in the player's own
# folder, and the launcher updates that copy itself. So an update never touches the package: not the
# signature of a Mac app, not a folder that only an administrator may write to, not an AppImage.
#
# The caller sets PACKAGE (the folder with osfr-launcher and VERSION), DATA (the folder that
# launcher/src/platform.rs calls install_home), NEEDS (what a launcher that does not run may lack here) and the
# function complain.

COPY="$DATA/launcher/osfr-launcher"
LOG="$DATA/start.log"
{ : >>"$LOG"; } 2>/dev/null || LOG=/dev/null # a log that cannot be written must not stop the player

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

# version_of LAUNCHER: asks the program itself. Prints nothing if it does not run on this computer, or has not
# answered after about 10 seconds. macOS has no "timeout".
version_of() {
    local said
    [ -f "$1" ] || return 1
    said="$(
        exec 2>/dev/null
        set -m # a process group of its own, so that what it started ends with it
        "$1" --version 2>>"$LOG" </dev/null &
        for ((i = 0; i < 100; i++)); do
            kill -0 "$!" || break
            sleep 0.1
        done
        [ "$i" -lt 100 ] || kill -9 -- "-$!"
        wait "$!"
    )" || return 1
    [[ "$said" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] && printf '%s\n' "$said"
}

# Make sure there is a copy that runs, that it is not older than the package, and that a copy of the package's
# version has the package's bytes: a damaged one may still say its version. A copy that updated itself further
# stays. The new copy is tried before it takes the old one's place in one step, so a full disk or a missing library
# leaves the old one as it was. Fails only if there is no launcher that runs, and WHY is the likely cause.
sync_launcher() {
    WHY='The disk may be full, or your folder may not be writable.'
    local version='' have backup backups=() new="$COPY.package.$$"
    read -r version <"$PACKAGE/VERSION" || true
    mkdir -p "$DATA/launcher" || return 1
    [ ! -f "$LOG" ] || [ "$(wc -c <"$LOG")" -lt 1000000 ] || : >"$LOG"
    if [ ! -f "$COPY" ]; then
        # A self-update that was cut off between its two renames: put the launcher from before back.
        for backup in "$COPY.osfr-update"/previous-for-*.exe; do
            [ -f "$backup" ] && backups+=("$backup")
        done
        [ "${#backups[@]}" -ne 1 ] || mv "${backups[0]}" "$COPY"
    fi
    have="$(version_of "$COPY")"
    if [ -n "$have" ] && ! newer_version "$version" "$have"; then
        [ "$have" = "$version" ] && ! cmp -s "$COPY" "$PACKAGE/osfr-launcher" || return 0
    fi
    find "$DATA/launcher" -name 'osfr-launcher.package.*' -mmin +60 -exec rm -f {} + # a start that was cut off
    # "cat", not "cp": a downloaded Mac app is marked as downloaded, and the copy must not be.
    if ! cat "$PACKAGE/osfr-launcher" 2>>"$LOG" >"$new" || ! chmod 700 "$new"; then
        : # WHY says it
    elif [ -z "$(version_of "$new")" ]; then
        WHY="The launcher does not run on this computer. $NEEDS"
    elif mv -f "$new" "$COPY"; then
        # The launcher refuses to update itself while one of these is left. This one belonged to the replaced launcher.
        rm -f "$COPY.osfr-update"/previous-for-*.exe
        printf '%s launcher %s, before: %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$version" "${have:-none}" >>"$LOG"
        return 0
    fi
    rm -f "$new"
    [ -n "$have" ]
}

start_launcher() {
    if ! sync_launcher; then
        complain "Free Realms Revival could not be started. $WHY

Your game and characters were not changed. Details: $LOG"
        exit 1
    fi
    exec "$COPY" "$@"
}
