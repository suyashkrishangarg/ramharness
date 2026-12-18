#!/usr/bin/env python3
"""Print a .docx as Markdown: headings, lists, tables. Standard library only.

Usage: python read_docx.py IN.docx
"""
import re
import sys
import zipfile
import xml.etree.ElementTree as ET

NS = {"w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main"}
W = "{%s}" % NS["w"]


def text_of(paragraph):
    """The paragraph's text; deleted text (`w:delText`) is left out."""
    parts = []
    for node in paragraph.iter():
        if node.tag == W + "t":
            parts.append(node.text or "")
        elif node.tag == W + "tab":
            parts.append("\t")
        elif node.tag in (W + "br", W + "cr"):
            parts.append("\n")
    return "".join(parts)


def style_names(archive):
    try:
        root = ET.fromstring(archive.read("word/styles.xml"))
    except KeyError:
        return {}
    names = {}
    for style in root.findall("w:style", NS):
        name = style.find("w:name", NS)
        names[style.get(W + "styleId")] = (name.get(W + "val") if name is not None else "").lower()
    return names


def paragraph_line(paragraph, styles):
    text = text_of(paragraph).strip()
    if not text:
        return ""
    ppr = paragraph.find("w:pPr", NS)
    style = ""
    if ppr is not None:
        style_node = ppr.find("w:pStyle", NS)
        if style_node is not None:
            style = styles.get(style_node.get(W + "val"), style_node.get(W + "val", "")).lower()
        if ppr.find("w:numPr", NS) is not None:
            return "- " + text
    if style == "title":
        return "# " + text
    match = re.match(r"heading ?(\d)", style)
    if match:
        return "#" * (int(match.group(1)) + 1) + " " + text
    if "list" in style:
        return "- " + text
    if style in ("quote", "intense quote"):
        return "> " + text
    return text


def table_lines(table, styles):
    rows = []
    for row in table.findall("w:tr", NS):
        cells = []
        for cell in row.findall("w:tc", NS):
            cell_text = " ".join(
                text_of(p).strip() for p in cell.findall(".//w:p", NS) if text_of(p).strip()
            )
            cells.append(cell_text.replace("|", "\\|").replace("\n", " "))
        rows.append(cells)
    if not rows:
        return []
    width = max(len(row) for row in rows)
    rows = [row + [""] * (width - len(row)) for row in rows]
    lines = ["| " + " | ".join(rows[0]) + " |", "|" + "---|" * width]
    lines += ["| " + " | ".join(row) + " |" for row in rows[1:]]
    return lines


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python read_docx.py IN.docx")
    with zipfile.ZipFile(sys.argv[1]) as archive:
        root = ET.fromstring(archive.read("word/document.xml"))
        styles = style_names(archive)
    body = root.find("w:body", NS)
    out = []
    for block in body:
        if block.tag == W + "p":
            line = paragraph_line(block, styles)
            if line:
                out.append(line)
        elif block.tag == W + "tbl":
            out.extend(table_lines(block, styles))
            out.append("")
    sys.stdout.reconfigure(encoding="utf-8")
    print("\n".join(out).strip())


if __name__ == "__main__":
    main()
