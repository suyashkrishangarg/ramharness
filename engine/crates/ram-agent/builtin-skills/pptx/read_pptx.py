#!/usr/bin/env python3
"""Print each slide's text and speaker notes from a .pptx. Standard library only.

Usage: python read_pptx.py IN.pptx
"""
import posixpath
import sys
import zipfile
import xml.etree.ElementTree as ET

A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
RID = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"
REL = "{http://schemas.openxmlformats.org/package/2006/relationships}"


def targets(archive, part):
    folder, name = posixpath.split(part)
    try:
        root = ET.fromstring(archive.read(f"{folder}/_rels/{name}.rels"))
    except KeyError:
        return {}
    found = {}
    for rel in root.findall(REL + "Relationship"):
        target = rel.get("Target")
        path = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join(folder, target))
        found[rel.get("Id")] = (rel.get("Type").rsplit("/", 1)[-1], path)
    return found


def paragraphs(node):
    lines = []
    for p in node.iter(A + "p"):
        text = "".join(t.text or "" for t in p.iter(A + "t"))
        if text.strip():
            ppr = p.find(A + "pPr")
            level = int(ppr.get("lvl", "0")) if ppr is not None else 0
            bullet = ppr is not None and ppr.find(A + "buChar") is not None
            lines.append(("  " * level) + ("- " if bullet else "") + text)
    return lines


def shape_lines(tree):
    lines = []
    for shape in tree:
        if shape.tag == P + "sp":
            body = shape.find(P + "txBody")
            if body is not None:
                lines.extend(paragraphs(body))
        elif shape.tag == P + "graphicFrame":
            for row in shape.iter(A + "tr"):
                cells = [" ".join(paragraphs(cell)) for cell in row.findall(A + "tc")]
                lines.append("| " + " | ".join(cells) + " |")
        elif shape.tag == P + "grpSp":
            lines.extend(shape_lines(shape))
    return lines


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python read_pptx.py IN.pptx")
    sys.stdout.reconfigure(encoding="utf-8")
    with zipfile.ZipFile(sys.argv[1]) as archive:
        presentation = ET.fromstring(archive.read("ppt/presentation.xml"))
        rels = targets(archive, "ppt/presentation.xml")
        ids = presentation.find(P + "sldIdLst")
        for number, slide_id in enumerate(ids if ids is not None else [], start=1):
            _, part = rels[slide_id.get(RID)]
            slide = ET.fromstring(archive.read(part))
            print(f"## Slide {number}")
            tree = slide.find(f"{P}cSld/{P}spTree")
            for line in shape_lines(tree if tree is not None else []):
                print(line)
            for kind, notes_part in targets(archive, part).values():
                if kind == "notesSlide":
                    notes = ET.fromstring(archive.read(notes_part))
                    lines = []
                    for shape in notes.iter(P + "sp"):
                        ph = shape.find(f"{P}nvSpPr/{P}nvPr/{P}ph")
                        if ph is not None and ph.get("type") == "body":
                            lines.extend(paragraphs(shape))
                    if lines:
                        print("Notes: " + "\n".join(lines))
            print()


if __name__ == "__main__":
    main()
