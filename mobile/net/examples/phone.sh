#!/bin/sh
# The ways of `phone.rs`, one after another. Usage:
#   phone.sh <phone binary> <fixture> <empty work folder> [simulator id]
# With a simulator id the binary runs in that booted simulator (build it for
# aarch64-apple-ios-sim); SIMSET names its device set if it has one of its own. AWAY is the seconds it stays suspended; the server drops a silent player
# after 60.
set -eu
bin=$1 fixture=$2 work=$3 device=${4-}
away=${AWAY-65}

run() { # <folder> <way> [x z]
    folder=$1; shift
    if [ -n "$device" ]; then
        xcrun simctl ${SIMSET:+--set "$SIMSET"} spawn "$device" "$bin" "$fixture" "$work/$folder" "$@"
    else
        "$bin" "$fixture" "$work/$folder" "$@"
    fi
}

suspended() { # <way>
    run "$1" "$1" > "$work/$1.log" 2>&1 &
    job=$!
    until pid=$(sed -n 's/^SUSPENDED //p' "$work/$1.log") && [ -n "$pid" ]; do
        kill -0 "$job" 2>/dev/null || break
        sleep 1
    done
    if [ -n "$pid" ]; then
        sleep "$away"
        kill -CONT "$pid"
    fi
    wait "$job" || true
}

killed() {
    run kill kill > "$work/kill.log" 2>&1 || true
    run kill check $(sed -n 's/^KILLED AT //p' "$work/kill.log") > "$work/check.log" 2>&1 || true
}

mkdir -p "$work"
run play play > "$work/play.log" 2>&1 || true
suspended away & suspended lost & killed & wait

failed=0
for way in play away lost check; do
    echo "== $way"
    grep -v '^{' "$work/$way.log" || true
    grep -q '^RESULT ok' "$work/$way.log" || failed=1
done
exit $failed
