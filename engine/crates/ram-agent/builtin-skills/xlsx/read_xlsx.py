#!/usr/bin/env python3
"""Print each sheet of a .xlsx as CSV. Standard library only.

Usage: python read_xlsx.py IN.xlsx [--formulas]
"""
import csv
import posixpath
import re
import sys
import zipfile
import xml.etree.ElementTree as ET

M = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
RID = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"
REL = "{http://schemas.openxmlformats.org/package/2006/relationships}"


def column_index(ref):
    letters = re.match(r"[A-Z]+", ref).group(0)
    index = 0
    for ch in letters:
        index = index * 26 + ord(ch) - 64
    return index - 1


def shared_strings(archive):
    try:
        root = ET.fromstring(archive.read("xl/sharedStrings.xml"))
    except KeyError:
        return []
    return ["".join(t.text or "" for t in item.iter(M + "t")) for item in root.findall(M + "si")]


def sheets(archive):
    workbook = ET.fromstring(archive.read("xl/workbook.xml"))
    rels = ET.fromstring(archive.read("xl/_rels/workbook.xml.rels"))
    targets = {rel.get("Id"): rel.get("Target") for rel in rels.findall(REL + "Relationship")}
    for sheet in workbook.find(M + "sheets"):
        target = targets[sheet.get(RID)]
        path = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join("xl", target))
        yield sheet.get("name"), path


def value_of(c, strings, formulas):
    kind = c.get("t")
    formula = c.find(M + "f")
    if formulas and formula is not None and formula.text:
        return "=" + formula.text
    if kind == "inlineStr":
        return "".join(t.text or "" for t in c.iter(M + "t"))
    v = c.find(M + "v")
    if v is None or v.text is None:
        return "" if formula is None else "=" + (formula.text or "")
    if kind == "s":
        return strings[int(v.text)]
    if kind == "b":
        return "TRUE" if v.text == "1" else "FALSE"
    return v.text


def main():
    args = [a for a in sys.argv[1:] if a != "--formulas"]
    if len(args) != 1:
        raise SystemExit("usage: python read_xlsx.py IN.xlsx [--formulas]")
    formulas = "--formulas" in sys.argv
    sys.stdout.reconfigure(encoding="utf-8")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    with zipfile.ZipFile(args[0]) as archive:
        strings = shared_strings(archive)
        for name, path in sheets(archive):
            print(f"## {name}")
            root = ET.fromstring(archive.read(path))
            data = root.find(M + "sheetData")
            for row in data.findall(M + "row") if data is not None else []:
                values = {}
                for c in row.findall(M + "c"):
                    values[column_index(c.get("r"))] = value_of(c, strings, formulas)
                if values:
                    writer.writerow([values.get(i, "") for i in range(max(values) + 1)])
            print()


if __name__ == "__main__":
    main()
