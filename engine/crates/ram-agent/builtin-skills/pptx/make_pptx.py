#!/usr/bin/env python3
"""Write a 16:9 .pptx from a JSON spec, with the Python standard library only.

Usage: python make_pptx.py SPEC.json OUT.pptx
"""
import datetime
import json
import re
import sys
import zipfile
from xml.sax.saxutils import escape

A = 'xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
R = 'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
P = 'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'
NS = f"{A} {R} {P}"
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

    def box(self, x, y, cx, cy, paragraphs, fill=None, anchor="t", inset=91440):
        ident = self._id()
        fill_xml = f'<a:solidFill><a:srgbClr val="{fill}"/></a:solidFill>' if fill else "<a:noFill/>"
        self.items.append(
            f'<p:sp><p:nvSpPr><p:cNvPr id="{ident}" name="TextBox {ident}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>'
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
        shapes.box(838200, 2000000, 10515600, 1470025, [paragraph(title, 4400, DARK, True, "ctr")], anchor="b")
        shapes.rect(5486400, 3581400, 1219200, 45720, accent)
        if slide.get("subtitle"):
            shapes.box(838200, 3750000, 10515600, 1200000, [paragraph(slide["subtitle"], 2400, MUTED, align="ctr")])
    elif layout == "section":
        background = f'<p:bg><p:bgPr><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>'
        shapes.box(838200, 2743200, 10515600, 1371600, [paragraph(title, 4000, WHITE, True, "ctr")], anchor="ctr")
        if slide.get("subtitle"):
            shapes.box(838200, 4114800, 10515600, 914400, [paragraph(slide["subtitle"], 2000, WHITE, align="ctr")])
    elif layout == "content":
        shapes.rect(0, 0, WIDTH, 1143000, accent)
        shapes.box(457200, 0, WIDTH - 914400, 1143000, [paragraph(title, 3200, WHITE, True)], anchor="ctr")
        x, y, cx, cy = 609600, 1417320, WIDTH - 1219200, HEIGHT - 1417320 - 457200
        if "table" in slide:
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
        files["ppt/notesMasters/notesMaster1.xml"] = (
            f"{HEAD}<p:notesMaster {NS}><p:cSld><p:spTree>{GROUP}</p:spTree></p:cSld><p:clrMap {CLRMAP}/></p:notesMaster>"
        )
        files["ppt/notesMasters/_rels/notesMaster1.xml.rels"] = rels([("theme", "../theme/theme2.xml")])
        files["ppt/theme/theme2.xml"] = theme(accent)
        overrides += [("/ppt/notesMasters/notesMaster1.xml", f"{CT}.notesMaster+xml"),
                      ("/ppt/theme/theme2.xml", "application/vnd.openxmlformats-officedocument.theme+xml")]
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
        + "".join(f'<Override PartName="{name}" ContentType="{kind}"/>' for name, kind in overrides)
        + "</Types>"
    )
    order = ["[Content_Types].xml", "_rels/.rels"]
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
        for name in order + sorted(set(files) - set(order)):
            archive.writestr(name, files[name].encode("utf-8"))


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python make_pptx.py SPEC.json OUT.pptx")
    with open(sys.argv[1], encoding="utf-8") as handle:
        spec = json.load(handle)
    write(spec, sys.argv[2])
    print(f"wrote {sys.argv[2]} ({len(spec['slides'])} slides)")


if __name__ == "__main__":
    main()
