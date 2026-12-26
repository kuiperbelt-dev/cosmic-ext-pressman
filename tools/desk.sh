# Sourced by ui-check.sh and pictures.sh: the window in a virtual desktop against a private CUPS
# rig with made-up printers and documents, never the live desktop or the system's server.
# Needs REPO set. The app is started only through run-in-rig.sh.
export VDESK_NAME=${VDESK_NAME:-print-window}
SIZE_W=${SIZE_W:-920}
SIZE_H=${SIZE_H:-600}
BIN=${BIN:-$REPO/target/debug/cosmic-ext-print-queue}
RIG=""
APP_PID=""

say() { echo "$(date +%H:%M:%S.%3N) $*" >&2; }
fail() {
    say "FAIL: $*"
    [ -z "${SHOTS:-}" ] || vdesk shot "$SHOTS/failed.png" >/dev/null 2>&1 || true
    [ -z "$RIG" ] || tail -25 "$RIG/app/app.log" >&2 || true
    exit 1
}

# SLOW=3 stretches every wait, for a busy machine.
pause() { sleep "$(awk "BEGIN { print ${1:-0.6} * ${SLOW:-1} }")"; }

desk_stop() {
    stop_app
    stop_applet
    notes_stop
    previews_stop
    rig_down
    [ -z "${POINTER_PID:-}" ] || kill "$POINTER_PID" 2>/dev/null || true
    vdesk stop >/dev/null 2>&1 || true
}

desk_start() {
    [ -x "$BIN" ] || fail "build first: cargo build"
    trap desk_stop EXIT
    # SCALE=2 draws everything at double size; positions stay those of SIZE_W x SIZE_H.
    local scale=${SCALE:-1}
    vdesk start "$((SIZE_W * scale))x$((SIZE_H * scale))" >/dev/null 2>&1 || fail "vdesk '$VDESK_NAME' did not start"
    [ "$scale" = 1 ] || vdesk sh swaymsg output HEADLESS-1 scale "$scale" >/dev/null
    local env_file=$XDG_RUNTIME_DIR/vdesk-$VDESK_NAME/env
    SOCK=$XDG_RUNTIME_DIR/$(sed -n 's/^WAYLAND_DISPLAY=//p' "$env_file")
    # One pointer for the whole run: what a pointer sends just before it goes away can be lost.
    coproc POINTER { python3 -I "$REPO/tools/vinput.py" "$SOCK" "$SIZE_W" "$SIZE_H"; }
}

# rig_up [cups-rig options]: a fresh rig whose device keeps every job on the printer.
rig_up() {
    rig_down
    RIG=$(mktemp -d /tmp/pq-desk.XXXXXX)
    "$REPO/tools/cups-rig.sh" start "$RIG" --bus --parent $$ "$@" >/dev/null || fail "the rig did not start"
    touch "$RIG/device-busy"
    export CUPS_SERVER=$RIG/cups.sock
    "$REPO/tools/cups-rig.sh" guard || fail "no rig"
}

rig_down() {
    [ -n "$RIG" ] || return 0
    stop_app
    stop_applet
    notes_stop
    previews_stop
    "$REPO/tools/cups-rig.sh" stop "$RIG" || true
    rm -rf -- "$RIG"
    RIG=""
    unset CUPS_SERVER
}

# job PRINTER TITLE PAGES [kind] [padding] [-- lp options]
job() { "$REPO/tools/rig-jobs.sh" "$RIG" "$@"; }

# A queue: the first job on the printer at page 5, the fifth held.
story() {
    local p=${1:-front-room}
    FIRST=$(job "$p" "Halvern trip plan.pdf" 12 picture 2390000)
    job "$p" "Seed order form.pdf" 2 table 178000 >/dev/null
    job "$p" "Kite pattern, full size.pdf" 8 kite 6090000 >/dev/null
    job "$p" "Choir program.pdf" 4 text 90000 >/dev/null
    HELD=$(job "$p" "Shelf cut list.pdf" 1 table 34000 -- -o job-hold-until=indefinite)
    LAST=$(job "$p" "Recipe cards.pdf" 6 cards 737000)
    pause 1
    # An IPP printer gives its own count.
    [ ! -d "$RIG/$p" ] || return 0
    # A raw queue counts one page each time the job starts, on top of what it had.
    "$REPO/tools/cups-rig.sh" guard && /usr/sbin/cupsdisable -h "$CUPS_SERVER" "$p"
    "$REPO/tools/cups-rig.sh" pages "$RIG" "$FIRST" 4
    "$REPO/tools/cups-rig.sh" guard && /usr/sbin/cupsenable -h "$CUPS_SERVER" "$p"
}

# supplies PRINTER: four made-up toner levels, one of them low.
supplies() {
    "$REPO/tools/cups-rig.sh" state "$RIG" "$1" \
        "Attribute marker-names Black,Cyan,Magenta,Yellow" \
        "Attribute marker-types toner,toner,toner,toner" \
        'Attribute marker-colors \#000000,\#00B4D8,\#D8438F,\#E6C229' \
        "Attribute marker-levels 62,48,9,71"
}

# finished PRINTER: documents that have been printed, deleted and are still on file.
finished() {
    local p=${1:-front-room} id
    rm -f "$RIG/device-busy"
    for doc in "Shelf cut list.pdf:1:table" "Choir program.pdf:4:text" "Seed order form.pdf:2:table"; do
        IFS=: read -r title pages kind <<<"$doc"
        id=$(job "$p" "$title" "$pages" "$kind")
        for _ in $(seq 100); do
            LC_ALL=C lpstat -h "$CUPS_SERVER" -o | grep -q "^$p-$id " || break
            sleep 0.1
        done
    done
    touch "$RIG/device-busy"
    id=$(job "$p" "Kite pattern, full size.pdf" 8 kite)
    "$REPO/tools/cups-rig.sh" guard && cancel -h "$CUPS_SERVER" "$p-$id"
}

# theme dark|light
theme() {
    local dir=$RIG/app/config/cosmic/com.system76.CosmicTheme.Mode/v1 v=false
    [ "$1" = dark ] && v=true
    mkdir -p "$dir"
    echo -n "$v" >"$dir/is_dark"
    echo -n false >"$dir/auto_switch"
}

start_app() {
    mkdir -p "$RIG/app"
    : >"$RIG/app/app.log"
    APP_PID=$("$REPO/tools/run-in-rig.sh" --use "$RIG" -- "$BIN") || fail "the app did not start"
    wait_log " rows "
    kill -0 "$APP_PID" 2>/dev/null || fail "the app did not stay up"
}

stop_app() {
    [ -n "$APP_PID" ] || return 0
    # Only the process this run started.
    kill "$APP_PID" 2>/dev/null || true
    for _ in $(seq 50); do kill -0 "$APP_PID" 2>/dev/null || break; sleep 0.1; done
    APP_PID=""
}

APPLET=${APPLET:-$REPO/target/debug/cosmic-ext-print-queue-applet}
APPLET_PID=""

# The applet, run as the panel runs it: its icon in a surface of its own.
start_applet() {
    mkdir -p "$RIG/app"
    touch "$RIG/app/app.log"
    APPLET_PID=$("$REPO/tools/run-in-rig.sh" --use "$RIG" -- "$APPLET") || fail "the applet did not start"
    wait_log "applet: icon "
    kill -0 "$APPLET_PID" 2>/dev/null || fail "the applet did not stay up"
}

# Also the windows it opened.
stop_applet() {
    [ -n "$APPLET_PID" ] || return 0
    local child
    for child in $(pgrep -P "$APPLET_PID"); do kill "$child" 2>/dev/null || true; done
    kill "$APPLET_PID" 2>/dev/null || true
    for _ in $(seq 50); do kill -0 "$APPLET_PID" 2>/dev/null || break; sleep 0.1; done
    APPLET_PID=""
}

# What the applet last said its icon is, and the rows of its popup.
applet_icon() { grep ' applet: icon ' "$RIG/app/app.log" | tail -1 | sed 's/.* applet: icon //'; }
applet_rows() { grep ' applet: rows ' "$RIG/app/app.log" | tail -1 | sed 's/.* applet: rows //'; }

NOTES_PID=""

# A made-up notification server on the virtual desktop's bus; `notes` lists what it was sent.
notes_start() {
    notes_stop
    local env_file=$XDG_RUNTIME_DIR/vdesk-$VDESK_NAME/env bus
    bus=$(sed -n 's/^DBUS_SESSION_BUS_ADDRESS=//p' "$env_file")
    rm -f "$RIG/notes" "$RIG/clicks" "$RIG/notes.ready"
    DBUS_SESSION_BUS_ADDRESS=$bus python3 -I "$REPO/tools/fake-notifications.py" \
        "$RIG/notes" "$RIG/clicks" >"$RIG/notes.ready" &
    NOTES_PID=$!
    for _ in $(seq 100); do grep -qs ready "$RIG/notes.ready" && return 0; sleep 0.1; done
    fail "the notification server did not start"
}

notes_stop() {
    [ -n "$NOTES_PID" ] || return 0
    kill "$NOTES_PID" 2>/dev/null || true
    NOTES_PID=""
}

notes() { cat "$RIG/notes" 2>/dev/null || true; }

PREVIEWS_PID=""

# A made-up previewer on the virtual desktop's bus; `previews` lists what it was told.
previews_start() {
    previews_stop
    local env_file=$XDG_RUNTIME_DIR/vdesk-$VDESK_NAME/env bus
    bus=$(sed -n 's/^DBUS_SESSION_BUS_ADDRESS=//p' "$env_file")
    rm -f "$RIG/previews" "$RIG/close-preview" "$RIG/previews.ready"
    DBUS_SESSION_BUS_ADDRESS=$bus python3 -I "$REPO/tools/fake-previewer.py" \
        "$RIG/previews" "$RIG/close-preview" >"$RIG/previews.ready" &
    PREVIEWS_PID=$!
    for _ in $(seq 100); do grep -qs ready "$RIG/previews.ready" && return 0; sleep 0.1; done
    fail "the made-up previewer did not start"
}

previews_stop() {
    [ -n "$PREVIEWS_PID" ] || return 0
    kill "$PREVIEWS_PID" 2>/dev/null || true
    PREVIEWS_PID=""
}

previews() { cat "$RIG/previews" 2>/dev/null || true; }

# wait_log PATTERN: until the app has said it.
wait_log() {
    for _ in $(seq 300); do grep -q -- "$1" "$RIG/app/app.log" && { pause 1; return; }; sleep 0.1; done
    fail "no '$1' in the log"
}
# The rows the app last said it shows.
rows() { grep ' rows ' "$RIG/app/app.log" | grep -v ' applet: ' | tail -1 | sed 's/.* rows //'; }

shot() { vdesk shot "$1" >/dev/null; }
# look FILE WxH+X+Y: that part of the screen as it is now.
look() { shot "$RIG/look.png"; magick "$RIG/look.png" -crop "$2" +repage "$1"; }
# alike A B: not a pixel differs.
alike() { [ "$(magick compare -metric AE "$1" "$2" null: 2>&1 | cut -d' ' -f1)" = 0 ]; }

# pointer COMMAND...: commands of vinput.py.
pointer() {
    local line
    for line in "$@"; do
        echo "$line" >&"${POINTER[1]}"
        read -r -t 60 _ <&"${POINTER[0]}" || fail "pointer"
    done
}
# move X Y
move() { pointer "move $(($1 - 1)) $2" "wait 0.1" "move $1 $2" "wait 0.1"; pause; }
# click X Y [times]
click() {
    pointer "move $(($1 - 1)) $2" "wait 0.1" "move $1 $2" "wait 0.1"
    for _ in $(seq "${3:-1}"); do pointer down "wait 0.05" up "wait 0.08"; done
    pause
}
key() { vdesk key "$1" >/dev/null; pause; }
# chord MOD KEY
chord() { vdesk sh wtype -M "$1" -k "$2" -m "$1" >/dev/null; pause; }
