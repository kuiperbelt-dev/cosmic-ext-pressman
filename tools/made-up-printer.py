#!/usr/bin/env python3
"""A made-up IPP printer on 127.0.0.1 that takes documents at once and prints them slowly,
with a page count of its own that is known at every moment.

Usage: made-up-printer.py DIR [--pages N] [--seconds-per-page S] [--count MODE]

Writes its port to DIR/ipp.port. A job has N pages for each copy. Its count of pages on paper
is the number in DIR/paper when that file exists, and otherwise grows by one every S seconds
from when the job is sent. MODE is what the printer tells a client that is not CUPS:
    pages   impressions and sheets (the default)
    none    a job's state, without any count
    silent  nothing: the request is read and never answered
CUPS's own backend is always answered in full.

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
parser.add_argument("--count", choices=["pages", "none", "silent"], default="pages")
args = parser.parse_args()
directory = args.directory

PRINT_JOB, VALIDATE_JOB, CREATE_JOB, SEND_DOCUMENT = 2, 4, 5, 6
CANCEL_JOB, GET_JOB, GET_JOBS, GET_PRINTER = 8, 9, 10, 11
INTEGER, BOOLEAN, ENUM, RANGE = 0x21, 0x22, 0x23, 0x33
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
    found, at = {}, 8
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
        elif tag == RANGE:
            data = struct.pack(">ii", *value)
        else:
            data = value.encode()
        label = name.encode() if i == 0 else b""
        out += bytes([tag]) + struct.pack(">H", len(label)) + label
        out += struct.pack(">H", len(data)) + data
    return out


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
    group += attribute(BOOLEAN, "printer-is-accepting-jobs", 1)
    group += attribute(KEYWORD, "ipp-versions-supported", "1.1", "2.0")
    group += attribute(
        ENUM, "operations-supported",
        PRINT_JOB, VALIDATE_JOB, CREATE_JOB, SEND_DOCUMENT, CANCEL_JOB, GET_JOB, GET_JOBS, GET_PRINTER,
    )
    group += attribute(
        MIME, "document-format-supported",
        "application/octet-stream", "application/pdf", "application/vnd.hp-PCL", "application/postscript",
    )
    group += attribute(RANGE, "copies-supported", (1, 99))
    group += attribute(KEYWORD, "compression-supported", "none")
    return group


def answer(body, ours):
    operation, request = struct.unpack(">HI", body[2:8])
    asked = read_attributes(body)
    out = b"\x01" + attribute(CHARSET, "attributes-charset", "utf-8")
    out += attribute(LANGUAGE, "attributes-natural-language", "en")
    status = 0
    if operation == GET_PRINTER:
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
            }
        out += job_group(number, jobs[number], ours)
    elif operation == SEND_DOCUMENT and asked.get("job-id") in jobs:
        job = jobs[asked["job-id"]]
        job["sent"] = time.monotonic()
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
                if ours and args.count == "silent":
                    time.sleep(3600)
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
