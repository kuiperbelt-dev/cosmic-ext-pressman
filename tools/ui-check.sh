#!/bin/bash
# Works the main paths of the window and of the panel applet in a virtual desktop against a
# private CUPS rig, and asks the server what happened. Also checks that nothing moves under the
# pointer, and the applet's notifications against a made-up notification server.
#
#   tools/ui-check.sh [SHOTDIR]
#
# Needs: cargo build && cargo build -p pressman-core --example state. Exits 1 at the first
# thing that is not as it should be.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
SHOTS=${1:-}
[ -z "$SHOTS" ] || mkdir -p "$SHOTS"
source "$REPO/tools/desk.sh"
STATE=${STATE:-$REPO/target/debug/examples/state}
[ -x "${APPLET:-$REPO/target/debug/cosmic-ext-pressman-applet}" ] || { echo "build first: cargo build" >&2; exit 1; }
[ -x "$STATE" ] || fail "build first: cargo build -p pressman-core --example state"

# The layout at 920x600: rows are 60 high, and these are their middles and buttons.
y() { echo $((86 + 60 * $1)); }
HOLD_X=827
TRASH_X=867
TEXT_X=250
# Somewhere with no control: the header, away from the list.
AWAY="500 76"

server() { "$STATE"; }
# All of the answer first: a reader that stops early would break the pipe.
is() {
    local said
    said=$(server) || return 1
    grep -qx -- "$1" <<<"$said"
}
# until_true WHAT COMMAND...: waits for the command to succeed.
until_true() {
    local what=$1
    shift
    for _ in $(seq 150); do "$@" && { say "ok: $what"; return 0; }; sleep 0.1; done
    server >&2
    fail "$what"
}
job_is() { until_true "job $1 is $2" is "job $1 $2"; }
printer_is() { until_true "printer is $2" is "printer $1 $2"; }
rows_are() { until_true "rows are $1" test_rows "$1"; }
test_rows() { [ "$(rows)" = "$1" ]; }
# The waiting and held jobs in the order CUPS prints them.
order() {
    LC_ALL=C lpstat -h "$CUPS_SERVER" -o | sed -n 's/^front-room-\([0-9]*\) .*/\1/p' |
        grep -vx -- "$FIRST" | tr '\n' ,
}
order_is() { until_true "CUPS prints in the order $1" test_order "$1"; }
test_order() { [ "$(order)" = "$1" ]; }
alive() { kill -0 "$APP_PID" 2>/dev/null; }
gone() { ! alive; }
fresh() {
    rig_up --printer "front-room=Front Room Laser" "$@"
}
begin() {
    fresh
    story
    theme dark
    start_app
    rows_are 1,2,3,4,5,6
    pause 1.5
}
# menu X Y: opens the menu of the bar at X and waits until it is there to be seen around the
# entry at Y.
menu() {
    local around=200x8+40+$(($2 - 4))
    look "$RIG/closed.png" "$around"
    click "$1" 24
    for _ in $(seq 25); do
        look "$RIG/open.png" "$around"
        # The bar takes the entry only once it has settled after showing its menu.
        alike "$RIG/closed.png" "$RIG/open.png" || { pause; return 0; }
        sleep 0.1
    done
    fail "the menu did not open"
}
# entry X Y: opens the menu of the bar at X and takes the entry Y down it, after a pause for
# the last thing done to settle.
entry() {
    pause 1
    menu "$1" "$2"
    click $(($1 + 40)) "$2"
}
picture() { [ -z "$SHOTS" ] || shot "$SHOTS/$1.png"; }

desk_start

say "--- hold and release on a row"
begin
click $HOLD_X "$(y 2)"
job_is 2 Held
click $HOLD_X "$(y 2)"
job_is 2 Pending

say "--- delete on a row, Undo, delete again until the offer ends"
click $TRASH_X "$(y 3)"
job_is 3 Held
rows_are 1,2,-3,4,5,6
picture deleted
click 560 560 # Undo, in the toast
job_is 3 Pending
rows_are 1,2,3,4,5,6
click $TRASH_X "$(y 3)"
job_is 3 Held
# The pointer leaves the list, which closes up.
move $AWAY
rows_are 1,2,4,5,6
job_is 3 Canceled

say "--- nothing moves under the pointer"
begin
# Over a row and no button, whose tooltip would come and go.
move 450 "$(y 4)"
look "$RIG/before.png" 920x180+0+296 # rows 4 to 6
"$REPO/tools/cups-rig.sh" guard && cancel -h "$CUPS_SERVER" front-room-2
job front-room "Late arrival.pdf" 1 >/dev/null
rows_are 1,-2,3,4,5,6,7
pause 1.5
look "$RIG/after.png" 920x180+0+296
alike "$RIG/before.png" "$RIG/after.png" || fail "rows 4 to 6 changed under the pointer"
say "ok: rows 4 to 6 are pixel for pixel where they were"
picture settle
# A change of order from elsewhere waits, too.
"$REPO/tools/cups-rig.sh" guard && lp -h "$CUPS_SERVER" -i front-room-6 -q 90 >/dev/null
pause 2
rows_are 1,-2,3,4,5,6,7
move $AWAY
rows_are 1,6,3,4,5,7

say "--- keys that reorder"
begin
click $TEXT_X "$(y 6)"
vdesk sh wtype -M ctrl -M shift -k Up -m shift -m ctrl >/dev/null
pause
order_is 6,2,3,4,5,
chord ctrl Down
order_is 2,6,3,4,5,
chord ctrl Up
order_is 6,2,3,4,5,
rows_are 1,6,2,3,4,5

say "--- drag"
begin
move $TEXT_X "$(y 6)"
pointer down "wait 0.2" "move $TEXT_X $(($(y 6) - 40))" "wait 0.2" "move $TEXT_X $(($(y 3) - 20))" "wait 0.4"
picture reorder
pointer up
order_is 2,6,3,4,5,
rows_are 1,2,6,3,4,5

say "--- row menu, by pointer and keys"
begin
key Escape
alive || fail "Escape with nothing open closed the window"
move $TEXT_X "$(y 6)"
pointer rightclick
pause 1
key Escape
alive || fail "Escape on a menu closed the window"
pointer rightclick
pause 1
# Print next, the third entry, by the keyboard.
key Down
key Down
key Down
key Return
order_is 6,2,3,4,5,
click $TEXT_X "$(y 3)"
chord shift F10
key Down
key Down
key Down
key Down
key Down
key Down
key Return # Hold
job_is 2 Held

say "--- selection and the bar under it"
begin
click $TEXT_X "$(y 3)"
pointer "press ctrl"
click $TEXT_X "$(y 4)"
click $TEXT_X "$(y 6)"
pointer "release ctrl"
pause
picture selected
click 684 578 # Hold
job_is 3 Held
job_is 4 Held
job_is 6 Held
click 768 578 # Release
job_is 3 Pending
job_is 6 Pending
click 592 578 # Print next
order_is 3,4,6,2,5,
click 858 578 # Delete
job_is 3 Held
job_is 4 Held
job_is 6 Held
chord ctrl z
job_is 3 Pending
job_is 4 Pending
job_is 6 Pending

say "--- pause and resume"
click 796 76
printer_is front-room Stopped
picture paused
click 796 76
printer_is front-room Printing

say "--- the menu bar"
begin
entry 76 97 # Edit, Select all
entry 76 243 # Hold or release
job_is 2 Held
job_is 6 Held
# A double click on an entry leaves the window running.
menu 128 166 # View
click 200 274 2
pause 1
alive || fail "a double click on a menu entry ended the window"

say "--- closing cancels what was deleted"
begin
click $TRASH_X "$(y 3)"
job_is 3 Held
chord ctrl w
until_true "Ctrl+W closes the window" gone
APP_PID=""
job_is 3 Canceled

say "--- History and Print again"
fresh
finished
story
theme dark
start_app
click 460 24 # History
rows_are 4,3,2,1
pause 1.5
picture finished
click 828 "$(y 1)" # Print again
until_true "job 4 is printing again" is "job 4 Pending"
# The documents the made-up previewer and default program are given.
docs() { echo "$RIG/app/runtime/cosmic-ext-pressman"; }
shows() { previews | grep -c '^show ' || true; }
test_shows() { [ "$(shows)" = "$1" ]; }
absent() { [ ! -e "$1" ]; }
# private FILE TITLE: the copy of the document TITLE, readable by this user only.
private() {
    [ "$(basename -- "$1")" = "$2" ] || fail "the copy is named $(basename -- "$1"), not $2"
    [ "$(stat -c %a "$1")" = 600 ] || fail "the copy has mode $(stat -c %a "$1")"
    [ "$(stat -c %a "$(dirname -- "$1")")" = 700 ] || fail "its folder is open to others"
    cmp -s "$1" "$RIG/documents/$2" || fail "the copy differs from what was sent"
}
# previewed N TITLE: the Nth file shown is the document TITLE; its path is left in SHOWN.
previewed() {
    until_true "$2 is previewed" test_shows "$1"
    local mode sum
    read -r _ mode sum SHOWN <<<"$(previews | grep '^show ' | tail -1)"
    [ "$mode" = 600 ] || fail "shown with mode $mode"
    [ "$sum" = "$(sha256sum <"$RIG/documents/$2" | cut -d' ' -f1)" ] || fail "other content was shown"
    case $SHOWN in "$(docs)"/preview/*) ;; *) fail "shown from $SHOWN" ;; esac
    private "$SHOWN" "$2"
}
removed() { until_true "the copy is removed" absent "$SHOWN"; }
opened_is() { grep -q "^xdg-open $(docs)/open/.*/$1\$" "$RIG/app/opened" 2>/dev/null; }

say "--- preview: Space, a private copy that goes again"
fresh
story
theme dark
left=$(docs)/preview/999999999-0
mkdir -p "$left"
echo x >"$left/a.pdf"
previews_start
start_app
rows_are 1,2,3,4,5,6
pause 1.5
absent "$left" || fail "a copy left by an ended run is still there"
click $TEXT_X "$(y 3)"
key space
previewed 1 "Kite pattern, full size.pdf"
key space
removed
key space
previewed 2 "Kite pattern, full size.pdf"
chord ctrl w
until_true "Ctrl+W closes the window" gone
APP_PID=""
removed
until_true "the preview is closed with the window" test "$(previews | tail -1)" = closed

say "--- open: the default program is given the document"
start_app
rows_are 1,2,3,4,5,6
pause 1.5
click $TEXT_X "$(y 3)"
chord ctrl o
until_true "the default program is given it" opened_is "Kite pattern, full size.pdf"
given=$(grep '^xdg-open ' "$RIG/app/opened" | tail -1 | cut -d' ' -f2-)
private "$given" "Kite pattern, full size.pdf"
chord ctrl w
until_true "Ctrl+W closes the window" gone
APP_PID=""
[ -e "$given" ] || fail "an opened copy went with the window"

say "--- setup: add a printer, change its paper, remove it"
fresh
harbor=$("$REPO/tools/cups-rig.sh" device "$RIG" harbor --everywhere --model "Harbor ET-480")
printf 'network %s "Harbor ET-480" "Harbor ET-480" "MFG:Harbor;MDL:ET-480;" ""\n' "$harbor" >"$RIG/devices"
story
theme dark
start_app
pause 1.5
listed() { LC_ALL=C lpstat -h "$CUPS_SERVER" -v 2>/dev/null | grep -q '^device for Harbor_ET_480:'; }
unlisted() { ! listed; }
paper_is() { LC_ALL=C lpoptions -h "$CUPS_SERVER" -p Harbor_ET_480 | tr ' ' '\n' | grep -qx "media=$1"; }
chord ctrl n
pause 3
picture add
click 835 152 # Add
until_true "the printer is added" listed
pause 3
picture added
click 810 245 # Paper
pause 1
key Down # A4, under Letter
key Return
until_true "the paper is A4" paper_is iso_a4_210x297mm
pause 2
picture wrongpaper
click 832 521 # Remove...
pause 1
picture remove
click 678 333 # Remove
until_true "the printer is removed" unlisted

say "--- several printers"
rig_up --printer "front-room=Front Room Laser" --kind front-room=laser \
    --printer "studio=Studio Photo" --kind studio=photo --printer "attic=Attic Inkjet" --kind attic=inkjet
story
job studio "Lighthouse at dusk.pdf" 1 picture >/dev/null
theme dark
start_app
pause 2
rows_are 1,2,3,4,5,6
picture printers
click 120 134 # the first printer in the sidebar: Attic Inkjet
pause 1
chord ctrl Tab # Front Room Laser
rows_are 1,2,3,4,5,6
click 120 194 # Front Room Laser
rows_are 1,2,3,4,5,6

say "--- no printers, and a server that goes away"
rig_up --no-printers
theme dark
APP_PID=$("$REPO/tools/run-in-rig.sh" --use "$RIG" -- "$BIN") || fail "the app did not start"
pause 3
picture noprinters
"$REPO/tools/cups-rig.sh" server "$RIG" stop
wait_log "did not answer"
picture lost
alive || fail "the app did not survive the server's going"

# The applet's icon is in the middle of the desktop. With one printer and the usual queue its
# popup has rows 56 high.
ICON="460 300"
row_y() { echo $((262 + 56 * ($1 - 1))); }
ROW_HOLD=575
ROW_TRASH=606
ROW_UNDO=574
PAUSE_AT="562 212"
OPEN_QUEUE="500 569"
icon_is() { until_true "the icon is $1" test_icon "$1"; }
test_icon() { [ "$(applet_icon)" = "$1" ]; }
popup_is() { until_true "the popup lists $1" test_popup "$1"; }
test_popup() { [ "$(applet_rows)" = "$1" ]; }
logged() { grep -c -- "applet: popup $1" "$RIG/app/app.log" || true; }
open_popup() {
    local before
    before=$(logged opened)
    click $ICON
    for _ in $(seq 100); do [ "$(logged opened)" -gt "$before" ] && break; sleep 0.1; done
    [ "$(logged opened)" -gt "$before" ] || fail "the popup did not open"
    pause 1.5
}
close_popup() {
    local before
    before=$(logged closed)
    key Escape
    for _ in $(seq 100); do [ "$(logged closed)" -gt "$before" ] && break; sleep 0.1; done
    [ "$(logged closed)" -gt "$before" ] || fail "Escape did not close the popup"
    say "ok: Escape closes the popup"
}
windows() { pgrep -P "$APPLET_PID" -c || true; }
test_windows() { [ "$(windows)" = "$1" ]; }
applet_begin() {
    fresh
    story
    theme dark
    start_applet
    icon_is "Count(6)"
    open_popup
    popup_is 1,2,3,4,5
}

say "--- popup: hold, release, delete, Undo, delete until the offer ends"
applet_begin
picture applet-popup
click $ROW_HOLD "$(row_y 2)"
job_is 2 Held
click $ROW_HOLD "$(row_y 2)"
job_is 2 Pending
click $ROW_TRASH "$(row_y 3)"
job_is 3 Held
popup_is '1,2,*3,4,5'
icon_is "Count(5)"
click $ROW_UNDO "$(row_y 3)"
job_is 3 Pending
popup_is 1,2,3,4,5
click $ROW_TRASH "$(row_y 3)"
job_is 3 Held
job_is 3 Canceled
popup_is '1,2,-3,4,5'
close_popup
open_popup
popup_is 1,2,4,5,6

say "--- popup: nothing moves under the pointer"
applet_begin
# Over a title, where no button's tooltip comes and goes.
move 450 "$(row_y 2)"
# Rows 3 to 5, and the foot of the popup. The line between them counts the new job.
held="360x168+280+$(($(row_y 3) - 28))"
foot=360x58+280+540
look "$RIG/before.png" "$held"
look "$RIG/foot.png" $foot
"$REPO/tools/cups-rig.sh" guard && cancel -h "$CUPS_SERVER" front-room-2
job front-room "Late arrival.pdf" 1 >/dev/null
popup_is '1,-2,3,4,5'
pause 1.5
look "$RIG/after.png" "$held"
look "$RIG/foot-after.png" $foot
alike "$RIG/before.png" "$RIG/after.png" || fail "the popup changed under the pointer"
alike "$RIG/foot.png" "$RIG/foot-after.png" || fail "the foot of the popup moved"
say "ok: the popup is pixel for pixel where it was"
move 100 100
popup_is 1,3,4,5,6

say "--- popup: pause and resume, and Open queue once"
applet_begin
click $PAUSE_AT
printer_is front-room Stopped
icon_is Paused
picture applet-paused
click $PAUSE_AT
printer_is front-room Printing
click $OPEN_QUEUE
until_true "Open queue starts the window" test_windows 1
wait_log " rows 1,2,3,4,5,6"

say "--- small window: opens while a job prints, says that it is printed, closes"
# small_is WHAT: the small window has been opened, or closed.
small_is() { until_true "the small window is $1" grep -q "applet: small window $1" "$RIG/app/app.log"; }
fresh
theme dark
start_applet
job front-room "a.pdf" 2 >/dev/null
small_is opened
pause 2
picture small-window
rm "$RIG/device-busy"
pause 2
picture small-window-printed
small_is closed

say "--- notifications: trouble once, also with a second applet and after a restart"
rig_up --printer "front-room=Front Room Laser" --printer "studio=Studio Photo"
theme dark
# The small window would show the trouble and the finish itself.
mkdir -p "$RIG/app/config/cosmic-ext-pressman"
echo '{"small_window":false}' >"$RIG/app/config/cosmic-ext-pressman/settings.json"
job front-room "a.pdf" 2 >/dev/null
job front-room "b.pdf" 1 >/dev/null
# Of several pages: an empty tray is told at once only while more than the last sheet is to come.
job studio "c.pdf" 3 >/dev/null
notes_start
start_applet
pause 3
[ -z "$(notes)" ] || fail "a notification with nothing to say: $(notes)"
"$REPO/tools/cups-rig.sh" state "$RIG" studio "Reason media-empty-error"
trouble='1|Out of paper|Studio Photo|default,open'
told() { [ "$(notes)" = "$1" ]; }
until_true "the trouble is told" told "$trouble"
icon_is Trouble
picture applet-trouble
second=$("$REPO/tools/run-in-rig.sh" --use "$RIG" -- "$APPLET") || fail "the second applet did not start"
pause 3
stop_applet
start_applet
pause 3
kill "$second"
told "$trouble" || fail "told again: $(notes)"
say "ok: still told once"

say "--- notifications: a finished batch once, and a click opens the queue on that printer"
rm "$RIG/device-busy"
finished_notes() { [ "$(notes | grep -c '|Printing finished|')" = 2 ]; }
until_true "both printers' batches are told" finished_notes
pause 3
[ "$(notes | wc -l)" = 3 ] || fail "told more than once: $(notes)"
touch "$RIG/device-busy"
number=$(notes | sed -n 's/^\([0-9]*\)|Printing finished|Studio Photo|.*/\1/p')
job studio "d.pdf" 1 >/dev/null
echo "$number default" >"$RIG/clicks"
until_true "the click opens the window" test_windows 1
wait_log " rows 4" # d.pdf, the studio's

say "all passed"
