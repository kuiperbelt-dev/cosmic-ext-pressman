#!/bin/bash
# What watching costs: runs examples/watch against a rig and reports the CPU time, wakeups,
# memory and requests over SECONDS. Usage:
# measure-idle.sh signals|polling|printing|printing-polling|printing-ipp [SECONDS]
# printing-ipp: the job sits on a made-up IPP printer, which is asked for its page count.
set -euo pipefail
here=$(dirname "$(readlink -f "$0")")
mode="${1:?signals, polling, printing, printing-polling or printing-ipp}" seconds="${2:-300}"
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS
cd "$here/.."
cargo build --release -q -p print-queue-core --example watch
watch=${CARGO_TARGET_DIR:-target}/release/examples/watch

dir=$(mktemp -d /tmp/pq-measure.XXXXXX)
watcher=""
cleanup() {
    [ -z "$watcher" ] || kill "$watcher" 2>/dev/null || true
    "$here/cups-rig.sh" stop "$dir"
    rm -rf -- "$dir"
}
trap cleanup EXIT
# Two raw queues and four with a PPD, whose longer lists of paper sizes are what reading costs most.
options=(--printer front-room --printer attic)
for kind in laser all-in-one label large-format; do options+=(--printer "$kind" --kind "$kind=$kind"); done
bus=yes
case "$mode" in *polling) bus=no ;; esac
[ $bus = no ] || options+=(--bus)
"$here/cups-rig.sh" start "$dir" "${options[@]}" >/dev/null
export CUPS_SERVER="$dir/cups.sock"
"$here/cups-rig.sh" guard
[ $bus = no ] || export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$dir/bus"
if [ "$mode" = printing-ipp ]; then
    "$here/cups-rig.sh" ipp "$dir" laser --pages 4
    echo 1 >"$dir/laser/paper"
    python3 -I "$here/make-document.py" "$dir/pages.pdf" 4 text 0
    lp -h "$CUPS_SERVER" -d laser -t Test "$dir/pages.pdf" >/dev/null
    # The filters and the sending are over before the measuring starts.
    sleep 10
elif [[ $mode == printing* ]]; then
    touch "$dir/device-busy"
    echo test >"$dir/document"
    lp -h "$CUPS_SERVER" -d front-room -t Test "$dir/document" >/dev/null
fi

"$watch" >"$dir/watch.out" &
watcher=$!
sleep 3

# CPU time in clock ticks, and voluntary context switches over all threads (each is a wakeup).
ticks() { awk '{sub(/.*\) /, ""); print $12 + $13}' "/proc/$1/stat"; }
wakeups() { awk '/^voluntary_ctxt_switches/ {n += $2} END {print n}' /proc/"$1"/task/*/status; }
requests() { wc -l <"$dir/log/access_log"; }
# What the printer was asked by anyone but CUPS.
asked() { grep -c ' other ' "$dir/laser/requests.log" 2>/dev/null || true; }
server=$(cat "$dir/cupsd.pid")
w0=$(wakeups "$watcher") t0=$(ticks "$watcher") s0=$(ticks "$server") r0=$(requests)
a0=$(asked)
sleep "$seconds"
w1=$(wakeups "$watcher") t1=$(ticks "$watcher") s1=$(ticks "$server") r1=$(requests)
a1=$(asked)

hz=$(getconf CLK_TCK)
echo "$mode, ${seconds} s:"
echo "  readings that differed, since the start: $(grep -c ' jobs$' "$dir/watch.out")"
echo "  watcher CPU $(((t1 - t0) * 1000 / hz)) ms, wakeups $((w1 - w0)), threads $(ls /proc/$watcher/task | wc -l)"
echo "  watcher memory $(awk '/^VmRSS/ {print $2}' /proc/$watcher/status) KiB"
echo "  cupsd CPU $(((s1 - s0) * 1000 / hz)) ms, requests answered $((r1 - r0))"
[ "$mode" != printing-ipp ] || echo "  questions to the printer $((a1 - a0))"
