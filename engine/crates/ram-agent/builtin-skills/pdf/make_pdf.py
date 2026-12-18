#!/usr/bin/env python3
"""Write a text PDF from a JSON block spec, with the Python standard library only.

Usage: python make_pdf.py SPEC.json OUT.pdf
"""
import json
import re
import sys
import zlib

PAGES = {"a4": (595.28, 841.89), "letter": (612.0, 792.0)}
MARGIN = 72.0
INLINE = re.compile(r"(\*\*[^*\n]+\*\*|\*[^*\n]+\*)")
# Helvetica advance widths (1/1000 em) for ASCII 32..126.
_W = (
    "278 278 355 556 556 889 667 191 333 333 389 584 278 333 278 278 556 556 556 556 556 556 556 556 556 556 "
    "278 278 584 584 584 556 1015 667 667 722 722 667 611 778 722 278 500 667 556 833 722 778 667 778 722 667 "
    "611 722 667 944 667 667 611 278 278 278 469 556 333 556 556 500 556 556 278 556 556 222 222 500 222 833 "
    "556 556 556 556 333 500 278 556 500 722 500 500 500 334 260 334 584"
)
WIDTHS = {chr(32 + i): int(w) for i, w in enumerate(_W.split())}
FONTS = {"R": "Helvetica", "B": "Helvetica-Bold", "I": "Helvetica-Oblique"}


# Typographic characters WinAnsiEncoding has, at their WinAnsi codes.
WINANSI = {"\u2013": "\x96", "\u2014": "\x97", "\u2018": "\x91", "\u2019": "\x92", "\u201c": "\x93",
           "\u201d": "\x94", "\u2022": "\x95", "\u2026": "\x85", "\u20ac": "\x80", "\u2122": "\x99"}


def latin1(text):
    return "".join(WINANSI.get(ch, ch if ord(ch) < 256 else "?") for ch in str(text))


def width(text, font, size):
    scale = 1.06 if font == "B" else 1.0
    return sum(WIDTHS.get(ch, 556) for ch in text) * size * scale / 1000


def pieces(text, bold=False):
    """(text, font) runs from **bold** and *italic*."""
    out = []
    for part in INLINE.split(latin1(text)):
        if not part:
            continue
        font = "B" if bold else "R"
        if part.startswith("**") and part.endswith("**") and len(part) > 4:
            part, font = part[2:-2], "B"
        elif part.startswith("*") and part.endswith("*") and len(part) > 2:
            part, font = part[1:-1], "I"
        out.append((part, font))
    return out


def wrap(text, size, limit, bold=False):
    """Lines of (text, font) runs no wider than `limit` points."""
    lines = []
    for raw_line in str(text).split("\n"):
        line, used = [], 0.0
        for chunk, font in pieces(raw_line, bold):
            for word in re.split(r"(\s+)", chunk):
                if not word:
                    continue
                w = width(word, font, size)
                if word.isspace():
                    if line:
                        line.append((" ", font))
                        used += width(" ", font, size)
                    continue
                if used + w > limit and line:
                    while line and line[-1][0] == " ":
                        used -= width(" ", line[-1][1], size)
                        line.pop()
                    lines.append(line)
                    line, used = [], 0.0
                while w > limit:  # one word wider than the line: cut it
                    cut = len(word)
                    while cut > 1 and width(word[:cut], font, size) > limit:
                        cut -= 1
                    lines.append([(word[:cut], font)])
                    word = word[cut:]
                    w = width(word, font, size)
                line.append((word, font))
                used += w
        lines.append(line)
    return lines


def escape(text):
    return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


class Writer:
    def __init__(self, page):
        self.page_w, self.page_h = page
        self.pages = []
        self.ops = []
        self.y = self.page_h - MARGIN

    @property
    def text_width(self):
        return self.page_w - 2 * MARGIN

    def need(self, height):
        if self.y - height < MARGIN:
            self.pages.append(self.ops)
            self.ops = []
            self.y = self.page_h - MARGIN

    def line(self, runs, size, x, leading):
        self.need(leading)
        self.y -= leading
        if not runs:
            return
        out = ["BT", f"{x:.2f} {self.y:.2f} Td"]
        for text, font in runs:
            out.append(f"/F{font} {size} Tf ({escape(text)}) Tj")
        out.append("ET")
        self.ops.append(" ".join(out))

    def text(self, text, size, x=None, bold=False, after=6.0, limit=None, prefix=None):
        x = MARGIN if x is None else x
        limit = (self.page_w - MARGIN - x) if limit is None else limit
        leading = size * 1.35
        lines = wrap(text, size, limit, bold)
        for index, runs in enumerate(lines):
            if index == 0 and prefix:
                self.need(leading)
                self.ops.append(f"BT {x - 14:.2f} {self.y - leading:.2f} Td /FR {size} Tf ({escape(prefix)}) Tj ET")
            self.line(runs, size, x, leading)
        self.y -= after

    def rule(self, y_offset=4):
        y = self.y + y_offset
        self.ops.append(f"0.6 G 0.5 w {MARGIN:.2f} {y:.2f} m {self.page_w - MARGIN:.2f} {y:.2f} l S 0 G")

    def table(self, rows, header):
        columns = max((len(row) for row in rows), default=0)
        if not columns:
            return
        col_w = self.text_width / columns
        size, pad = 9.5, 4.0
        leading = size * 1.3
        for r, row in enumerate(rows):
            bold = header and r == 0
            cells = [wrap("" if (c >= len(row) or row[c] is None) else row[c], size, col_w - 2 * pad, bold)
                     for c in range(columns)]
            height = max(len(cell) for cell in cells) * leading + 2 * pad
            self.need(height)
            top = self.y
            if bold:
                self.ops.append(f"0.85 0.89 0.95 rg {MARGIN:.2f} {top - height:.2f} {self.text_width:.2f} {height:.2f} re f 0 g")
            for c, cell in enumerate(cells):
                x = MARGIN + c * col_w + pad
                y = top - pad
                for runs in cell:
                    y -= leading
                    if runs:
                        parts = " ".join(f"/F{font} {size} Tf ({escape(text)}) Tj" for text, font in runs)
                        self.ops.append(f"BT {x:.2f} {y + 2:.2f} Td {parts} ET")
                self.ops.append(
                    f"0.5 G 0.5 w {MARGIN + c * col_w:.2f} {top - height:.2f} {col_w:.2f} {height:.2f} re S 0 G"
                )
            self.y = top - height
        self.y -= 10

    def finish(self):
        if self.ops or not self.pages:
            self.pages.append(self.ops)
        total = len(self.pages)
        for number, ops in enumerate(self.pages, start=1):
            label = f"{number} / {total}"
            x = (self.page_w - width(label, "R", 9)) / 2
            ops.append(f"0.4 g BT {x:.2f} {MARGIN / 2:.2f} Td /FR 9 Tf ({label}) Tj ET 0 g")
        return self.pages


def render(spec):
    page = PAGES.get(str(spec.get("page", "a4")).lower(), PAGES["a4"])
    out = Writer(page)
    for block in spec.get("blocks", []):
        kind = block.get("type", "paragraph")
        text = block.get("text", "")
        if kind == "title":
            out.text(text, 24, bold=True, after=14)
        elif kind == "heading":
            level = min(max(int(block.get("level", 1)), 1), 3)
            size = {1: 17, 2: 14, 3: 12}[level]
            out.need(size * 3)  # keep a heading with what follows
            out.y -= 6
            out.text(text, size, bold=True, after=4)
            if level == 1:
                out.rule()
                out.y -= 4
        elif kind == "paragraph":
            out.text(text, 11, after=8)
        elif kind == "quote":
            out.text(f"*{text}*" if "*" not in text else text, 11, x=MARGIN + 24, after=8,
                     limit=out.text_width - 48)
        elif kind in ("bullets", "numbered"):
            for index, item in enumerate(block.get("items", []), start=1):
                prefix = "\x95" if kind == "bullets" else f"{index}."
                out.text(item, 11, x=MARGIN + 18, after=3, prefix=prefix)
            out.y -= 5
        elif kind == "table":
            out.table(block.get("rows", []), block.get("header", True))
        elif kind == "page_break":
            out.need(out.page_h)  # forces a new page
        else:
            raise SystemExit(f"unknown block type {kind!r}")
    return page, out.finish()


def write(spec, path):
    (page_w, page_h), pages = render(spec)
    objects = []

    def add(body):
        objects.append(body)
        return len(objects)

    catalog = add(None)
    tree = add(None)
    fonts = {
        key: add(f"<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>".encode())
        for key, name in FONTS.items()
    }
    resources = " ".join(f"/F{key} {ident} 0 R" for key, ident in fonts.items())
    kids = []
    for ops in pages:
        stream = zlib.compress("\n".join(ops).encode("latin-1"))
        content = add(b"<< /Length %d /Filter /FlateDecode >>\nstream\n" % len(stream) + stream + b"\nendstream")
        kids.append(add(
            f"<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {page_w} {page_h}] "
            f"/Resources << /Font << {resources} >> >> /Contents {content} 0 R >>".encode()
        ))
    objects[catalog - 1] = f"<< /Type /Catalog /Pages {tree} 0 R >>".encode()
    objects[tree - 1] = f"<< /Type /Pages /Kids [{' '.join(f'{k} 0 R' for k in kids)}] /Count {len(kids)} >>".encode()
    title = escape(latin1(spec.get("title", "")))
    info = add(f"<< /Title ({title}) /Producer (ramharness) >>".encode("latin-1"))
    data = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(data))
        data += f"{number} 0 obj\n".encode() + body + b"\nendobj\n"
    xref = len(data)
    data += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
    data += "".join(f"{offset:010d} 00000 n \n" for offset in offsets).encode()
    data += f"trailer\n<< /Size {len(objects) + 1} /Root {catalog} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    with open(path, "wb") as handle:
        handle.write(data)
    return len(kids)


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python make_pdf.py SPEC.json OUT.pdf")
    with open(sys.argv[1], encoding="utf-8") as handle:
        spec = json.load(handle)
    count = write(spec, sys.argv[2])
    print(f"wrote {sys.argv[2]} ({count} pages)")


if __name__ == "__main__":
    main()
