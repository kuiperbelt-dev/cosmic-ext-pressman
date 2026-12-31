#!/usr/bin/env python3
"""A made-up IPP printer on 127.0.0.1 that takes documents at once and prints them slowly,
with a page count of its own that is known at every moment.

Usage: made-up-printer.py DIR [--pages N] [--seconds-per-page S] [--count MODE]

Writes its port to DIR/ipp.port. A job has N pages for each copy. Its count of pages on paper
is the number in DIR/paper when that file exists, and otherwise grows by one every S seconds
from when the job is sent. MODE is what the printer tells a client that is not CUPS:
    pages   impressions and sheets (the default)
    none    a job's state, without any count
CUPS's own backend is always answered in full.

With --everywhere it says what an IPP Everywhere printer says, so CUPS can add it without a
driver, and DIR/jobs.log gets a line per document: media, sides, color mode, paper type, quality, tray and
top margin as sent, and the job name. --model names it.

With --photo as well it is a photo printer: paper types, three qualities, two trays and sizes it prints
without a border.

With --envelopes as well it takes envelopes, from a manual feed, and keeps every document it is sent as
DIR/document-N.

With --answer-after S it takes S seconds to say what it is, like a printer that is waking up.

With --inks it reports supplies: NAME:TYPE:#RRGGBB for each, commas between. With --sources it says where paper goes
in (media-source-supported; with --envelopes, instead of the manual feed), with --bins where pages come out (output-bin-supported), both as words with commas between.

While DIR/reasons exists, its words are the printer's state reasons.

DIR/requests.log gets a line per request: seconds, "cups" or "other", the operation's number.
DIR/paper.log gets a line each time the count of the printing job changes: seconds, count.
"""
import argparse
import os
import socket
import struct
import threading
import time

parser = argparse.ArgumentParser()
parser.add_argument("directory")
parser.add_argument("--pages", type=int, default=4)
parser.add_argument("--seconds-per-page", type=float, default=3.0)
parser.add_argument("--count", choices=["pages", "none"], default="pages")
parser.add_argument("--everywhere", action="store_true")
parser.add_argument("--model", default="Acme Everywhere 5")
parser.add_argument("--photo", action="store_true")
parser.add_argument("--envelopes", action="store_true")
parser.add_argument("--answer-after", type=float, default=0.0)
parser.add_argument("--inks", default="")
parser.add_argument("--sources", default="")
parser.add_argument("--ready", default="", help="the paper it is set for, an IPP media name")
parser.add_argument("--bins", default="")
args = parser.parse_args()
directory = args.directory

PRINT_JOB, VALIDATE_JOB, CREATE_JOB, SEND_DOCUMENT = 2, 4, 5, 6
CANCEL_JOB, GET_JOB, GET_JOBS, GET_PRINTER = 8, 9, 10, 11
INTEGER, BOOLEAN, ENUM, RESOLUTION, RANGE = 0x21, 0x22, 0x23, 0x32, 0x33
TEXT, NAME, KEYWORD, URI, CHARSET, LANGUAGE, MIME = 0x41, 0x42, 0x44, 0x45, 0x47, 0x48, 0x49

lock = threading.Lock()
jobs = {}


def note(name, line):
    with lock, open(os.path.join(directory, name), "a") as out:
        out.write("%.3f %s\n" % (time.time(), line))


def paper(job):
    """Pages on paper."""
    total = args.pages * job["copies"]
    try:
        with open(os.path.join(directory, "paper")) as f:
            return min(int(f.read().strip() or 0), total)
    except (OSError, ValueError):
        if job["sent"] is None:
            return 0
        return min(int((time.monotonic() - job["sent"]) / args.seconds_per_page), total)


def state(job):
    if job["canceled"]:
        return 7
    if job["sent"] is None:
        return 3
    return 9 if paper(job) >= args.pages * job["copies"] else 5


def read_attributes(body):
    """The attributes of a request, by name; the first value of each."""
    found, at, member = {}, 8, None
    while at < len(body):
        tag = body[at]
        at += 1
        if tag == 3:
            break
        if tag < 0x10:
            continue
        length = struct.unpack(">H", body[at : at + 2])[0]
        name = body[at + 2 : at + 2 + length].decode("utf-8", "replace")
        at += 2 + length
        length = struct.unpack(">H", body[at : at + 2])[0]
        value = body[at + 2 : at + 2 + length]
        at += 2 + length
        # A member of a collection: its name is a value, and its value comes next.
        if tag == 0x4A:
            member = value.decode("utf-8", "replace")
            continue
        if not name and member:
            name, member = member, None
        if not name or name in found:
            continue
        if tag in (INTEGER, ENUM):
            found[name] = struct.unpack(">i", value)[0]
        else:
            found[name] = value.decode("utf-8", "replace")
    return found


def attribute(tag, name, *values):
    out = b""
    for i, value in enumerate(values):
        if tag in (INTEGER, ENUM):
            data = struct.pack(">i", value)
        elif tag == BOOLEAN:
            data = bytes([value])
        elif tag == RESOLUTION:
            data = struct.pack(">iib", value, value, 3)
        elif tag == RANGE:
            data = struct.pack(">ii", *value)
        else:
            data = value.encode()
        label = name.encode() if i == 0 else b""
        out += bytes([tag]) + struct.pack(">H", len(label)) + label
        out += struct.pack(">H", len(data)) + data
    return out


def collection(name, members):
    """A collection: members are (name, value bytes of attribute()) pairs without their names."""
    label = name.encode()
    out = b"\x34" + struct.pack(">H", len(label)) + label + b"\x00\x00"
    for member, tag, value in members:
        out += b"\x4a\x00\x00" + struct.pack(">H", len(member)) + member.encode()
        if tag is None:
            out += value
        else:
            data = struct.pack(">i", value) if tag in (INTEGER, ENUM) else value.encode()
            out += bytes([tag]) + b"\x00\x00" + struct.pack(">H", len(data)) + data
    return out + b"\x37\x00\x00\x00\x00"


def media_col(width, height, margin):
    size = collection("", [("x-dimension", INTEGER, width), ("y-dimension", INTEGER, height)])
    edges = [("media-%s-margin" % edge, INTEGER, margin) for edge in ("top", "bottom", "left", "right")]
    return [("media-size", None, size)] + edges


def photo():
    sizes = [(21590, 27940), (21000, 29700), (10160, 15240), (12700, 17780)]
    out = attribute(
        KEYWORD, "media-type-supported", "stationery", "photographic-glossy", "photographic-matte", "envelope"
    )
    out += attribute(ENUM, "print-quality-supported", 3, 4, 5)
    out += attribute(ENUM, "print-quality-default", 4)
    out += attribute(KEYWORD, "media-source-supported", "auto", "main", "rear")
    entries = [media_col(w, h, m) for w, h in sizes for m in ((423, 0) if w < 20000 else (423,))]
    for i, entry in enumerate(entries):
        out += collection("media-col-database" if i == 0 else "", entry)
    out += collection("media-col-default", media_col(21590, 27940, 423) + [("media-type", KEYWORD, "stationery")])
    return out


ENVELOPES = {
    "na_number-10_4.125x9.5in": (10477, 24130),
    "iso_dl_110x220mm": (11000, 22000),
    "iso_c5_162x229mm": (16200, 22900),
    "na_monarch_3.875x7.5in": (9842, 19050),
}


def envelopes():
    out = attribute(KEYWORD, "media-type-supported", "stationery", "envelope")
    if not args.sources:
        out += attribute(KEYWORD, "media-source-supported", "auto", "main", "manual")
    sizes = [(21590, 27940), (21000, 29700)] + list(ENVELOPES.values())
    for i, (width, height) in enumerate(sizes):
        out += collection("media-col-database" if i == 0 else "", media_col(width, height, 423))
    out += collection("media-col-default", media_col(21590, 27940, 423) + [("media-type", KEYWORD, "stationery")])
    return out


def keep(body):
    """The document after a request's attributes."""
    at = 8
    while at < len(body) and body[at] != 3:
        at += 1
        if body[at - 1] >= 0x10:
            for _ in range(2):
                at += 2 + struct.unpack(">H", body[at : at + 2])[0]
    document = body[at + 1 :]
    if args.envelopes and document:
        number = 1
        while os.path.exists(os.path.join(directory, "document-%d" % number)):
            number += 1
        with open(os.path.join(directory, "document-%d" % number), "wb") as out:
            out.write(document)


def job_group(number, job, ours):
    group = b"\x02" + attribute(INTEGER, "job-id", number)
    group += attribute(URI, "job-uri", "ipp://127.0.0.1/jobs/%d" % number)
    group += attribute(NAME, "job-name", job["name"])
    group += attribute(NAME, "job-originating-user-name", job["user"])
    group += attribute(ENUM, "job-state", state(job))
    group += attribute(KEYWORD, "job-state-reasons", "job-printing" if state(job) == 5 else "none")
    if not (ours and args.count == "none"):
        done = paper(job)
        group += attribute(INTEGER, "job-impressions-completed", done)
        group += attribute(INTEGER, "job-media-sheets-completed", done)
    return group


def printer_group():
    busy = any(state(j) == 5 for j in jobs.values())
    group = b"\x04" + attribute(NAME, "printer-name", "made-up")
    group += attribute(ENUM, "printer-state", 4 if busy else 3)
    try:
        with open(os.path.join(directory, "reasons")) as f:
            reasons = f.read().split() or ["none"]
    except OSError:
        reasons = ["none"]
    group += attribute(KEYWORD, "printer-state-reasons", *reasons)
    if args.ready:
        group += attribute(KEYWORD, "media-ready", args.ready)
    group += attribute(BOOLEAN, "printer-is-accepting-jobs", 1)
    group += attribute(KEYWORD, "ipp-versions-supported", "1.1", "2.0")
    group += attribute(
        ENUM, "operations-supported",
        PRINT_JOB, VALIDATE_JOB, CREATE_JOB, SEND_DOCUMENT, CANCEL_JOB, GET_JOB, GET_JOBS, GET_PRINTER,
    )
    formats = ["application/octet-stream", "application/pdf", "application/vnd.hp-PCL", "application/postscript"]
    if args.everywhere:
        formats = ["application/octet-stream", "image/pwg-raster", "image/urf"]
    group += attribute(MIME, "document-format-supported", *formats)
    group += attribute(RANGE, "copies-supported", (1, 99))
    group += attribute(KEYWORD, "compression-supported", "none")
    if args.everywhere:
        group += everywhere()
    return group + parts()


def parts():
    """What it reports about what it is made of."""
    group = b""
    inks = [ink.split(":") for ink in args.inks.split(",") if ink]
    if inks:
        group += attribute(NAME, "marker-names", *[i[0] for i in inks])
        group += attribute(KEYWORD, "marker-types", *[i[1] for i in inks])
        group += attribute(NAME, "marker-colors", *[i[2] for i in inks])
        group += attribute(INTEGER, "marker-levels", *[60] * len(inks))
    if args.sources:
        sources = args.sources.split(",")
        group += attribute(KEYWORD, "media-source-supported", *sources)
        # As printers write it, a tray per source.
        trays = ["type=sheetFeedAutoRemovableTray;mediafeed=0;name=%s;" % s for s in sources]
        group += attribute(0x30, "printer-input-tray", *trays)
    if args.bins:
        group += attribute(KEYWORD, "output-bin-supported", *args.bins.split(","))
        group += attribute(KEYWORD, "output-bin-default", args.bins.split(",")[0])
    return group


def everywhere():
    group = attribute(TEXT, "printer-make-and-model", args.model)
    group += attribute(URI, "printer-more-info", "http://127.0.0.1/made-up")
    group += attribute(KEYWORD, "ipp-features-supported", "ipp-everywhere")
    creation = ["copies", "media", "sides", "print-color-mode"]
    if args.photo or args.envelopes:
        creation += ["media-col", "print-quality"]
    group += attribute(KEYWORD, "job-creation-attributes-supported", *creation)
    group += attribute(BOOLEAN, "color-supported", 1)
    group += attribute(KEYWORD, "print-color-mode-supported", "auto", "color", "monochrome")
    group += attribute(KEYWORD, "print-color-mode-default", "color")
    group += attribute(KEYWORD, "sides-supported", "one-sided", "two-sided-long-edge", "two-sided-short-edge")
    group += attribute(KEYWORD, "sides-default", "one-sided")
    sizes = ["na_letter_8.5x11in", "iso_a4_210x297mm"]
    if args.photo:
        sizes += ["na_index-4x6_4x6in", "na_5x7_5x7in"]
        group += attribute(KEYWORD, "media-col-supported", "media-size", "media-type", "media-source", "media-top-margin")
        group += photo()
    if args.envelopes:
        sizes += list(ENVELOPES)
        group += attribute(KEYWORD, "media-col-supported", "media-size", "media-type", "media-source", "media-top-margin")
        group += envelopes()
    group += attribute(KEYWORD, "media-supported", *sizes)
    group += attribute(KEYWORD, "media-default", "na_letter_8.5x11in")
    for edge in ("top", "bottom", "left", "right"):
        group += attribute(INTEGER, "media-%s-margin-supported" % edge, *([0, 423] if args.photo else [423]))
    group += attribute(RESOLUTION, "printer-resolution-supported", 300)
    group += attribute(RESOLUTION, "pwg-raster-document-resolution-supported", 300)
    group += attribute(KEYWORD, "pwg-raster-document-type-supported", "sgray_8", "srgb_8")
    group += attribute(KEYWORD, "pwg-raster-document-sheet-back", "normal")
    group += attribute(KEYWORD, "urf-supported", "W8", "SRGB24", "RS300", "DM1", "CP1")
    return group


def answer(body, ours):
    operation, request = struct.unpack(">HI", body[2:8])
    asked = read_attributes(body)
    if operation in (PRINT_JOB, SEND_DOCUMENT):
        keep(body)
    out = b"\x01" + attribute(CHARSET, "attributes-charset", "utf-8")
    out += attribute(LANGUAGE, "attributes-natural-language", "en")
    status = 0
    if operation == GET_PRINTER:
        time.sleep(args.answer_after)
        out += printer_group()
    elif operation in (PRINT_JOB, CREATE_JOB):
        with lock:
            number = 100 + len(jobs)
            jobs[number] = {
                "name": asked.get("job-name", ""),
                "user": asked.get("requesting-user-name", ""),
                "copies": asked.get("copies", 1),
                "sent": time.monotonic() if operation == PRINT_JOB else None,
                "canceled": False,
                "asked": asked,
            }
        if operation == PRINT_JOB:
            sent(asked)
        out += job_group(number, jobs[number], ours)
    elif operation == SEND_DOCUMENT and asked.get("job-id") in jobs:
        job = jobs[asked["job-id"]]
        job["sent"] = time.monotonic()
        sent(job["asked"])
        out += job_group(asked["job-id"], job, ours)
    elif operation == CANCEL_JOB and asked.get("job-id") in jobs:
        jobs[asked["job-id"]]["canceled"] = True
    elif operation == GET_JOB:
        if asked.get("job-id") in jobs:
            out += job_group(asked["job-id"], jobs[asked["job-id"]], ours)
        else:
            status = 0x0406
    elif operation == GET_JOBS:
        for number, job in list(jobs.items()):
            if state(job) < 7:
                out += job_group(number, job, ours)
    elif operation != VALIDATE_JOB:
        status = 0x0501
    return struct.pack(">BBHI", body[0], body[1], status, request) + out + b"\x03"


def sent(asked):
    size = "%sx%s" % (asked.get("x-dimension", "?"), asked.get("y-dimension", "?"))
    note(
        "jobs.log",
        "media=%s size=%s sides=%s color=%s type=%s quality=%s source=%s margin=%s name=%s"
        % (
            asked.get("media", "?"), size, asked.get("sides", "?"), asked.get("print-color-mode", "?"),
            asked.get("media-type", "?"), asked.get("print-quality", "?"), asked.get("media-source", "?"),
            asked.get("media-top-margin", "?"), asked.get("job-name", "?"),
        ),
    )


def take(connection):
    reader = connection.makefile("rb")
    with connection:
        try:
            while True:
                line = reader.readline()
                if not line:
                    return
                headers = {}
                while True:
                    header = reader.readline().decode("latin-1").strip()
                    if not header:
                        break
                    name, _, value = header.partition(":")
                    headers[name.lower()] = value.strip()
                if headers.get("expect", "").lower() == "100-continue":
                    connection.sendall(b"HTTP/1.1 100 Continue\r\n\r\n")
                if headers.get("transfer-encoding", "").lower() == "chunked":
                    body = b""
                    while True:
                        size = int(reader.readline().split(b";")[0], 16)
                        body += reader.read(size)
                        reader.readline()
                        if size == 0:
                            break
                else:
                    body = reader.read(int(headers.get("content-length", 0)))
                if len(body) < 9:
                    return
                ours = "CUPS" not in headers.get("user-agent", "")
                note("requests.log", "%s %d" % ("other" if ours else "cups", struct.unpack(">H", body[2:4])[0]))
                reply = answer(body, ours)
                connection.sendall(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: %d\r\n\r\n%s"
                    % (len(reply), reply)
                )
        except (OSError, ValueError):
            pass


def watch_paper():
    last = None
    while True:
        now = next((paper(j) for j in list(jobs.values()) if j["sent"] is not None), None)
        if now is not None and now != last:
            note("paper.log", str(now))
            last = now
        time.sleep(0.05)


listener = socket.create_server(("127.0.0.1", 0))
with open(os.path.join(directory, "ipp.port.new"), "w") as out:
    out.write(str(listener.getsockname()[1]))
os.rename(os.path.join(directory, "ipp.port.new"), os.path.join(directory, "ipp.port"))
threading.Thread(target=watch_paper, daemon=True).start()
while True:
    threading.Thread(target=take, args=(listener.accept()[0],), daemon=True).start()
