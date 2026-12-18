#!/usr/bin/env python3
"""Read and edit PDFs with pypdf.

Usage:
  python pdf_tool.py text IN.pdf [--pages 1-3]
  python pdf_tool.py info IN.pdf
  python pdf_tool.py merge OUT.pdf A.pdf B.pdf ...
  python pdf_tool.py split IN.pdf OUT.pdf --pages 2,4-6
"""
import sys

try:
    from pypdf import PdfReader, PdfWriter
except ImportError:
    raise SystemExit("pypdf is not installed. Install it with: pip install pypdf")


def page_list(spec, count):
    """'2,4-6' -> [1, 3, 4, 5] (zero-based), checked against `count` pages."""
    pages = []
    for part in spec.split(","):
        part = part.strip()
        if not part:
            continue
        if "-" in part:
            start, end = part.split("-", 1)
            first, last = int(start), int(end) if end else count
        else:
            first = last = int(part)
        if not (1 <= first <= last <= count):
            raise SystemExit(f"pages {part!r} are outside 1-{count}")
        pages.extend(range(first - 1, last))
    return pages


def option(args, name):
    if name in args:
        index = args.index(name)
        value = args[index + 1] if index + 1 < len(args) else None
        del args[index:index + 2]
        return value
    return None


def main():
    args = sys.argv[1:]
    sys.stdout.reconfigure(encoding="utf-8")
    if not args:
        raise SystemExit(__doc__)
    command, args = args[0], args[1:]
    pages = option(args, "--pages")
    if command == "text" and len(args) == 1:
        reader = PdfReader(args[0])
        chosen = page_list(pages, len(reader.pages)) if pages else range(len(reader.pages))
        for index in chosen:
            text = (reader.pages[index].extract_text() or "").strip()
            print(f"## Page {index + 1}")
            print(text if text else "(no text on this page: it may be a scanned image)")
            print()
    elif command == "info" and len(args) == 1:
        reader = PdfReader(args[0])
        print(f"pages: {len(reader.pages)}")
        sizes = {(round(float(p.mediabox.width)), round(float(p.mediabox.height))) for p in reader.pages}
        print("page sizes (points): " + ", ".join(f"{w}x{h}" for w, h in sorted(sizes)))
        print(f"encrypted: {reader.is_encrypted}")
        for key, value in (reader.metadata or {}).items():
            print(f"{key.lstrip('/')}: {value}")
    elif command == "merge" and len(args) >= 2:
        writer = PdfWriter()
        for path in args[1:]:
            writer.append(path)
        with open(args[0], "wb") as handle:
            writer.write(handle)
        print(f"wrote {args[0]} ({len(writer.pages)} pages from {len(args) - 1} files)")
    elif command == "split" and len(args) == 2 and pages:
        reader = PdfReader(args[0])
        writer = PdfWriter()
        for index in page_list(pages, len(reader.pages)):
            writer.add_page(reader.pages[index])
        with open(args[1], "wb") as handle:
            writer.write(handle)
        print(f"wrote {args[1]} ({len(writer.pages)} pages)")
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
