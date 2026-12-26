#!/bin/bash
# A private CUPS server with made-up printers, run as a normal user on its own socket and
# folders. It never talks to the system's CUPS: see guard().
#
#   cups-rig.sh start DIR [options]   start in DIR (new, under /tmp: AppArmor lets cupsd write there)
#   cups-rig.sh stop DIR              stop what start started
#   cups-rig.sh server DIR stop|start stop or start the CUPS server alone; jobs stay
#   cups-rig.sh pages DIR JOB N       report that the printer has done N pages of job JOB, which
#                                     must not be on a printer: stopping the server ends that
#   cups-rig.sh state DIR PRINTER LINE...
#                                     add lines of printers.conf to a printer: "Reason
#                                     media-empty-error", "Attribute marker-levels 62,9"
#   cups-rig.sh ipp DIR PRINTER [OPTIONS]
#                                     add a printer reached by IPP, with a PCL driver: a
#                                     made-up one of its own on 127.0.0.1 that prints slowly.
#                                     OPTIONS are those of made-up-printer.py; its logs are in
#                                     DIR/PRINTER
#   cups-rig.sh guard                 check that CUPS_SERVER names a rig's socket
#   eval "$(cups-rig.sh env DIR)"     point this shell at the rig
#
# Options of start:
#   --printer NAME[=DESCRIPTION]
#                     add a printer (repeatable; default: front-room)
#   --no-printers     add none
#   --kind NAME=KIND  give the printer NAME a PPD that says what it is (repeatable): laser,
#                     inkjet, photo, all-in-one, large-format, label or pdf. Without one the
#                     queue is raw and says nothing.
#   --seconds N       a job stays on the printer at least N seconds (default 0)
#   --no-files        CUPS does not keep the files of finished jobs
#   --not-admin       this user may not run the server's printers or others' jobs
#   --parent PID      stop by itself when process PID is gone
#   --bus             run a private D-Bus in DIR/bus, where CUPS announces changes
#
# While DIR/device-busy exists, the made-up device keeps every job on the printer.
set -euo pipefail

here=$(dirname "$(readlink -f "$0")")
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS

die() { echo "cups-rig: $*" >&2; exit 1; }

# Succeeds only for the socket of a rig. Everything else is refused: no server named, any
# network address (localhost:631 is the system's), the system's socket by any path to it,
# and any socket without a rig's marker beside it.
guard() {
    local server="${1-}" real
    [ -n "$server" ] || die "refused: CUPS_SERVER is not set"
    case "$server" in
        /*) ;;
        *) die "refused: $server is not a socket path" ;;
    esac
    real=$(realpath -m -- "$server")
    case "$real" in
        /run/* | /var/run/*) die "refused: $server is the system's" ;;
    esac
    [ "$(basename -- "$real")" = cups.sock ] && [ -f "$(dirname -- "$real")/rig.marker" ] ||
        die "refused: $server is not a rig's socket"
}

# Every CUPS program runs through here.
cups() {
    guard "$CUPS_SERVER"
    "$@"
}

# A PPD for a made-up printer of one kind. Its queue takes PDF as it is.
ppd() {
    local model color=False scanner=False sizes
    local letter="Letter:612:792 A4:595:842"
    case "$1" in
        laser) model="Acme Laser 400" sizes=$letter ;;
        inkjet) model="Acme Inkjet 20" color=True sizes=$letter ;;
        photo) model="Acme Photo Printer 4" color=True sizes="4x6:288:432 5x7:360:504" ;;
        all-in-one) model="Acme Office 30" color=True scanner=True sizes=$letter ;;
        large-format) model="Acme Plotter 36" color=True sizes="A1:1684:2384 A0:2384:3370" ;;
        label) model="Acme Label 60" sizes="w162h90:162:90 w288h432:288:432" ;;
        pdf) model="Generic CUPS-PDF Printer" color=True sizes=$letter ;;
        *) die "unknown kind $1" ;;
    esac
    cat <<PPD
*PPD-Adobe: "4.3"
*FormatVersion: "4.3"
*FileVersion: "1.0"
*LanguageVersion: English
*LanguageEncoding: ISOLatin1
*PCFileName: "RIG.PPD"
*Manufacturer: "Acme"
*Product: "($model)"
*ModelName: "$model"
*NickName: "$model"
*PSVersion: "(3010.000) 0"
*ColorDevice: $color
*cupsFilter2: "application/pdf application/pdf 0 -"
PPD
    [ $scanner = False ] || echo '*APICADriver: True'
    local key size name width height first=${sizes%%:*}
    for key in PageSize PageRegion; do
        printf '*OpenUI *%s: PickOne\n*OrderDependency: 10 AnySetup *%s\n*Default%s: %s\n' "$key" "$key" "$key" "$first"
        for size in $sizes; do
            IFS=: read -r name width height <<<"$size"
            printf '*%s %s: "<</PageSize[%s %s]>>setpagedevice"\n' "$key" "$name" "$width" "$height"
        done
        printf '*CloseUI: *%s\n' "$key"
    done
    for key in ImageableArea PaperDimension; do
        echo "*Default$key: $first"
        for size in $sizes; do
            IFS=: read -r name width height <<<"$size"
            if [ $key = ImageableArea ]; then
                echo "*$key $name: \"0 0 $width $height\""
            else
                echo "*$key $name: \"$width $height\""
            fi
        done
    done
}

start() {
    local dir="$1" seconds=0 files=Yes admin=yes parent="" printers=() none=no bus=no
    local -A kinds=()
    shift
    while [ $# -gt 0 ]; do
        case "$1" in
            --printer) printers+=("$2"); shift 2 ;;
            --no-printers) none=yes; shift ;;
            --kind) kinds[${2%%=*}]=${2#*=}; shift 2 ;;
            --seconds) seconds="$2"; shift 2 ;;
            --no-files) files=No; shift ;;
            --not-admin) admin=no; shift ;;
            --parent) parent="$2"; shift 2 ;;
            --bus) bus=yes; shift ;;
            *) die "unknown option $1" ;;
        esac
    done
    [ ${#printers[@]} -gt 0 ] || [ $none = yes ] || printers=(front-room)

    mkdir -p -- "$dir"
    dir=$(realpath -- "$dir")
    case "$dir" in
        /tmp/?*) ;;
        *) die "the folder must be under /tmp" ;;
    esac
    [ -z "$(ls -A -- "$dir")" ] || die "$dir is not empty"
    chmod 700 "$dir"
    mkdir "$dir"/{etc,spool,spool/tmp,cache,state,log}
    echo "private CUPS rig" >"$dir/rig.marker"
    # A start that fails leaves nothing running.
    trap 'stop "$dir"' EXIT

    local group system
    group=$(id -gn)
    system=$group
    [ $admin = yes ] || system=root

    cat >"$dir/etc/cups-files.conf" <<CONF
ServerRoot $dir/etc
RequestRoot $dir/spool
TempDir $dir/spool/tmp
CacheDir $dir/cache
StateDir $dir/state
AccessLog $dir/log/access_log
ErrorLog $dir/log/error_log
PageLog $dir/log/page_log
LogFileGroup $group
SystemGroup $system
PeerCred on
SetEnv DBUS_SYSTEM_BUS_ADDRESS unix:path=$dir/bus
CONF
    {
        cat <<CONF
Listen $dir/cups.sock
Browsing No
WebInterface No
LogLevel info
AccessLogLevel all
DefaultAuthType Basic
MaxLogSize 0
PreserveJobHistory Yes
PreserveJobFiles $files
<Location />
  Order allow,deny
</Location>
CONF
        # The access rules CUPS ships with.
        sed -n '/^<Policy default>/,/^<\/Policy>/p' /usr/share/cups/cupsd.conf.default
    } >"$dir/etc/cupsd.conf"

    if [ $bus = yes ]; then
        cat >"$dir/etc/bus.conf" <<CONF
<busconfig>
  <type>system</type>
  <listen>unix:path=$dir/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
  </policy>
</busconfig>
CONF
        dbus-daemon --config-file="$dir/etc/bus.conf" --nofork --nopidfile >"$dir/log/bus.log" 2>&1 &
        echo $! >"$dir/bus.pid"
        wait_for test -S "$dir/bus"
    fi

    python3 -I "$here/slow-printer.py" "$dir" "$seconds" >"$dir/log/device.log" 2>&1 &
    echo $! >"$dir/device.pid"
    wait_for test -s "$dir/device.port"

    export CUPS_SERVER="$dir/cups.sock"
    cupsd_in "$dir"
    wait_for test -S "$CUPS_SERVER"
    guard "$CUPS_SERVER"
    wait_for cups lpstat -h "$CUPS_SERVER" -r

    if [ $admin = no ]; then
        # Adding printers needs rights this rig is about to withhold.
        sed -i "s/^SystemGroup .*/SystemGroup $group/" "$dir/etc/cups-files.conf"
        restart "$dir"
    fi
    local name port
    port=$(cat "$dir/device.port")
    for name in "${printers[@]}"; do
        local title=${name#*=}
        name=${name%%=*}
        local model=(-m raw)
        if [ -n "${kinds[$name]-}" ]; then
            ppd "${kinds[$name]}" >"$dir/$name.ppd"
            model=(-P "$dir/$name.ppd")
        fi
        cups /usr/sbin/lpadmin -h "$CUPS_SERVER" -p "$name" -D "$title" -E -v "socket://127.0.0.1:$port" "${model[@]}" 2>"$dir/log/lpadmin.log" ||
            die "could not add $name: $(cat "$dir/log/lpadmin.log")"
    done
    if [ $admin = no ]; then
        sed -i "s/^SystemGroup .*/SystemGroup root/" "$dir/etc/cups-files.conf"
        restart "$dir"
    fi

    if [ -n "$parent" ]; then
        (
            while kill -0 "$parent" 2>/dev/null; do sleep 1; done
            stop "$dir"
        ) >/dev/null 2>&1 </dev/null &
    fi
    trap - EXIT
    echo "$CUPS_SERVER"
}

wait_for() {
    local i
    for i in $(seq 1 200); do
        "$@" >/dev/null 2>&1 && return 0
        sleep 0.05
    done
    die "gave up waiting for: $*"
}

# Ends the process whose id is in FILE, if it is still the one working in DIR.
end() {
    local dir="$1" file="$1/$2" pid
    [ -f "$file" ] || return 0
    pid=$(cat "$file")
    if tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -qF -- "$dir/"; then
        kill "$pid" 2>/dev/null || true
    elif tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -qF -- "slow-printer.py $dir "; then
        kill "$pid" 2>/dev/null || true
    fi
    while kill -0 "$pid" 2>/dev/null && [ -d "/proc/$pid" ] && ! grep -q '^State:.Z' "/proc/$pid/status" 2>/dev/null; do
        sleep 0.05
    done
    rm -f -- "$file"
}

restart() {
    local dir="$1"
    end "$dir" cupsd.pid
    run_server "$dir"
}

# The server never sees the system's bus, only the rig's (which may not exist).
cupsd_in() {
    DBUS_SYSTEM_BUS_ADDRESS="unix:path=$1/bus" \
        /usr/sbin/cupsd -f -c "$1/etc/cupsd.conf" -s "$1/etc/cups-files.conf" >>"$1/log/cupsd.out" 2>&1 &
    echo $! >"$1/cupsd.pid"
}

run_server() {
    local dir="$1"
    rm -f -- "$dir/cups.sock"
    cupsd_in "$dir"
    wait_for test -S "$dir/cups.sock"
    wait_for cups lpstat -h "$dir/cups.sock" -r
}

server() {
    local dir
    dir=$(realpath -- "$1")
    [ -f "$dir/rig.marker" ] || die "$dir is not a rig"
    export CUPS_SERVER="$dir/cups.sock"
    case "$2" in
        stop) end "$dir" cupsd.pid; rm -f -- "$dir/cups.sock" ;;
        start) run_server "$dir" ;;
        *) die "server: stop or start" ;;
    esac
}

# Both change a file cupsd holds in memory, so it is stopped for the change.
pages() {
    local dir
    dir=$(realpath -- "$1")
    server "$dir" stop
    python3 -I - "$dir/spool/$(printf 'c%05d' "$2")" "$3" <<'PY'
import struct, sys
path, count = sys.argv[1], int(sys.argv[2])
data = bytearray(open(path, "rb").read())
for name in (b"job-media-sheets-completed", b"job-impressions-completed"):
    # The name, then the value's length and the value.
    at = data.find(name)
    if at >= 0:
        at += len(name) + 2
        data[at:at + 4] = struct.pack(">i", count)
open(path, "wb").write(data)
PY
    server "$dir" start
}

state() {
    local dir printer
    dir=$(realpath -- "$1")
    printer=$2
    shift 2
    # Stopping the server ends a job that is on a printer, so the printer is paused over it.
    export CUPS_SERVER="$dir/cups.sock"
    local enabled=yes
    cups lpstat -h "$CUPS_SERVER" -p "$printer" | grep -q disabled && enabled=no
    cups /usr/sbin/cupsdisable -h "$CUPS_SERVER" "$printer"
    server "$dir" stop
    python3 -I - "$dir/etc/printers.conf" "$printer" "$@" <<'PY'
import re, sys
path, printer, lines = sys.argv[1], sys.argv[2], sys.argv[3:]
text = open(path).read()
head = re.search(r"<(Default)?Printer %s>\n" % re.escape(printer), text)
if not head:
    sys.exit("no such printer: " + printer)
open(path, "w").write(text[: head.end()] + "".join(l + "\n" for l in lines) + text[head.end() :])
PY
    server "$dir" start
    [ $enabled = no ] || cups /usr/sbin/cupsenable -h "$CUPS_SERVER" "$printer"
}

ipp() {
    local dir name
    dir=$(realpath -- "$1")
    name=$2
    shift 2
    [ -f "$dir/rig.marker" ] || die "$dir is not a rig"
    export CUPS_SERVER="$dir/cups.sock"
    mkdir "$dir/$name"
    python3 -I "$here/made-up-printer.py" "$dir/$name" "$@" >"$dir/$name/printer.log" 2>&1 &
    echo $! >"$dir/$name.ipp.pid"
    wait_for test -s "$dir/$name/ipp.port"
    cups /usr/sbin/lpadmin -h "$CUPS_SERVER" -p "$name" -E \
        -v "ipp://127.0.0.1:$(cat "$dir/$name/ipp.port")/ipp/print" \
        -m drv:///sample.drv/generpcl.ppd 2>"$dir/log/lpadmin.log" ||
        die "could not add $name: $(cat "$dir/log/lpadmin.log")"
}

stop() {
    local dir
    [ -d "$1" ] || return 0
    dir=$(realpath -- "$1")
    [ -f "$dir/rig.marker" ] || die "$dir is not a rig"
    rm -f -- "$dir/device-busy"
    end "$dir" cupsd.pid
    end "$dir" device.pid
    local file
    for file in "$dir"/*.ipp.pid; do
        end "$dir" "${file##*/}"
    done
    end "$dir" bus.pid
}

command="${1-}"
[ $# -eq 0 ] || shift
case "$command" in
    start) start "$@" ;;
    stop) stop "$1" ;;
    server) server "$1" "$2" ;;
    pages) pages "$1" "$2" "$3" ;;
    state) state "$@" ;;
    ipp) ipp "$@" ;;
    guard) guard "${CUPS_SERVER-}" ;;
    env) printf 'export CUPS_SERVER=%q\n' "$(realpath -- "$1")/cups.sock" ;;
    *) die "usage: cups-rig.sh start DIR [options] | stop DIR | server DIR stop|start | pages DIR JOB N | state DIR PRINTER LINE... | ipp DIR PRINTER | guard | env DIR" ;;
esac
