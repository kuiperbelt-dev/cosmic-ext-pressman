#!/bin/bash
# Works every control of the window and of the panel applet in a virtual desktop against a
# private CUPS rig, and asks the server what happened. Also checks that nothing moves under the
# pointer, and the applet's notifications against a made-up notification server.
#
#   tools/ui-check.sh [SHOTDIR]
#
# Needs: cargo build && cargo build -p print-queue-core --example state. Exits 1 at the first
# thing that is not as it should be.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
SHOTS=${1:-}
[ -z "$SHOTS" ] || mkdir -p "$SHOTS"
source "$REPO/tools/desk.sh"
STATE=${STATE:-$REPO/target/debug/examples/state}
[ -x "${APPLET:-$REPO/target/debug/cosmic-ext-print-queue-applet}" ] || { echo "build first: cargo build" >&2; exit 1; }
[ -x "$STATE" ] || fail "build first: cargo build -p print-queue-core --example state"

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
test_two_back() { [ "$(server | grep -cE '^job [1-4] (Pending|Processing)$')" = 2 ]; }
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
# How often the made-up printer settings program has been started on this rig.
settings_starts() { grep -cs '^system-config-printer' "$RIG/app/opened" || true; }
settings_started() { [ "$(settings_starts)" = "$1" ]; }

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

say "--- Delete key and Ctrl+Z"
click $TEXT_X "$(y 3)"
key Delete
job_is 4 Held
chord ctrl z
job_is 4 Pending

say "--- the printing job is offered to start over"
click $TRASH_X "$(y 1)"
job_is 1 Held
picture stopped
click 560 560
# Another job took the printer meanwhile.
until_true "job 1 is back" is "job 1 Pending"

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
chord ctrl Up
order_is 6,2,3,4,5,
chord alt Down
order_is 2,6,3,4,5,
chord alt Up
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
move $TEXT_X "$(y 6)"
pointer rightclick
pause 1
picture rowmenu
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

say "--- the rest of the row menu"
begin
# downs N: right-clicks the job in row 3 and takes the Nth entry by the keyboard.
downs() {
    move $TEXT_X "$(y 3)"
    pointer rightclick
    pause 1
    for _ in $(seq "$1"); do key Down; done
    key Return
    pause 1
}
downs 4 # Move up
order_is 3,2,4,5,6,
move $AWAY
downs 5 # Move down: row 3 is job 2 again
order_is 3,4,2,5,6,
move $AWAY
downs 8 # Info
picture jobinfo-from-rowmenu
key Escape
# By the pointer: the Delete entry of the menu, which opens upward from the pointer here.
move $TEXT_X "$(y 3)"
pointer rightclick
pause 1
click 291 283
job_is 4 Held
chord ctrl z
job_is 4 Pending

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
click $TEXT_X "$(y 3)"
key Escape
alive || fail "Escape with a selection closed the window"
chord ctrl a
chord ctrl h
job_is 2 Held
chord ctrl h
job_is 2 Pending

say "--- pause and resume"
click 796 76
printer_is front-room Stopped
picture paused
click 796 76
printer_is front-room Printing
chord ctrl p
printer_is front-room Stopped
chord ctrl p
printer_is front-room Printing

say "--- drawers, settings and Escape"
begin
click $TEXT_X "$(y 3)"
chord ctrl i
pause 1
picture jobinfo
key Escape
chord ctrl comma
pause 1
picture settings
click 818 152 # Always
until_true "the icon setting is saved" grep -q '"icon": "Always"' "$RIG/app/config/cosmic-ext-print-queue/settings.json"
click 830 201 # Notify when finished
until_true "the notify setting is saved" grep -q '"notify_finished": false' "$RIG/app/config/cosmic-ext-print-queue/settings.json"
click 826 87 # Close
chord ctrl i
pause
key Escape
vdesk sh wtype -M ctrl -M shift -k slash -m shift -m ctrl >/dev/null
pause 1
picture shortcuts
key Escape
menu 160 166 # View
picture viewmenu
key Escape
alive || fail "Escape on the View menu closed the window"
menu 160 166 # opens at once after Escape
click 230 166 # About
pause 1
picture about
key Escape
click 879 76 # info button: the printer
pause 1
picture printer
click 530 256 # Printer settings
until_true "the printer settings program was started" grep -qs '^system-config-printer' "$RIG/app/opened"
key Escape
# The drawers are gone; Escape now clears the selection, then closes the window.
key Escape
alive || fail "the window closed before the selection was cleared"
key Escape
until_true "Escape closes the window" gone
APP_PID=""

say "--- the menu bar"
begin
entry 108 97 # Edit, Select all
entry 108 243 # Hold or release
job_is 2 Held
job_is 6 Held
chord ctrl h
job_is 2 Pending
key Escape
click $TEXT_X "$(y 2)"
entry 108 206 # Move down
order_is 3,2,4,5,6,
entry 108 170 # Move up
order_is 2,3,4,5,6,
click $TEXT_X "$(y 3)"
entry 108 133 # Print next
order_is 3,2,4,5,6,
entry 108 279 # Delete
job_is 3 Held
entry 108 60 # Undo
job_is 3 Pending
drawer=280x300+620+200 # below the printing job, whose progress moves
look "$RIG/no-drawer.png" $drawer
# changed: the right of the window shows something else than it did without a drawer.
changed() {
    look "$RIG/drawer.png" $drawer
    ! alike "$RIG/no-drawer.png" "$RIG/drawer.png"
}
unchanged() { ! changed; }
entry 160 56 # View, Info
until_true "View, Info opens a drawer" changed
pause 1
picture jobinfo-from-menu
key Escape
until_true "Escape closes it" unchanged
entry 160 93 # Settings
until_true "View, Settings opens a drawer" changed
pause 1
click 826 87 # Close
until_true "its close button closes it" unchanged
entry 66 56 # File, Printer settings
until_true "File, Printer settings starts the program" settings_started 1
entry 66 93 # File, Close
until_true "File, Close closes the window" gone
APP_PID=""

say "--- the toast's close button ends the offer"
begin
click $TRASH_X "$(y 3)"
job_is 3 Held
click 614 560
# The pointer is now below the list, which closes up.
job_is 3 Canceled

say "--- closing cancels what was deleted"
begin
click $TRASH_X "$(y 3)"
job_is 3 Held
chord ctrl w
until_true "Ctrl+W closes the window" gone
APP_PID=""
job_is 3 Canceled

say "--- finished jobs and Print again"
fresh
finished
story
theme dark
start_app
click 518 24 # Finished
rows_are 4,3,2,1
pause 1.5
picture finished
click 828 "$(y 1)" # Print again
until_true "job 4 is printing again" is "job 4 Pending"
move 250 "$(y 2)"
pointer rightclick
pause 1
key Down # past Preview and Open to Print again
key Down
key Down
key Return
until_true "a second finished job is printing again" test_two_back
click 414 24 # Queue
pause 1

# The documents the made-up previewer and default program are given.
PICTURE_X=73
docs() { echo "$RIG/app/runtime/cosmic-ext-print-queue"; }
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
refused() { until_true "job $1 is refused: $2" grep -q "job $1 is not shown: $2" "$RIG/app/app.log"; }

say "--- preview: Space, the picture, the menus"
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
click $PICTURE_X "$(y 2)"
previewed 2 "Seed order form.pdf"
touch "$RIG/close-preview" # the preview window's own close
removed
move $TEXT_X "$(y 3)"
pointer rightclick
pause 1
key Down # Preview, the first entry
key Return
previewed 3 "Kite pattern, full size.pdf"
first=$SHOWN
click $TEXT_X "$(y 4)"
key space
previewed 4 "Choir program.pdf"
until_true "the replaced copy is removed" absent "$first"
entry 108 311 # Edit, Preview: the same again closes it
removed
entry 108 311
previewed 5 "Choir program.pdf"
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
entry 108 347 # Edit, Open
until_true "Edit, Open opens too" test "$(grep -c '^xdg-open ' "$RIG/app/opened")" = 2
chord ctrl w
until_true "Ctrl+W closes the window" gone
APP_PID=""
[ -e "$given" ] || fail "an opened copy went with the window"

say "--- what cannot be shown says so"
fresh
story
theme dark
printf '%%!PS\nshowpage\n' >"$RIG/documents/drawing.ps"
"$REPO/tools/cups-rig.sh" guard
lp -h "$CUPS_SERVER" -d front-room "$RIG/documents/Choir program.pdf" "$RIG/documents/Seed order form.pdf" >/dev/null
lp -h "$CUPS_SERVER" -d front-room "$RIG/documents/drawing.ps" >/dev/null
previews_start
start_app
rows_are 1,2,3,4,5,6,7,8
pause 1.5
click $TEXT_X "$(y 7)"
key space
refused 7 SeveralFiles
pause
picture preview-several
key Down # the eighth is below the list
key space
refused 8 Kind
test_shows 0 || fail "something was shown"

say "--- finished jobs: preview only while the file is kept"
rig_up --printer "front-room=Front Room Laser" --no-files
finished
# A queue that is not empty, under a name that no finished document has.
job front-room "Waiting.pdf" 1 >/dev/null
theme dark
previews_start
start_app
click 518 24 # Finished
rows_are 4,3,2,1
pause 1.5
click $TEXT_X "$(y 1)"
key space
chord ctrl o
pause 2
test_shows 0 || fail "a discarded file was previewed"
! grep -q '^xdg-open ' "$RIG/app/opened" 2>/dev/null || fail "a discarded file was opened"
picture finished-no-files
fresh
finished
# A queue that is not empty, under a name that no finished document has.
job front-room "Waiting.pdf" 1 >/dev/null
theme dark
previews_start
start_app
click 518 24
rows_are 4,3,2,1
pause 1.5
click $TEXT_X "$(y 2)"
key space
previewed 1 "Seed order form.pdf"
picture finished-preview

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
click 120 74 # the first in the sidebar: Attic Inkjet
pause 1
chord ctrl Tab # Front Room Laser
rows_are 1,2,3,4,5,6
chord ctrl Tab # Studio Photo
rows_are 7
click 120 134 # Front Room Laser
rows_are 1,2,3,4,5,6
click 120 578 # Add or remove printers
until_true "the row under the printers starts the program" settings_started 1

say "--- without a printer settings program"
rig_up --printer "front-room=Front Room Laser" --printer "attic=Attic Inkjet"
theme dark
job front-room "a.pdf" 1 >/dev/null
mkdir -p "$RIG/app/empty"
APP_ENV="PATH=$RIG/app/empty" start_app
pause 1.5
picture no-settings-program
look "$RIG/under-list.png" 220x40+10+558
[ "$(magick "$RIG/under-list.png" -format %k info:)" = 1 ] || fail "a row under the printers leads to a program that is not there"
say "ok: nothing under the printers"
entry 66 60 # File, whose first entry is then Close
until_true "File holds only Close" gone
APP_PID=""

say "--- one printer: the settings button in its heading, and a test page"
begin
click 836 76 # the gear beside Info
until_true "the button in the heading starts the program" settings_started 1
chord ctrl i
pause 1
picture test-page
click 527 207 2 # Print test page, pressed twice
rows_are 1,2,3,4,5,6,7
pause 2
rows_are 1,2,3,4,5,6,7
say "ok: two quick presses print one page"

say "--- one printer and no printer settings program"
rig_up --printer "front-room=Front Room Laser"
theme dark
job front-room "a.pdf" 1 >/dev/null
mkdir -p "$RIG/app/empty"
APP_ENV="PATH=$RIG/app/empty" start_app
pause 1.5
click 836 76 # where the gear would be; without it Pause reaches here
printer_is front-room Stopped
! grep -qs "^system-config-printer" "$RIG/app/opened" || fail "a button leads to a program that is not there"
say "ok: no settings button"

say "--- no printers, and a server that goes away"
rig_up --no-printers
theme dark
APP_PID=$("$REPO/tools/run-in-rig.sh" --use "$RIG" -- "$BIN") || fail "the app did not start"
pause 3
picture noprinters
click 460 386 # Printer settings
until_true "the printer settings program was started" grep -qs '^system-config-printer' "$RIG/app/opened"
"$REPO/tools/cups-rig.sh" server "$RIG" stop
wait_log "did not answer"
picture lost
alive || fail "the app did not survive the server's going"

# The applet's icon is in the middle of the desktop. With one printer and the usual queue its
# popup has rows 56 high.
ICON="460 300"
row_y() { echo $((225 + 56 * ($1 - 1))); }
ROW_HOLD=575
ROW_TRASH=606
ROW_UNDO=574
PAUSE_AT="562 175"
OPEN_QUEUE="500 532"
POPUP_SETTINGS="500 570"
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

say "--- the applet's icon, with no jobs and as settings.json changes"
fresh
theme dark
start_applet
icon_is none
picture applet-none
mkdir -p "$RIG/app/config/cosmic-ext-print-queue"
echo '{"icon":"Always"}' >"$RIG/app/config/cosmic-ext-print-queue/settings.json"
icon_is plain
echo '{"icon":"WhilePrinting"}' >"$RIG/app/config/cosmic-ext-print-queue/settings.json"
icon_is none
job front-room "a.pdf" 1 >/dev/null
icon_is "Count(1)"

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

say "--- popup: the printing job is offered to start over"
applet_begin
click $ROW_TRASH "$(row_y 1)"
job_is 1 Held
popup_is '*1,2,3,4,5'
picture applet-stopped
click $ROW_UNDO "$(row_y 1)"
until_true "job 1 is back" is "job 1 Pending"

say "--- popup: nothing moves under the pointer"
applet_begin
# Over a title, where no button's tooltip comes and goes.
move 450 "$(row_y 2)"
# Rows 3 to 5, and the foot of the popup. The line between them counts the new job.
held="360x168+280+$(($(row_y 3) - 28))"
foot=360x88+280+505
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

say "--- popup: a click on a picture previews the job"
applet_begin
previews_start
closed=$(logged closed)
click 303 "$(row_y 2)"
previewed 1 "Seed order form.pdf"
popup_closed() { [ "$(logged closed)" -gt "$closed" ]; }
until_true "the popup closes" popup_closed

say "--- popup: pause and resume, and Open queue once"
applet_begin
click $PAUSE_AT
printer_is front-room Stopped
icon_is Paused
picture applet-paused
click $PAUSE_AT
printer_is front-room Printing
click $POPUP_SETTINGS
until_true "the popup's Printer settings starts the program" settings_started 1
popup_closed() { [ "$(logged closed)" -ge 1 ]; }
until_true "and closes the popup" popup_closed
open_popup
click $OPEN_QUEUE
until_true "Open queue starts the window" test_windows 1
wait_log " rows 1,2,3,4,5,6"
close_log() { grep -c "applet: popup closed" "$RIG/app/app.log"; }
[ "$(close_log)" -ge 1 ] || fail "Open queue left the popup open"

say "--- notifications: trouble once, also with a second applet and after a restart"
rig_up --printer "front-room=Front Room Laser" --printer "studio=Studio Photo"
theme dark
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
job front-room "e.pdf" 1 >/dev/null
number=$(notes | sed -n 's/^\([0-9]*\)|Printing finished|Front Room Laser|.*/\1/p')
echo "$number open" >"$RIG/clicks"
wait_log " rows 5" # e.pdf, in the front room
pause 2
test_windows 1 || fail "a second window was opened"
say "ok: the window that is open shows the other printer"

say "--- notifications: finished switched off"
rig_up --printer "front-room=Front Room Laser"
theme dark
mkdir -p "$RIG/app/config/cosmic-ext-print-queue"
echo '{"notify_finished":false}' >"$RIG/app/config/cosmic-ext-print-queue/settings.json"
job front-room "a.pdf" 1 >/dev/null
notes_start
start_applet
icon_is "Count(1)"
rm "$RIG/device-busy"
icon_is none
pause 3
[ -z "$(notes)" ] || fail "told though switched off: $(notes)"
say "ok: nothing is told"

say "--- a window 460 wide: the switch over the list, printers as icons"
# The pointer's positions are those of the desktop's size, so it starts over too.
desk_stop
wait 2>/dev/null || true
SIZE_W=460
desk_start
rig_up --printer "front-room=Front Room Laser" --printer "attic=Attic Inkjet"
story
theme dark
start_app
pause 2
picture narrow
click 47 104 # Front Room Laser
rows_are 1,2,3,4,5,6
click 328 64 # Finished
rows_are ""
click 185 64 # Queue
rows_are 1,2,3,4,5,6
click 47 578 # Add or remove printers
until_true "the plus under the printers starts the program" settings_started 1

say "all passed"
