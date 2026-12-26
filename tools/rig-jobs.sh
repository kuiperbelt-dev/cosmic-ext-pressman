#!/bin/bash
# Sends made-up documents to a rig's printers.
#
#   rig-jobs.sh DIR PRINTER TITLE PAGES [kind] [padding] [-- lp options]
#
# Prints the job's number. Refuses anything but a rig, by the rig's own guard.
set -euo pipefail
here=$(dirname "$(readlink -f "$0")")
dir=$(realpath -- "${1:?rig folder}")
printer=${2:?printer}
title=${3:?title}
pages=${4:?pages}
kind=${5:-text}
padding=${6:-0}
shift $(($# > 6 ? 6 : $#))
[ "${1-}" != -- ] || shift

export CUPS_SERVER="$dir/cups.sock"
"$here/cups-rig.sh" guard
mkdir -p "$dir/documents"
file="$dir/documents/$title"
python3 -I "$here/make-document.py" "$file" "$pages" "$kind" "$padding"
# "request id is front-room-3 (1 file(s))"
said=$(LC_ALL=C lp -h "$CUPS_SERVER" -d "$printer" -t "$title" "$@" "$file")
said=${said#request id is "$printer"-}
echo "${said%% *}"
