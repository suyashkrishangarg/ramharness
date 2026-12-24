"""Changes a Word document and keeps its look. Python 3, no other package.

    python edit_docx.py IN.docx EDITS.json OUT.docx

EDITS.json is a list, done in order:
  {"replace": "old text", "with": "new text"}      everywhere, also when Word split the words
  {"after": "text in a paragraph", "add": [...]}   new paragraphs behind the last one with that text
  {"before": "text in a paragraph", "add": [...]}  the same, in front of the first one
  {"delete": "text in a paragraph"}                every paragraph with that text
A paragraph to add is {"text": "...", "like": "text in a paragraph whose style it takes"}.
"""

import json
import re
import sys
import zipfile
from xml.sax.saxutils import escape, unescape

# Not a paragraph that holds others, as one with a text box does.
PARAGRAPH = re.compile(r"<w:p(?: [^>]*)?>(?:(?!<w:p[ >]).)*?</w:p>", re.S)
TEXT = re.compile(r"(<w:t(?: [^>]*)?>)(.*?)(</w:t>)", re.S)
RUN = re.compile(r"<w:r(?: [^>]*)?>.*?</w:r>", re.S)
ENTITIES = {"&quot;": '"', "&apos;": "'"}


def text_of(paragraph):
    return "".join(unescape(m[2], ENTITIES) for m in TEXT.finditer(paragraph))


def with_texts(paragraph, texts):
    """The paragraph with its pieces of text replaced, one by one."""
    left = iter(texts)
    return TEXT.sub(lambda m: f'<w:t xml:space="preserve">{escape(next(left))}</w:t>', paragraph)


def replace(paragraph, old, new):
    """The new text takes the look of the piece the old one starts in."""
    pieces = [unescape(m[2], ENTITIES) for m in TEXT.finditer(paragraph)]
    whole, at, count = "".join(pieces), 0, 0
    while (at := whole.find(old, at)) >= 0:
        end, start, first = at + len(old), 0, True
        for index, piece in enumerate(pieces):
            stop = start + len(piece)
            low, high = max(at, start), min(end, stop)
            if low < high:
                pieces[index] = piece[: low - start] + (new if first else "") + piece[high - start :]
                first = False
            start = stop
        whole, at, count = "".join(pieces), at + len(new), count + 1
    return (with_texts(paragraph, pieces) if count else paragraph), count


def made_like(paragraph, text):
    """A new paragraph with the style of another and the look of its first words."""
    opening = re.match(r"<w:p(?: [^>]*)?>", paragraph)[0]
    # Word wants the ids of paragraphs to differ.
    opening = re.sub(r' w14:(paraId|textId)="[^"]*"', "", opening)
    style = re.search(r"<w:pPr>.*?</w:pPr>|<w:pPr/>", paragraph, re.S)
    look = next((re.search(r"<w:rPr>.*?</w:rPr>", run[0], re.S) for run in RUN.finditer(paragraph) if "<w:t" in run[0]), None)
    lines = '</w:t><w:br/><w:t xml:space="preserve">'.join(escape(line) for line in text.split("\n"))
    return f'{opening}{style[0] if style else ""}<w:r>{look[0] if look else ""}<w:t xml:space="preserve">{lines}</w:t></w:r></w:p>'


def found(xml, text):
    places = [m for m in PARAGRAPH.finditer(xml) if text in text_of(m[0])]
    if not places:
        sys.exit(f"no paragraph has the text {text!r}; nothing was written. `read` shows the text of the document.")
    return places


def change(xml, edit):
    if "replace" in edit:
        total = 0

        def one(match):
            nonlocal total
            new, count = replace(match[0], edit["replace"], edit["with"])
            total += count
            return new

        return PARAGRAPH.sub(one, xml), total
    if "delete" in edit:
        places = found(xml, edit["delete"])
        for place in reversed(places):
            xml = xml[: place.start()] + xml[place.end() :]
        return xml, len(places)
    behind = "after" in edit
    places = found(xml, edit["after" if behind else "before"])
    place = places[-1] if behind else places[0]
    new = "".join(made_like(found(xml, item["like"])[0][0] if item.get("like") else place[0], item["text"]) for item in edit["add"])
    at = place.end() if behind else place.start()
    return xml[:at] + new + xml[at:], len(edit["add"])


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    source, edits, target = sys.argv[1:]
    with open(edits, encoding="utf-8-sig") as file:
        edits = json.load(file)
    with zipfile.ZipFile(source) as archive:
        parts = [(info, archive.read(info)) for info in archive.infolist()]
    # Headers, footers and notes take replacements too; the rest is about the text itself.
    others = re.compile(r"word/(header|footer|footnotes|endnotes)\d*\.xml")
    texts = {info.filename: data.decode("utf-8") for info, data in parts
             if info.filename == "word/document.xml" or others.fullmatch(info.filename)}
    for edit in edits:
        total = 0
        for name in texts:
            if name == "word/document.xml" or "replace" in edit:
                texts[name], count = change(texts[name], edit)
                total += count
        if not total:
            sys.exit(f"{edit['replace']!r} is not in the document; nothing was written. `read` shows the text of the document.")
        print(f"{next(iter(edit))} {next(iter(edit.values()))!r}: {total}")
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as archive:
        for info, data in parts:
            archive.writestr(info, texts[info.filename].encode("utf-8") if info.filename in texts else data)
    print(f"wrote {target}")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
