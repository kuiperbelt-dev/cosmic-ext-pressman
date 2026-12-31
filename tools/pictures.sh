#!/bin/bash
# Pictures of the window's screens, dark, light and with everything at 125 %, in a virtual
# desktop against a private CUPS rig.
#
#   tools/pictures.sh OUTDIR [SCREEN...]
#
# SCALE=2 takes them at double size, as the manual has them.
#
# Writes OUTDIR/SCREEN-dark.png and -light.png; "large" and "largeprinters" are at 125 %.
# There is no picture of a missing filter: CUPS takes that reason off a printer whose filters
# are all there, and AppArmor keeps it from running any that a rig would bring.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:?usage: pictures.sh OUTDIR [SCREEN...]}
shift
SCREENS=${*:-main kinds filemenu applet queue selected rowmenu reorder settle deleted stopped paused finished nohistory lastused jobinfo
    supplies settings shortcuts about add setup envelope printers trouble noprinters large largeprinters}
mkdir -p "$OUT"
source "$REPO/tools/desk.sh"

y() { echo $((86 + 60 * $1)); }

state() { "$REPO/tools/cups-rig.sh" state "$RIG" "$@"; }

# The front room's laser printer, and whatever printers follow it.
front() {
    rig_up --printer "front-room=Front Room Laser" --kind front-room=laser "$@"
}

# Puts the front room's printer behind IPP with five pages on paper, so its job shows a page number.
counting() {
    "$REPO/tools/cups-rig.sh" ipp "$RIG" front-room --pages 12
    "$REPO/tools/cups-rig.sh" guard && /usr/sbin/lpadmin -h "$CUPS_SERVER" -p front-room -P "$RIG/front-room.ppd"
    echo 5 >"$RIG/front-room/paper"
}

# Gives a printer a device of its own, or the window says that it is the same one as another, and Letter, the
# paper of the rig's region.
apart() {
    local p
    for p in "$@"; do
        "$REPO/tools/cups-rig.sh" ipp "$RIG" "$p" --pages 12
        "$REPO/tools/cups-rig.sh" guard && /usr/sbin/lpadmin -h "$CUPS_SERVER" -p "$p" -P "$RIG/$p.ppd"
    done
    # Only the rig's own names: `lpstat -e` also lists the real printers on the network.
    for p in $(LC_ALL=C lpstat -h "$CUPS_SERVER" -e | grep -xE "front-room|studio|attic|label"); do
        "$REPO/tools/cups-rig.sh" guard && /usr/sbin/lpadmin -h "$CUPS_SERVER" -p "$p" -o PageSize=Letter
    done
}

# Three more printers.
several() {
    front --printer "studio=Studio Photo" --kind studio=photo \
        --printer "attic=Attic Inkjet" --kind attic=inkjet \
        --printer "label=Label Maker" --kind label=label
    story
    job studio "Lighthouse at dusk.pdf" 1 picture >/dev/null
}

scene() {
    case $1 in
    printers | largeprinters)
        several
        "$REPO/tools/cups-rig.sh" guard && /usr/sbin/cupsdisable -h "$CUPS_SERVER" attic
        ;;
    trouble)
        several
        job attic "Recipe cards.pdf" 6 cards >/dev/null
        job label "Recipe cards.pdf" 6 cards >/dev/null
        # Each change restarts the server, which would end a job that is on a printer.
        local p
        for p in front-room studio attic label; do
            "$REPO/tools/cups-rig.sh" guard && /usr/sbin/cupsdisable -h "$CUPS_SERVER" "$p"
        done
        state front-room "Reason media-empty-error"
        state studio "Reason offline-report"
        state attic "Reason media-jam-error"
        for p in front-room studio attic label; do
            "$REPO/tools/cups-rig.sh" guard && /usr/sbin/cupsenable -h "$CUPS_SERVER" "$p"
        done
        ;;
    noprinters) rig_up --no-printers ;;
    # A printer on the network that is not set up yet, or is.
    add | setup)
        front --printer "studio=Studio Photo" --kind studio=photo
        apart studio
        local harbor
        harbor=$("$REPO/tools/cups-rig.sh" device "$RIG" harbor --everywhere --model "Harbor ET-480")
        printf 'network %s "Harbor ET-480" "Harbor ET-480" "MFG:Harbor;MDL:ET-480;" ""\n' "$harbor" >"$RIG/devices"
        story
        ;;
    envelope)
        rig_up --no-printers
        "$REPO/tools/cups-rig.sh" everywhere "$RIG" "Harbor-Laser" --envelopes >/dev/null
        ;;
    # The window the manual opens with: three printers.
    main)
        front --printer "studio=Studio Photo" --kind studio=photo \
            --printer "attic=Attic Inkjet" --kind attic=inkjet
        apart studio
        counting
        story
        job studio "Lighthouse at dusk.pdf" 1 picture >/dev/null
        ;;
    # One printer of each sort, and a raw queue, which says nothing.
    kinds)
        front --printer "attic=Attic Inkjet" --kind attic=inkjet \
            --printer "label=Label Maker" --kind label=label \
            --printer "office=Office" --kind office=all-in-one \
            --printer "pdf=Save as PDF" --kind pdf=pdf \
            --printer "plotter=Plan Plotter" --kind plotter=large-format \
            --printer "shed=Shed" \
            --printer "studio=Studio Photo" --kind studio=photo
        story
        ;;
    finished)
        front
        finished
        story
        ;;
    nohistory) front ;;
    # Nothing waiting: the window opens on the studio's printer, where printing happened last.
    lastused)
        front --printer "studio=Studio Photo" --kind studio=photo \
            --printer "attic=Attic Inkjet" --kind attic=inkjet
        finished attic
        pause 1.5
        finished studio
        ;;
    *)
        front
        case $1 in applet | selected | jobinfo | settings) counting ;; esac
        story
        [ "$1" != supplies ] || supplies front-room
        ;;
    esac
}

# Types lines into the field that has the keyboard.
lines() {
    local line first=yes
    for line in "$@"; do
        [ $first = yes ] || key Return
        first=no
        vdesk type "$line" >/dev/null
        pause 0.5
    done
}

# What brings the screen up once the app is.
act() {
    case $1 in
    selected)
        click 250 "$(y 3)"
        pointer "press ctrl"
        click 250 "$(y 4)"
        click 250 "$(y 6)"
        pointer "release ctrl"
        ;;
    rowmenu)
        move 250 "$(y 3)"
        pointer rightclick
        ;;
    reorder)
        move 250 "$(y 4)"
        pointer down "wait 0.2" "move 250 $(($(y 4) - 40))" "wait 0.2" \
            "move 250 $(($(y 2) - 20))" "wait 0.4"
        ;;
    settle)
        move 450 "$(y 4)"
        "$REPO/tools/cups-rig.sh" guard && cancel -h "$CUPS_SERVER" front-room-2
        job front-room "Late arrival.pdf" 1 >/dev/null
        ;;
    deleted) click 867 "$(y 3)" ;;
    stopped) click 867 "$(y 1)" ;;
    paused) click 796 76 ;;
    # By key: the switch moves with the width.
    nohistory) chord ctrl 2 ;;
    finished)
        chord ctrl 2
        ;;
    jobinfo)
        click 250 "$(y 1)"
        chord ctrl i
        ;;
    supplies) chord ctrl i ;;
    add)
        chord ctrl n
        pause 3
        ;;
    setup)
        chord ctrl n
        pause 3
        click 835 152 # Add
        pause 5
        ;;
    # The keyboard is in the field To from the start.
    envelope)
        lines "Maple Street Library" "240 Maple Street" "Portland, ME 04101"
        click 177 277 # From
        lines "June Harper" "18 Orchard Lane" "Portland, ME 04103"
        ;;
    # With the applet in the panel, its settings can be changed.
    settings)
        local panel="$RIG/app/config/cosmic/com.system76.CosmicPanel.Panel/v1"
        mkdir -p "$panel"
        echo 'Some(["dev.kuiperbelt.Pressman.Applet"])' >"$panel/plugins_center"
        pause 1
        chord ctrl comma
        ;;
    shortcuts) vdesk sh wtype -M ctrl -M shift -k slash -m shift -m ctrl >/dev/null ;;
    about)
        click 128 24
        click 178 310
        ;;
    # The sidebar, from the top: Attic Inkjet, Front Room Laser, Label Maker, Studio Photo.
    printers | largeprinters) ;;
    filemenu) click 30 24 ;;
    # The icon is in the middle of the screen.
    applet) click 460 300 ;;
    trouble) click 120 189 ;;
    esac
}

desk_start
for name in $SCREENS; do
    for mode in dark light; do
        say "$name, $mode"
        scene "$name"
        theme "$mode"
        if [ "$name" = applet ]; then
            start_applet
        elif [ "$name" = envelope ]; then
            APP_PID=$("$REPO/tools/run-in-rig.sh" --use "$RIG" -- "$BIN" --envelope)
            pause 2
        elif [[ $name = @(noprinters|nohistory|lastused) ]]; then
            # With nothing queued the app logs no rows to wait for.
            APP_PID=$("$REPO/tools/run-in-rig.sh" --use "$RIG" -- "$BIN")
        else
            if [[ $name = large* ]]; then
                vdesk sh swaymsg output HEADLESS-1 scale 1.25 >/dev/null
            fi
            start_app
        fi
        pause 2
        # The page count of a job is asked for once the window is up.
        case $name in main | selected | jobinfo | settings) pause 6 ;; esac
        act "$name"
        pause 1.5
        # At double size the window is drawn again only once the pointer moves.
        if [ "${SCALE:-1}" != 1 ] && [[ $name != @(applet|rowmenu|reorder|settle|filemenu) ]]; then
            move 450 590
            pause 1
            move 460 590
            pause 1
        fi
        shot "$OUT/$name-$mode.png"
        # The popup alone.
        [ "$name" != applet ] ||
            magick "$OUT/$name-$mode.png" -crop "$((360 * ${SCALE:-1}))x$((422 * ${SCALE:-1}))+$((275 * ${SCALE:-1}))+$((178 * ${SCALE:-1}))" +repage "$OUT/$name-$mode.png"
        [ "$name" != reorder ] || pointer up
        [ -z "${KEEPLOG:-}" ] || cp "$RIG/app/app.log" "$OUT/$name-$mode.log"
        move 450 40
        rig_down
    done
done
