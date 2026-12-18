#!/usr/bin/env python3
"""Write a .xlsx from a JSON spec, with the Python standard library only.

Usage: python make_xlsx.py SPEC.json OUT.xlsx
"""
import json
import re
import sys
import zipfile
from xml.sax.saxutils import escape

MAIN = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"'
REL = 'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
BAD_NAME = re.compile(r"[\[\]:*?/\\]")


def column(index):
    """0 -> A, 25 -> Z, 26 -> AA."""
    name = ""
    index += 1
    while index:
        index, rest = divmod(index - 1, 26)
        name = chr(65 + rest) + name
    return name


class Styles:
    """Cell formats: (number format, bold) pairs, made as they are asked for."""

    def __init__(self):
        self.formats = {}  # code -> numFmtId
        self.xfs = [(0, False)]  # index 0: the default

    def index(self, code, bold):
        fmt = 0
        if code:
            fmt = self.formats.setdefault(code, 164 + len(self.formats))
        key = (fmt, bold)
        if key not in self.xfs:
            self.xfs.append(key)
        return self.xfs.index(key)

    def xml(self):
        numfmts = "".join(
            f'<numFmt numFmtId="{ident}" formatCode="{escape(code, {chr(34): "&quot;"})}"/>'
            for code, ident in self.formats.items()
        )
        numfmts = f'<numFmts count="{len(self.formats)}">{numfmts}</numFmts>' if self.formats else ""
        xfs = "".join(
            f'<xf numFmtId="{fmt}" fontId="{1 if bold else 0}" fillId="{2 if bold else 0}" borderId="0" xfId="0"'
            + (' applyNumberFormat="1"' if fmt else "")
            + (' applyFont="1" applyFill="1"' if bold else "")
            + "/>"
            for fmt, bold in self.xfs
        )
        return (
            f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<styleSheet {MAIN}>{numfmts}'
            '<fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font>'
            '<font><b/><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts>'
            '<fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>'
            '<fill><patternFill patternType="solid"><fgColor rgb="FFD9E2F3"/><bgColor indexed="64"/></patternFill></fill></fills>'
            '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
            '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
            f'<cellXfs count="{len(self.xfs)}">{xfs}</cellXfs>'
            '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>'
            "</styleSheet>"
        )


def cell(ref, value, style):
    s = f' s="{style}"' if style else ""
    if value is None:
        return f'<c r="{ref}"{s}/>' if style else ""
    if isinstance(value, bool):
        return f'<c r="{ref}"{s} t="b"><v>{int(value)}</v></c>'
    if isinstance(value, (int, float)):
        return f'<c r="{ref}"{s}><v>{value!r}</v></c>'
    text = str(value)
    if text.startswith("=") and len(text) > 1:
        return f'<c r="{ref}"{s}><f>{escape(text[1:])}</f></c>'
    return f'<c r="{ref}"{s} t="inlineStr"><is><t xml:space="preserve">{escape(text)}</t></is></c>'


def sheet_xml(sheet, styles):
    rows = sheet.get("rows", [])
    header = bool(sheet.get("header", False))
    formats = {key.upper(): code for key, code in (sheet.get("formats") or {}).items()}
    width = max((len(row) for row in rows), default=0)
    out = []
    freeze = sheet.get("freeze")
    if freeze:
        match = re.fullmatch(r"([A-Z]+)(\d+)", str(freeze).upper())
        if not match:
            raise SystemExit(f"freeze must be a cell such as A2, not {freeze!r}")
        letters, number = match.groups()
        col_split = sum((ord(ch) - 64) * 26**i for i, ch in enumerate(reversed(letters))) - 1
        row_split = int(number) - 1
        attrs = ""
        if col_split:
            attrs += f' xSplit="{col_split}"'
        if row_split:
            attrs += f' ySplit="{row_split}"'
        pane = "bottomRight" if col_split and row_split else ("bottomLeft" if row_split else "topRight")
        out.append(
            f'<sheetViews><sheetView workbookViewId="0"><pane{attrs} topLeftCell="{letters}{number}" '
            f'activePane="{pane}" state="frozen"/></sheetView></sheetViews>'
        )
    widths = sheet.get("widths") or []
    if widths:
        cols = "".join(
            f'<col min="{i + 1}" max="{i + 1}" width="{float(w)}" customWidth="1"/>'
            for i, w in enumerate(widths)
            if w
        )
        out.append(f"<cols>{cols}</cols>")
    data = []
    for r, row in enumerate(rows):
        cells = []
        for c, value in enumerate(row):
            ref = f"{column(c)}{r + 1}"
            bold = header and r == 0
            code = None if bold else formats.get(column(c))
            cells.append(cell(ref, value, styles.index(code, bold) if (code or bold) else 0))
        data.append(f'<row r="{r + 1}">{"".join(cells)}</row>')
    out.append(f"<sheetData>{''.join(data)}</sheetData>")
    if header and rows and width:
        out.append(f'<autoFilter ref="A1:{column(width - 1)}{len(rows)}"/>')
    return (
        f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<worksheet {MAIN} {REL}>'
        f"{''.join(out)}</worksheet>"
    )


def write(spec, out):
    sheets = spec.get("sheets") or []
    if not sheets:
        raise SystemExit("the spec needs at least one sheet")
    names = []
    for index, sheet in enumerate(sheets):
        name = str(sheet.get("name") or f"Sheet{index + 1}")
        if BAD_NAME.search(name) or len(name) > 31:
            raise SystemExit(f"bad sheet name {name!r}: at most 31 characters, none of [ ] : * ? / \\")
        if name.lower() in (n.lower() for n in names):
            raise SystemExit(f"two sheets are named {name!r}")
        names.append(name)
    styles = Styles()
    parts = {f"xl/worksheets/sheet{i + 1}.xml": sheet_xml(sheet, styles) for i, sheet in enumerate(sheets)}
    defined = "".join(
        f'<definedName name="_xlnm._FilterDatabase" localSheetId="{i}" hidden="1">'
        f"'{escape(names[i])}'!$A$1:${column(max(len(r) for r in sheet['rows']) - 1)}${len(sheet['rows'])}</definedName>"
        for i, sheet in enumerate(sheets)
        if sheet.get("header") and sheet.get("rows")
    )
    workbook = (
        f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<workbook {MAIN} {REL}><sheets>'
        + "".join(
            f'<sheet name="{escape(name, {chr(34): "&quot;"})}" sheetId="{i + 1}" r:id="rId{i + 1}"/>'
            for i, name in enumerate(names)
        )
        + "</sheets>"
        + (f"<definedNames>{defined}</definedNames>" if defined else "")
        + '<calcPr calcId="191029" fullCalcOnLoad="1"/></workbook>'
    )
    rels = "".join(
        f'<Relationship Id="rId{i + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i + 1}.xml"/>'
        for i in range(len(sheets))
    )
    rels += f'<Relationship Id="rId{len(sheets) + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>'
    overrides = "".join(
        f'<Override PartName="/{name}" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
        for name in parts
    )
    files = {
        "[Content_Types].xml": (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
            '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>'
            f"{overrides}</Types>"
        ),
        "_rels/.rels": (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>'
            "</Relationships>"
        ),
        "xl/workbook.xml": workbook,
        "xl/_rels/workbook.xml.rels": (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>'
        ),
        **parts,
        "xl/styles.xml": styles.xml(),
    }
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, text in files.items():
            archive.writestr(name, text.encode("utf-8"))
    return names


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python make_xlsx.py SPEC.json OUT.xlsx")
    with open(sys.argv[1], encoding="utf-8") as handle:
        spec = json.load(handle)
    names = write(spec, sys.argv[2])
    print(f"wrote {sys.argv[2]} (sheets: {', '.join(names)})")


if __name__ == "__main__":
    main()
