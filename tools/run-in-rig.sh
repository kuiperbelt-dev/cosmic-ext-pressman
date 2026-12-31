#!/bin/bash
# Starts a program against a private CUPS rig, in a virtual desktop, with folders of its own.
# This is the only way the app is started while it is being worked on.
#
#   run-in-rig.sh DIR [rig options] -- PROGRAM [args]
#   run-in-rig.sh --use DIR -- PROGRAM [args]
#
# The first form starts a rig in DIR (new, under /tmp; options as for cups-rig.sh); the second
# takes a rig that is already there. The virtual desktop is the vdesk instance $VDESK_NAME
# (default print-window), which must be running. APP_ENV adds NAME=VALUE words to the program's
# environment. APP_BUS is another session bus for the program, that of a private address book
# rig (vendor/eds-contacts/rig), which is where the envelope window then reads its people.
#
# Prints the program's process id, after reading from /proc that it has the rig as its print
# server and its own HOME, runtime, config, data, state and cache folders. Its output goes to
# DIR/app/app.log.
set -euo pipefail

here=$(dirname "$(readlink -f "$0")")
die() { echo "run-in-rig: $*" >&2; exit 1; }

use=no
[ "${1-}" != --use ] || { use=yes; shift; }
dir=${1-}
[ -n "$dir" ] && [ "$dir" != -- ] || die "refused: no rig folder named"
shift
options=()
while [ $# -gt 0 ] && [ "$1" != -- ]; do options+=("$1"); shift; done
[ "${1-}" = -- ] && shift || die "usage: run-in-rig.sh [--use] DIR [rig options] -- PROGRAM [args]"
[ $# -gt 0 ] || die "no program named"
program=$(command -v -- "$1") || die "no such program: $1"
program=$(readlink -f -- "$program")
shift

if [ $use = no ]; then
    "$here/cups-rig.sh" start "$dir" --bus "${options[@]}" >/dev/null || die "refused: the rig did not start"
fi
dir=$(realpath -m -- "$dir")
export CUPS_SERVER="$dir/cups.sock"
"$here/cups-rig.sh" guard || die "refused: no rig at $dir"
[ -S "$CUPS_SERVER" ] || die "refused: the rig at $dir is not running"

name=${VDESK_NAME:-print-window}
[ "$name" != default ] || die "refused: the vdesk instance 'default' is not ours"
desk="${XDG_RUNTIME_DIR:?}/vdesk-$name/env"
[ -s "$desk" ] || die "the virtual desktop '$name' is not running (vdesk start)"
wayland=$(sed -n 's/^WAYLAND_DISPLAY=//p' "$desk")
bus=$(sed -n 's/^DBUS_SESSION_BUS_ADDRESS=//p' "$desk")
[ -n "$wayland" ] && [ -n "$bus" ] || die "the virtual desktop '$name' names no display or bus"
if [ -n "${APP_BUS:-}" ]; then
    case "$APP_BUS" in
        unix:path=*/contacts-rig-*/run/bus) bus=$APP_BUS ;;
        *) die "refused: APP_BUS is not an address book rig's bus" ;;
    esac
fi
case "$wayland" in
    wayland-0 | wayland-1) die "refused: $wayland is the live session's" ;;
    /*) ;;
    *) wayland="$XDG_RUNTIME_DIR/$wayland" ;;
esac
[ -S "$wayland" ] || die "no socket at $wayland"

app="$dir/app"
mkdir -p "$app"/{home,config,data,state,cache,bin}
mkdir -p -m 700 "$app/runtime"
# Programs the app may start. The real ones would look at the system's printers.
for stub in system-config-printer cosmic-settings xdg-open cosmic-ext-previewer cosmic-ext-contacts; do
    printf '#!/bin/sh\necho "%s $*" >>"%s"\n' "$stub" "$app/opened" >"$app/bin/$stub"
    chmod +x "$app/bin/$stub"
done

own=(
    "CUPS_SERVER=$CUPS_SERVER"
    # Every line on standard error, which goes to app.log; nothing to the system log.
    "KUIPERBELT_LOG=stderr"
    "HOME=$app/home"
    "XDG_RUNTIME_DIR=$app/runtime"
    "XDG_CONFIG_HOME=$app/config"
    "XDG_DATA_HOME=$app/data"
    "XDG_STATE_HOME=$app/state"
    "XDG_CACHE_HOME=$app/cache"
)
# shellcheck disable=SC2086
env -i "${own[@]}" PATH="$app/bin:$PATH" LANG=en_US.UTF-8 ${APP_ENV:-} \
    WAYLAND_DISPLAY="$wayland" DBUS_SESSION_BUS_ADDRESS="$bus" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$dir/bus" \
    "$program" "$@" >>"$app/app.log" 2>&1 </dev/null &
pid=$!

# Until the program has replaced `env`, /proc shows the environment of this shell, and in the
# middle of that it shows none.
given=""
for _ in $(seq 200); do
    if [ "$(readlink "/proc/$pid/exe" 2>/dev/null)" = "$program" ]; then
        given=$(tr '\0' '\n' <"/proc/$pid/environ" 2>/dev/null) || true
        [ -z "$given" ] || break
    fi
    kill -0 "$pid" 2>/dev/null || die "the program ended at once: $(tail -5 "$app/app.log")"
    sleep 0.02
done
for line in "${own[@]}"; do
    if ! grep -qxF -- "$line" <<<"$given"; then
        kill "$pid" 2>/dev/null || true
        die "refused: the program does not have $line"
    fi
done
echo "$pid"
