#!/usr/bin/env python3
"""Write a 16:9 .pptx from a JSON spec, with the Python standard library only.

Usage: python make_pptx.py SPEC.json OUT.pptx
"""
import datetime
import io
import json
import re
import sys
import zipfile
from xml.dom import minidom
from xml.sax.saxutils import escape

A = 'xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
R = 'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
P = 'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'
NS = f"{A} {R} {P}"
C = 'xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"'
CHART_LINK = "rId2"  # behind the layout, which every slide links first
HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
RELS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
CT = "application/vnd.openxmlformats-officedocument.presentationml"
WIDTH, HEIGHT = 12192000, 6858000
INLINE = re.compile(r"(\*\*[^*\n]+\*\*)")
DARK, MUTED, WHITE = "262626", "595959", "FFFFFF"
GROUP = (
    '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>'
    '<p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/>'
    '<a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>'
)
CLRMAP = (
    'bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" '
    'accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"'
)


def color(value, default):
    value = str(value or default).lstrip("#").upper()
    if not re.fullmatch(r"[0-9A-F]{6}", value):
        raise SystemExit(f"colours are six hex digits, not {value!r}")
    return value


def runs(text, size, rgb, bold=False):
    out = []
    for part in INLINE.split(str(text)):
        if not part:
            continue
        strong = bold
        if part.startswith("**") and part.endswith("**") and len(part) > 4:
            part, strong = part[2:-2], True
        b = ' b="1"' if strong else ""
        out.append(
            f'<a:r><a:rPr lang="en-US" sz="{size}"{b} dirty="0"><a:solidFill><a:srgbClr val="{rgb}"/>'
            f'</a:solidFill></a:rPr><a:t>{escape(part)}</a:t></a:r>'
        )
    return "".join(out) or f'<a:endParaRPr lang="en-US" sz="{size}" dirty="0"/>'


def paragraph(text, size, rgb, bold=False, align=None, bullet=None, level=0):
    ppr = ""
    attrs = f' algn="{align}"' if align else ""
    if bullet:
        margin = 342900 + level * 342900
        attrs += f' marL="{margin}" indent="-285750"' + (f' lvl="{level}"' if level else "")
        ppr = f'<a:pPr{attrs}><a:spcBef><a:spcPts val="600"/></a:spcBef><a:buFont typeface="Arial"/><a:buChar char="{bullet}"/></a:pPr>'
    elif attrs:
        ppr = f"<a:pPr{attrs}/>"
    return f"<a:p>{ppr}{runs(text, size, rgb, bold)}</a:p>"


class Shapes:
    def __init__(self):
        self.next_id = 2
        self.items = []

    def _id(self):
        self.next_id += 1
        return self.next_id - 1

    def box(self, x, y, cx, cy, paragraphs, fill=None, anchor="t", inset=91440, title=False):
        ident = self._id()
        name, kind = (f"Title {ident}", '<p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr>') if title else (
            f"TextBox {ident}", '<p:cNvSpPr txBox="1"/><p:nvPr/>')
        fill_xml = f'<a:solidFill><a:srgbClr val="{fill}"/></a:solidFill>' if fill else "<a:noFill/>"
        self.items.append(
            f'<p:sp><p:nvSpPr><p:cNvPr id="{ident}" name="{name}"/>{kind}</p:nvSpPr>'
            f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>'
            f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{fill_xml}</p:spPr>'
            f'<p:txBody><a:bodyPr wrap="square" lIns="{inset}" rIns="{inset}" anchor="{anchor}"><a:noAutofit/></a:bodyPr>'
            f"<a:lstStyle/>{''.join(paragraphs)}</p:txBody></p:sp>"
        )

    def rect(self, x, y, cx, cy, fill):
        ident = self._id()
        self.items.append(
            f'<p:sp><p:nvSpPr><p:cNvPr id="{ident}" name="Rectangle {ident}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>'
            f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>'
            f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="{fill}"/></a:solidFill>'
            '<a:ln><a:noFill/></a:ln></p:spPr></p:sp>'
        )

    def chart(self, x, y, cx, cy):
        ident = self._id()
        self.items.append(
            f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{ident}" name="Chart {ident}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
            f'<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm><a:graphic>'
            '<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">'
            f'<c:chart {C} r:id="{CHART_LINK}"/></a:graphicData></a:graphic></p:graphicFrame>'
        )

    def table(self, x, y, cx, rows, header, accent):
        columns = max((len(row) for row in rows), default=0)
        if not columns:
            return
        ident = self._id()
        col_w = cx // columns
        row_h = 457200
        grid = "".join(f'<a:gridCol w="{col_w}"/>' for _ in range(columns))
        body = []
        for r, row in enumerate(rows):
            is_header = header and r == 0
            fill = accent if is_header else ("F2F2F2" if r % 2 else WHITE)
            cells = []
            for c in range(columns):
                value = row[c] if c < len(row) else ""
                text = "" if value is None else value
                cells.append(
                    f'<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>'
                    f"{paragraph(text, 1600, WHITE if is_header else DARK, is_header)}</a:txBody>"
                    f'<a:tcPr><a:solidFill><a:srgbClr val="{fill}"/></a:solidFill></a:tcPr></a:tc>'
                )
            body.append(f'<a:tr h="{row_h}">{"".join(cells)}</a:tr>')
        self.items.append(
            f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{ident}" name="Table {ident}"/>'
            '<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>'
            f'<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{col_w * columns}" cy="{row_h * len(rows)}"/></p:xfrm>'
            '<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">'
            f'<a:tbl><a:tblPr firstRow="{1 if header else 0}" bandRow="1"/><a:tblGrid>{grid}</a:tblGrid>{"".join(body)}</a:tbl>'
            "</a:graphicData></a:graphic></p:graphicFrame>"
        )


def letter(column):
    return (letter(column // 26 - 1) if column >= 26 else "") + chr(65 + column % 26)


def workbook(rows):
    """The numbers of a chart as .xlsx: what PowerPoint opens for "Edit data"."""
    def cell(row, column, value):
        at = f"{letter(column)}{row + 1}"
        if isinstance(value, (int, float)):
            return f'<c r="{at}"><v>{value}</v></c>'
        return f'<c r="{at}" t="inlineStr"><is><t>{escape(str(value if value is not None else ""))}</t></is></c>'

    main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    lines = "".join(f'<row r="{r + 1}">{"".join(cell(r, c, v) for c, v in enumerate(row))}</row>' for r, row in enumerate(rows))
    kind = "application/vnd.openxmlformats-officedocument.spreadsheetml"
    files = {
        "[Content_Types].xml": f'{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        f'<Override PartName="/xl/workbook.xml" ContentType="{kind}.sheet.main+xml"/>'
        f'<Override PartName="/xl/worksheets/sheet1.xml" ContentType="{kind}.worksheet+xml"/></Types>',
        "_rels/.rels": rels([("officeDocument", "xl/workbook.xml")]),
        "xl/workbook.xml": f'{HEAD}<workbook xmlns="{main}" {R}><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>',
        "xl/_rels/workbook.xml.rels": rels([("worksheet", "worksheets/sheet1.xml")]),
        "xl/worksheets/sheet1.xml": f'{HEAD}<worksheet xmlns="{main}"><sheetData>{lines}</sheetData></worksheet>',
    }
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, content in files.items():
            archive.writestr(name, content)
    return out.getvalue()


def chart_parts(spec):
    """A native chart and its workbook, from {"type", "categories", "series": {name: numbers}}."""
    kind = spec.get("type", "column")
    names = [str(name) for name in spec.get("categories") or []]
    series = spec.get("series") or {}
    if isinstance(series, list):
        series = {"Series 1": series}
    if kind not in ("column", "bar", "line", "pie") or not names or not series:
        raise SystemExit('a chart needs "type" (column, bar, line or pie), "categories" and "series"')
    for name, values in series.items():
        if len(values) != len(names):
            raise SystemExit(f"{name!r} has {len(values)} numbers for {len(names)} categories")
    text = f'<c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="1400"><a:solidFill><a:srgbClr val="{MUTED}"/></a:solidFill></a:defRPr></a:pPr><a:endParaRPr lang="en-US"/></a:p></c:txPr>'
    last = len(names) + 1
    points = "".join(f'<c:pt idx="{i}"><c:v>{escape(name)}</c:v></c:pt>' for i, name in enumerate(names))
    label_place = {"column": "outEnd", "bar": "outEnd", "line": "t", "pie": "bestFit"}[kind]
    plots = []
    for i, (name, values) in enumerate(series.items()):
        column = letter(i + 1)
        numbers = "".join(f'<c:pt idx="{n}"><c:v>{value}</c:v></c:pt>' for n, value in enumerate(values) if value is not None)
        fill = f'<a:solidFill><a:schemeClr val="accent{i % 6 + 1}"/></a:solidFill>'
        look = "" if kind == "pie" else f"<c:spPr>{f'<a:ln w={chr(34)}34925{chr(34)}>{fill}</a:ln>' if kind == 'line' else fill}</c:spPr>"
        plots.append(
            f'<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:strRef><c:f>Sheet1!${column}$1</c:f><c:strCache><c:ptCount val="1"/>'
            f'<c:pt idx="0"><c:v>{escape(str(name))}</c:v></c:pt></c:strCache></c:strRef></c:tx>{look}'
            f'{"<c:invertIfNegative val=" + chr(34) + "0" + chr(34) + "/>" if kind in ("column", "bar") else ""}'
            f'<c:dLbls>{text}<c:dLblPos val="{label_place}"/><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls>'
            f'<c:cat><c:strRef><c:f>Sheet1!$A$2:$A${last}</c:f><c:strCache><c:ptCount val="{len(names)}"/>{points}</c:strCache></c:strRef></c:cat>'
            f'<c:val><c:numRef><c:f>Sheet1!${column}$2:${column}${last}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{len(names)}"/>{numbers}</c:numCache></c:numRef></c:val>'
            f'{"<c:smooth val=" + chr(34) + "0" + chr(34) + "/>" if kind == "line" else ""}</c:ser>'
        )
    body = "".join(plots)
    if kind == "pie":
        plot = f'<c:pieChart><c:varyColors val="1"/>{body}<c:firstSliceAng val="0"/></c:pieChart>'
    else:
        axes = '<c:axId val="111"/><c:axId val="222"/>'
        if kind == "line":
            plot = f'<c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/>{body}<c:marker val="1"/>{axes}</c:lineChart>'
        else:
            plot = f'<c:barChart><c:barDir val="{"bar" if kind == "bar" else "col"}"/><c:grouping val="clustered"/><c:varyColors val="0"/>{body}<c:gapWidth val="60"/>{axes}</c:barChart>'
        turn = "maxMin" if kind == "bar" else "minMax"
        plot += (
            f'<c:catAx><c:axId val="111"/><c:scaling><c:orientation val="{turn}"/></c:scaling><c:delete val="0"/><c:axPos val="{"l" if kind == "bar" else "b"}"/>'
            f'<c:numFmt formatCode="General" sourceLinked="0"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="low"/>{text}<c:crossAx val="222"/></c:catAx>'
            # Every bar carries its number, so the value axis only has to start at zero.
            f'<c:valAx><c:axId val="222"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="1"/><c:axPos val="{"b" if kind == "bar" else "l"}"/>'
            '<c:numFmt formatCode="General" sourceLinked="0"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="none"/><c:crossAx val="111"/></c:valAx>'
        )
    legend = f'<c:legend><c:legendPos val="b"/><c:overlay val="0"/>{text}</c:legend>' if len(series) > 1 or kind == "pie" else ""
    xml = (
        f'{HEAD}<c:chartSpace {C} {A} {R}><c:roundedCorners val="0"/><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>{plot}</c:plotArea>{legend}'
        '<c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart><c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>'
    )
    return xml, workbook([["", *series], *([name, *(values[i] for values in series.values())] for i, name in enumerate(names))])


def charts_of(document):
    return [n for n in document.getElementsByTagName("*") if n.localName == "chart"]


def slide_faults(document):
    """What anyone would see at a glance: text beyond the edge or half across other text, or more words than room."""
    boxes, faults = [], []
    for shape in document.getElementsByTagName("*"):
        if shape.localName not in ("sp", "graphicFrame", "pic"):
            continue
        words = "".join(t.firstChild.data for t in shape.getElementsByTagName("a:t") if t.firstChild)
        spot = next((n for n in shape.getElementsByTagName("*") if n.localName == "xfrm"), None)
        if spot is None or (shape.localName == "sp" and not words.strip()):
            continue
        at, size = ([n for n in spot.childNodes if getattr(n, "localName", None) == part] for part in ("off", "ext"))
        if at and size:
            x, y = (int(at[0].getAttribute(k)) for k in ("x", "y"))
            boxes.append((x, y, x + int(size[0].getAttribute("cx")), y + int(size[0].getAttribute("cy")), words[:40] or shape.localName, shape))
    for i, one in enumerate(boxes):
        if one[0] < 0 or one[1] < 0 or one[2] > WIDTH or one[3] > HEIGHT:
            faults.append(f"{one[4]!r} goes beyond the edge")
        for other in boxes[i + 1:]:
            wide, high = min(one[2], other[2]) - max(one[0], other[0]), min(one[3], other[3]) - max(one[1], other[1])
            small = min((b[2] - b[0]) * (b[3] - b[1]) for b in (one, other))
            if wide > 0 and high > 0 and small and 0.1 < wide * high / small < 0.95:
                faults.append(f"{one[4]!r} and {other[4]!r} overlap")
        need = 0
        for paragraph in one[5].getElementsByTagName("a:p") if one[5].localName == "sp" else []:
            sizes = [int(n.getAttribute("sz")) for n in paragraph.getElementsByTagName("a:rPr") if n.getAttribute("sz")]
            said = "".join(t.firstChild.data for t in paragraph.getElementsByTagName("a:t") if t.firstChild)
            if sizes:
                tall = max(sizes) * 127  # a hundredth of a point, in the units of the page
                need += (len(said) * tall * 0.5 // max(one[2] - one[0] - 400000, 1) + 1) * tall * 1.25
        if need > (one[3] - one[1]) * 1.1:
            faults.append(f"{one[4]!r} has more words than room")
    return faults


def bullet_paragraphs(items, size=2400):
    out = []
    for item in items:
        if isinstance(item, list):
            out.extend(paragraph(sub, size - 400, MUTED, bullet="\u2013", level=1) for sub in item)
        else:
            out.append(paragraph(item, size, DARK, bullet="\u2022"))
    return out


def slide_xml(slide, accent):
    layout = slide.get("layout", "content")
    shapes = Shapes()
    background = ""
    title = slide.get("title", "")
    if layout == "title":
        shapes.box(838200, 2000000, 10515600, 1470025, [paragraph(title, 4400, DARK, True, "ctr")], anchor="b", title=True)
        shapes.rect(5486400, 3581400, 1219200, 45720, accent)
        if slide.get("subtitle"):
            shapes.box(838200, 3750000, 10515600, 1200000, [paragraph(slide["subtitle"], 2400, MUTED, align="ctr")])
    elif layout == "section":
        background = f'<p:bg><p:bgPr><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>'
        shapes.box(838200, 2743200, 10515600, 1371600, [paragraph(title, 4000, WHITE, True, "ctr")], anchor="ctr", title=True)
        if slide.get("subtitle"):
            shapes.box(838200, 4114800, 10515600, 914400, [paragraph(slide["subtitle"], 2000, WHITE, align="ctr")])
    elif layout == "content":
        shapes.rect(0, 0, WIDTH, 1143000, accent)
        shapes.box(457200, 0, WIDTH - 914400, 1143000, [paragraph(title, 3200, WHITE, True)], anchor="ctr", title=True)
        x, y, cx, cy = 609600, 1417320, WIDTH - 1219200, HEIGHT - 1417320 - 457200
        if "chart" in slide:
            beside = slide.get("bullets")
            wide = cx * 3 // 5 if beside else cx
            shapes.chart(x, y, wide, cy)
            if beside:
                shapes.box(x + wide + 304800, y, cx - wide - 304800, cy, bullet_paragraphs(beside, 2000))
        elif "table" in slide:
            spec = slide["table"]
            shapes.table(x, y, cx, spec.get("rows", []), spec.get("header", True), accent)
        elif "left" in slide or "right" in slide:
            half = (cx - 304800) // 2
            shapes.box(x, y, half, cy, bullet_paragraphs(slide.get("left", []), 2200))
            shapes.box(x + half + 304800, y, half, cy, bullet_paragraphs(slide.get("right", []), 2200))
        elif "bullets" in slide:
            shapes.box(x, y, cx, cy, bullet_paragraphs(slide["bullets"]))
        elif "text" in slide:
            parts = [paragraph(line, 2000, DARK) for line in str(slide["text"]).split("\n")]
            shapes.box(x, y, cx, cy, parts)
    else:
        raise SystemExit(f"unknown layout {layout!r}: use title, section or content")
    return (
        f"{HEAD}<p:sld {NS}><p:cSld>{background}<p:spTree>{GROUP}{''.join(shapes.items)}</p:spTree></p:cSld>"
        "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"
    )


def notes_xml(text):
    paragraphs = "".join(
        f'<a:p><a:r><a:rPr lang="en-US" dirty="0"/><a:t>{escape(line)}</a:t></a:r></a:p>' if line else "<a:p/>"
        for line in str(text).split("\n")
    )
    return (
        f"{HEAD}<p:notes {NS}><p:cSld><p:spTree>{GROUP}"
        '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes Placeholder 1"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>'
        '<p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr>'
        '<p:spPr><a:xfrm><a:off x="685800" y="4400550"/><a:ext cx="5486400" cy="3600450"/></a:xfrm>'
        '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>'
        f"<p:txBody><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"
        "</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"
    )


def theme(accent):
    colors = [("dk1", "000000"), ("lt1", "FFFFFF"), ("dk2", "44546A"), ("lt2", "E7E6E6"),
              ("accent1", accent), ("accent2", "ED7D31"), ("accent3", "A5A5A5"), ("accent4", "FFC000"),
              ("accent5", "5B9BD5"), ("accent6", "70AD47"), ("hlink", "0563C1"), ("folHlink", "954F72")]
    scheme = "".join(f'<a:{name}><a:srgbClr val="{value}"/></a:{name}>' for name, value in colors)
    fill = '<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
    line = '<a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>'
    return (
        f'{HEAD}<a:theme {A} name="ramharness"><a:themeElements>'
        f'<a:clrScheme name="ramharness">{scheme}</a:clrScheme>'
        '<a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri Light"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>'
        '<a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme>'
        f'<a:fmtScheme name="Office"><a:fillStyleLst>{fill * 3}</a:fillStyleLst><a:lnStyleLst>{line * 3}</a:lnStyleLst>'
        '<a:effectStyleLst>' + "<a:effectStyle><a:effectLst/></a:effectStyle>" * 3 + "</a:effectStyleLst>"
        f"<a:bgFillStyleLst>{fill * 3}</a:bgFillStyleLst></a:fmtScheme></a:themeElements>"
        "<a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"
    )


def notes_master(theme_name):
    """The parts that notes need once in a deck, with their content types."""
    return {
        "ppt/notesMasters/notesMaster1.xml": (
            f"{HEAD}<p:notesMaster {NS}><p:cSld><p:spTree>{GROUP}</p:spTree></p:cSld><p:clrMap {CLRMAP}/></p:notesMaster>", f"{CT}.notesMaster+xml"),
        "ppt/notesMasters/_rels/notesMaster1.xml.rels": (rels([("theme", f"../theme/{theme_name}")]), None),
        f"ppt/theme/{theme_name}": (theme("1F4E79"), "application/vnd.openxmlformats-officedocument.theme+xml"),
    }


def rels(items):
    body = "".join(
        f'<Relationship Id="rId{i + 1}" Type="{RELS}/{kind}" Target="{target}"/>' for i, (kind, target) in enumerate(items)
    )
    return f'{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{body}</Relationships>'


def write(spec, out):
    slides = spec.get("slides") or []
    if not slides:
        raise SystemExit("the spec needs at least one slide")
    accent = color((spec.get("theme") or {}).get("accent"), "1F4E79")
    files = {}
    overrides = []
    pres_rels = [("slideMaster", "slideMasters/slideMaster1.xml")]
    slide_ids = []
    has_notes = any(slide.get("notes") for slide in slides)
    for index, slide in enumerate(slides, start=1):
        files[f"ppt/slides/slide{index}.xml"] = slide_xml(slide, accent)
        items = [("slideLayout", "../slideLayouts/slideLayout1.xml")]
        overrides.append((f"/ppt/slides/slide{index}.xml", f"{CT}.slide+xml"))
        if "chart" in slide:
            xml, book = chart_parts(slide["chart"])
            files[f"ppt/charts/chart{index}.xml"] = xml
            files[f"ppt/charts/_rels/chart{index}.xml.rels"] = rels([("package", f"../embeddings/chart{index}.xlsx")])
            files[f"ppt/embeddings/chart{index}.xlsx"] = book
            overrides.append((f"/ppt/charts/chart{index}.xml", "application/vnd.openxmlformats-officedocument.drawingml.chart+xml"))
            items.append(("chart", f"../charts/chart{index}.xml"))  # CHART_LINK
        if slide.get("notes"):
            files[f"ppt/notesSlides/notesSlide{index}.xml"] = notes_xml(slide["notes"])
            files[f"ppt/notesSlides/_rels/notesSlide{index}.xml.rels"] = rels(
                [("notesMaster", "../notesMasters/notesMaster1.xml"), ("slide", f"../slides/slide{index}.xml")]
            )
            overrides.append((f"/ppt/notesSlides/notesSlide{index}.xml", f"{CT}.notesSlide+xml"))
            items.append(("notesSlide", f"../notesSlides/notesSlide{index}.xml"))
        files[f"ppt/slides/_rels/slide{index}.xml.rels"] = rels(items)
        pres_rels.append(("slide", f"slides/slide{index}.xml"))
        slide_ids.append(f'<p:sldId id="{255 + index}" r:id="rId{len(pres_rels)}"/>')
    notes_list = ""
    if has_notes:
        pres_rels.append(("notesMaster", "notesMasters/notesMaster1.xml"))
        notes_list = f'<p:notesMasterIdLst><p:notesMasterId r:id="rId{len(pres_rels)}"/></p:notesMasterIdLst>'
        for name, (content, kind) in notes_master("theme2.xml").items():
            files[name] = content
            overrides += [(f"/{name}", kind)] if kind else []
    pres_rels += [("theme", "theme/theme1.xml"), ("presProps", "presProps.xml"),
                  ("viewProps", "viewProps.xml"), ("tableStyles", "tableStyles.xml")]
    files["ppt/presentation.xml"] = (
        f'{HEAD}<p:presentation {NS} saveSubsetFonts="1">'
        '<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>'
        f"{notes_list}<p:sldIdLst>{''.join(slide_ids)}</p:sldIdLst>"
        f'<p:sldSz cx="{WIDTH}" cy="{HEIGHT}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>'
    )
    files["ppt/_rels/presentation.xml.rels"] = rels(pres_rels)
    files["ppt/slideMasters/slideMaster1.xml"] = (
        f'{HEAD}<p:sldMaster {NS}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>'
        f"<p:spTree>{GROUP}</p:spTree></p:cSld><p:clrMap {CLRMAP}/>"
        '<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>'
        '<p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz="4400"/></a:lvl1pPr></p:titleStyle>'
        '<p:bodyStyle><a:lvl1pPr><a:defRPr sz="2400"/></a:lvl1pPr></p:bodyStyle>'
        '<p:otherStyle><a:lvl1pPr><a:defRPr sz="1800"/></a:lvl1pPr></p:otherStyle></p:txStyles></p:sldMaster>'
    )
    files["ppt/slideMasters/_rels/slideMaster1.xml.rels"] = rels(
        [("slideLayout", "../slideLayouts/slideLayout1.xml"), ("theme", "../theme/theme1.xml")]
    )
    files["ppt/slideLayouts/slideLayout1.xml"] = (
        f'{HEAD}<p:sldLayout {NS} type="blank" preserve="1"><p:cSld name="Blank"><p:spTree>{GROUP}</p:spTree></p:cSld>'
        "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"
    )
    files["ppt/slideLayouts/_rels/slideLayout1.xml.rels"] = rels([("slideMaster", "../slideMasters/slideMaster1.xml")])
    files["ppt/theme/theme1.xml"] = theme(accent)
    files["ppt/presProps.xml"] = f"{HEAD}<p:presentationPr {NS}/>"
    files["ppt/viewProps.xml"] = (
        f'{HEAD}<p:viewPr {NS}><p:normalViewPr><p:restoredLeft sz="15620"/><p:restoredTop sz="94660"/></p:normalViewPr>'
        '<p:gridSpacing cx="76200" cy="76200"/></p:viewPr>'
    )
    files["ppt/tableStyles.xml"] = f'{HEAD}<a:tblStyleLst {A} def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"/>'
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    files["docProps/core.xml"] = (
        f'{HEAD}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" '
        'xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" '
        'xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">'
        f"<dc:title>{escape(str(spec.get('title', '')))}</dc:title><dc:creator>ramharness</dc:creator>"
        f'<dcterms:created xsi:type="dcterms:W3CDTF">{now}</dcterms:created>'
        f'<dcterms:modified xsi:type="dcterms:W3CDTF">{now}</dcterms:modified></cp:coreProperties>'
    )
    files["docProps/app.xml"] = (
        f'{HEAD}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">'
        f"<Application>ramharness</Application><Slides>{len(slides)}</Slides></Properties>"
    )
    files["_rels/.rels"] = (
        f'{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        f'<Relationship Id="rId1" Type="{RELS}/officeDocument" Target="ppt/presentation.xml"/>'
        '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>'
        f'<Relationship Id="rId3" Type="{RELS}/extended-properties" Target="docProps/app.xml"/>'
        "</Relationships>"
    )
    overrides += [
        ("/ppt/presentation.xml", f"{CT}.presentation.main+xml"),
        ("/ppt/slideMasters/slideMaster1.xml", f"{CT}.slideMaster+xml"),
        ("/ppt/slideLayouts/slideLayout1.xml", f"{CT}.slideLayout+xml"),
        ("/ppt/theme/theme1.xml", "application/vnd.openxmlformats-officedocument.theme+xml"),
        ("/ppt/presProps.xml", f"{CT}.presProps+xml"),
        ("/ppt/viewProps.xml", f"{CT}.viewProps+xml"),
        ("/ppt/tableStyles.xml", f"{CT}.tableStyles+xml"),
        ("/docProps/core.xml", "application/vnd.openxmlformats-package.core-properties+xml"),
        ("/docProps/app.xml", "application/vnd.openxmlformats-officedocument.extended-properties+xml"),
    ]
    files["[Content_Types].xml"] = (
        f'{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Default Extension="xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/>'
        + "".join(f'<Override PartName="{name}" ContentType="{kind}"/>' for name, kind in overrides)
        + "</Types>"
    )
    order = ["[Content_Types].xml", "_rels/.rels"]
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
        for name in order + sorted(set(files) - set(order)):
            archive.writestr(name, files[name])


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python make_pptx.py SPEC.json OUT.pptx")
    with open(sys.argv[1], encoding="utf-8-sig") as handle:
        spec = json.load(handle)
    write(spec, sys.argv[2])
    print(f"wrote {sys.argv[2]} ({len(spec['slides'])} slides)")
    accent = color((spec.get("theme") or {}).get("accent"), "1F4E79")
    for number, slide in enumerate(spec["slides"], 1):
        for fault in slide_faults(minidom.parseString(slide_xml(slide, accent))):
            print(f"slide {number}, look at this: {fault}")


if __name__ == "__main__":
    main()
