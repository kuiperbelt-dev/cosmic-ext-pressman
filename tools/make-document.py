#!/usr/bin/env python3
"""Writes a made-up PDF: make-document.py FILE PAGES [kind] [padding bytes].

kind is one of text, picture, table, cards, kite: what the first page looks like.
"""
import sys

path, pages = sys.argv[1], int(sys.argv[2])
kind = sys.argv[3] if len(sys.argv) > 3 else "text"
padding = int(sys.argv[4]) if len(sys.argv) > 4 else 0


def box(x, y, w, h, color):
    return "%s rg %d %d %d %d re f\n" % (color, x, y, w, h)


def lines(top, bottom, step=28, width=480):
    return "".join(box(66, y, width - (y % 3) * 40, 9, "0.45 0.45 0.45") for y in range(top, bottom, -step))


def first_page():
    if kind == "picture":
        return (box(50, 430, 512, 300, "0.91 0.55 0.33") + "0.22 0.36 0.50 rg 50 430 m 250 600 l 380 500 l 460 560 l 562 470 l 562 430 l f\n"
                + lines(390, 80))
    if kind == "table":
        out = "0.45 0.45 0.45 RG 4 w\n"
        for i in range(9):
            out += "60 %d m 552 %d l S\n" % (120 + i * 70, 120 + i * 70)
        for i in range(5):
            out += "%d 120 m %d 680 l S\n" % (60 + i * 123, 60 + i * 123)
        return out
    if kind == "cards":
        return "".join("0.88 0.52 0.30 RG 10 w 60 %d 492 190 re S\n" % y for y in (60, 300, 540))
    if kind == "kite":
        return "0.22 0.36 0.50 RG 9 w 306 730 m 520 470 l 306 60 l 92 470 l h S 306 730 m 306 60 l S 92 470 m 520 470 l S\n"
    return box(66, 700, 300, 26, "0.22 0.36 0.50") + lines(650, 80)


objects = ["<< /Type /Catalog /Pages 2 0 R >>", None]
kids = []
for n in range(pages):
    content = first_page() if n == 0 else lines(700, 100)
    number = len(objects) + 1
    kids.append("%d 0 R" % number)
    objects.append("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents %d 0 R >>" % (number + 1))
    objects.append("<< /Length %d >>\nstream\n%sendstream" % (len(content), content))
objects[1] = "<< /Type /Pages /Count %d /Kids [%s] >>" % (pages, " ".join(kids))

out = bytearray(b"%PDF-1.4\n")
if padding:
    out += b"%" + b"x" * padding + b"\n"
offsets = []
for i, body in enumerate(objects):
    offsets.append(len(out))
    out += ("%d 0 obj\n%s\nendobj\n" % (i + 1, body)).encode()
table = len(out)
out += ("xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)).encode()
out += "".join("%010d 00000 n \n" % o for o in offsets).encode()
out += ("trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, table)).encode()
open(path, "wb").write(out)
