#!/usr/bin/env python3
"""Change a .pptx in place, with the Python standard library only. What is not named stays as it is.

Usage: python change_pptx.py DECK.pptx CHANGES.json [OUT.pptx]
"""
import json
import posixpath
import re
import sys
import zipfile
from xml.dom import minidom

from make_pptx import CT, RELS, charts_of, notes_master, notes_xml, slide_faults

REL_NS = "http://schemas.openxmlformats.org/package/2006/relationships"


def named(node, *names):
    return [n for n in node.getElementsByTagName("*") if n.localName in names]


def child(node, name):
    return next((n for n in node.childNodes if getattr(n, "localName", None) == name), None)


def text_of(node):
    return "".join(t.firstChild.data if t.firstChild else "" for t in named(node, "t"))


def put_text(node, text):
    while node.firstChild:
        node.removeChild(node.firstChild)
    node.appendChild(node.ownerDocument.createTextNode(text))


class Deck:
    def __init__(self, path):
        with zipfile.ZipFile(path) as archive:
            self.files = {name: archive.read(name) for name in archive.namelist()}
        self.xml = {}
        self.show = self.dom("ppt/presentation.xml")
        links = {r.getAttribute("Id"): r.getAttribute("Target") for r in named(self.dom("ppt/_rels/presentation.xml.rels"), "Relationship")}
        self.slides = []  # (entry in the presentation, part), as they stand in the deck
        for entry in named(self.order(), "sldId"):
            target = links[self.link(entry)]
            self.slides.append((entry, posixpath.normpath(posixpath.join("ppt", target)).lstrip("/") if not target.startswith("/") else target[1:]))

    @staticmethod
    def link(entry):
        return next(a.value for a in entry.attributes.values() if a.localName == "id" and a.prefix)

    def order(self):
        return next(n for n in named(self.show, "sldIdLst"))

    def dom(self, name):
        if name not in self.xml:
            self.xml[name] = minidom.parseString(self.files[name])
        return self.xml[name]

    def rels(self, part):
        return posixpath.join(posixpath.dirname(part), "_rels", posixpath.basename(part) + ".rels")

    def at(self, number):
        if not isinstance(number, int) or not 1 <= number <= len(self.slides):
            raise SystemExit(f"there is no slide {number}: the deck has {len(self.slides)}")
        return self.slides[number - 1]

    def free(self, stem):
        number = 1
        while f"{stem}{number}.xml" in self.files or f"{stem}{number}.xml" in self.xml:
            number += 1
        return f"{stem}{number}.xml"

    def add_part(self, name, content, kind):
        self.files[name] = content.encode("utf-8") if isinstance(content, str) else content
        types = self.dom("[Content_Types].xml")
        override = types.createElement("Override")
        override.setAttribute("PartName", "/" + name)
        override.setAttribute("ContentType", kind)
        types.documentElement.appendChild(override)

    def drop_part(self, name):
        self.files.pop(name, None)
        self.xml.pop(name, None)
        types = self.dom("[Content_Types].xml")
        for override in named(types, "Override"):
            if override.getAttribute("PartName") == "/" + name:
                override.parentNode.removeChild(override)

    def relate(self, part, kind, target):
        name = self.rels(part)
        if name not in self.files and name not in self.xml:
            self.files[name] = f'<Relationships xmlns="{REL_NS}"/>'.encode()
        links = self.dom(name)
        used = {r.getAttribute("Id") for r in named(links, "Relationship")}
        ident = next(f"rId{n}" for n in range(1, len(used) + 2) if f"rId{n}" not in used)
        link = links.createElement("Relationship")
        for key, value in (("Id", ident), ("Type", f"{RELS}/{kind}"), ("Target", target)):
            link.setAttribute(key, value)
        links.documentElement.appendChild(link)
        return ident

    # ---- the changes ----------------------------------------------------------

    def replace(self, old, new, number=None):
        done = 0
        for index, (_, part) in enumerate(self.slides, 1):
            if number not in (None, index):
                continue
            for paragraph in [p for p in named(self.dom(part), "p") if p.prefix == "a"]:
                while old in text_of(paragraph):
                    pieces = named(paragraph, "t")
                    start = text_of(paragraph).index(old)
                    end, at, first = start + len(old), 0, True
                    for piece in pieces:
                        said = piece.firstChild.data if piece.firstChild else ""
                        a, b = max(start - at, 0), min(end - at, len(said))
                        if a < b:
                            put_text(piece, said[:a] + (new if first else "") + said[b:])
                            first = False
                        at += len(said)
                    done += 1
                    if old in new:
                        break
        if not done:
            raise SystemExit(f"not found in the deck: {old!r}")

    def remove(self, number):
        entry, part = self.at(number)
        ident, link = entry.getAttribute("id"), self.link(entry)
        # Sections name the slides a second time.
        for other in [n for n in named(self.show, "sldId") if n.getAttribute("id") == ident]:
            other.parentNode.removeChild(other)
        for relation in named(self.dom("ppt/_rels/presentation.xml.rels"), "Relationship"):
            if relation.getAttribute("Id") == link:
                relation.parentNode.removeChild(relation)
        if self.rels(part) in self.files:
            for relation in named(self.dom(self.rels(part)), "Relationship"):
                if relation.getAttribute("Type").endswith("/notesSlide"):
                    notes = posixpath.normpath(posixpath.join(posixpath.dirname(part), relation.getAttribute("Target")))
                    self.drop_part(self.rels(notes))
                    self.drop_part(notes)
            self.drop_part(self.rels(part))
        self.drop_part(part)

    def place(self, entry, after):
        """Puts a slide behind another one, or first; in its section too."""
        before = self.at(after)[0] if after else None
        order = self.order()
        order.insertBefore(entry, before.nextSibling if before else order.firstChild)
        if before:
            for mark in [n for n in named(self.show, "sldId") if n.parentNode is not order]:
                if mark.getAttribute("id") == entry.getAttribute("id"):
                    mark.parentNode.removeChild(mark)
            for mark in [n for n in named(self.show, "sldId") if n.parentNode is not order]:
                if mark.getAttribute("id") == before.getAttribute("id"):
                    twin = mark.cloneNode(True)
                    twin.setAttribute("id", entry.getAttribute("id"))
                    mark.parentNode.insertBefore(twin, mark.nextSibling)

    def add(self, change):
        _, model = self.at(change.get("like") or change.get("add_after") or 1)
        part = self.free("ppt/slides/slide")
        self.add_part(part, self.dom(model).toxml(encoding="UTF-8"), f"{CT}.slide+xml")
        slide = self.dom(part)
        links = minidom.parseString(self.dom(self.rels(model)).toxml(encoding="UTF-8"))
        for relation in named(links, "Relationship"):
            if not relation.getAttribute("Type").endswith("/slideLayout"):
                relation.parentNode.removeChild(relation)
        self.files[self.rels(part)] = links.toxml(encoding="UTF-8")
        # The look comes from the model slide; its pictures, charts and tables do not come along.
        for other in named(slide, "pic", "graphicFrame", "timing", "transition"):
            if other.parentNode:
                other.parentNode.removeChild(other)
        titles, texts = [], []
        for shape in named(slide, "sp"):
            if not child(shape, "txBody"):
                continue
            kind = next((n.getAttribute("type") for n in named(shape, "ph")), None)
            if kind in ("title", "ctrTitle"):
                titles.append(shape)
            elif kind not in ("dt", "ftr", "sldNum"):
                texts.append(shape)
        if not titles and texts:  # drawn by hand: the top one is the title
            texts.sort(key=lambda s: next((int(n.getAttribute("y")) for n in named(s, "off")), 0))
            titles = [next((s for s in texts if text_of(s)), texts[0])]
            texts = [s for s in texts if s is not titles[0] and text_of(s)]
        if not titles or (change.get("bullets") and not texts):
            raise SystemExit(f"slide {change.get('like') or change.get('add_after')} has no title and text to fill; name another with \"like\"")
        self.fill(titles[0], [change.get("title", "")])
        body = max(texts, key=lambda s: len(text_of(s)), default=None)
        for shape in texts:
            if shape is body and change.get("bullets"):
                self.fill(shape, change["bullets"])
            else:
                shape.parentNode.removeChild(shape)
        entry = self.show.createElement("p:sldId")
        entry.setAttribute("id", str(max([255, *(int(n.getAttribute("id")) for n in named(self.order(), "sldId"))]) + 1))
        self.show.documentElement.setAttribute("xmlns:r", RELS)
        entry.setAttribute("r:id", self.relate("ppt/presentation.xml", "slide", posixpath.relpath(part, "ppt")))
        if change.get("notes"):
            self.add_notes(part, change["notes"])
        return entry, part

    def fill(self, shape, lines):
        body = child(shape, "txBody")
        old = [p for p in body.childNodes if getattr(p, "localName", None) == "p"]
        like = next((p for p in old if named(p, "r")), old[0])
        flat = []
        for line in lines:
            flat += [(str(sub), 1) for sub in line] if isinstance(line, list) else [(str(line), 0)]
        for text, level in flat:
            paragraph = like.cloneNode(True)
            run = next(iter(named(paragraph, "r")), None)
            for extra in [n for n in paragraph.childNodes if getattr(n, "localName", None) in ("r", "br", "fld") and n is not run]:
                paragraph.removeChild(extra)
            if run is None:
                run = body.ownerDocument.createElement("a:r")
                run.appendChild(body.ownerDocument.createElement("a:t"))
                paragraph.insertBefore(run, child(paragraph, "endParaRPr"))
            put_text(named(run, "t")[0], text)
            if level:
                look = child(paragraph, "pPr")
                if look is None:
                    look = paragraph.insertBefore(body.ownerDocument.createElement("a:pPr"), paragraph.firstChild)
                look.setAttribute("lvl", str(level))
            body.appendChild(paragraph)
        for paragraph in old:
            body.removeChild(paragraph)

    def add_notes(self, part, text):
        links = named(self.dom("ppt/_rels/presentation.xml.rels"), "Relationship")
        if not any(r.getAttribute("Type").endswith("/notesMaster") for r in links):
            theme = self.free("ppt/theme/theme")
            for name, (content, kind) in notes_master(posixpath.basename(theme)).items():
                if kind:
                    self.add_part(name, content, kind)
                else:
                    self.files[name] = content.encode("utf-8")
            masters = self.show.createElement("p:notesMasterIdLst")
            master = self.show.createElement("p:notesMasterId")
            self.show.documentElement.setAttribute("xmlns:r", RELS)
            master.setAttribute("r:id", self.relate("ppt/presentation.xml", "notesMaster", "notesMasters/notesMaster1.xml"))
            masters.appendChild(master)
            self.show.documentElement.insertBefore(masters, child(self.show.documentElement, "sldMasterIdLst").nextSibling)
        notes = self.free("ppt/notesSlides/notesSlide")
        self.add_part(notes, notes_xml(text), f"{CT}.notesSlide+xml")
        self.relate(notes, "notesMaster", "../notesMasters/notesMaster1.xml")
        self.relate(notes, "slide", posixpath.relpath(part, "ppt/notesSlides"))
        self.relate(part, "notesSlide", posixpath.relpath(notes, "ppt/slides"))

    def save(self, path):
        for name, document in self.xml.items():
            self.files[name] = document.toxml(encoding="UTF-8")
        names = sorted(self.files, key=lambda name: (name != "[Content_Types].xml", name != "_rels/.rels"))
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            for name in names:
                archive.writestr(name, self.files[name])


def change(source, changes, out):
    deck = Deck(source)
    # Numbers mean the deck as it was, so texts first, then new and moved slides, then what goes.
    for item in changes:
        if "replace" in item:
            deck.replace(item["replace"], item.get("with", ""), item.get("slide"))
        elif not {"add_after", "remove", "move"} & set(item):
            raise SystemExit(f"unknown change: {json.dumps(item)}")
    for item in reversed(changes):  # so that several behind one slide keep their order
        if "add_after" in item:
            deck.place(deck.add(item)[0], item["add_after"])
        elif "move" in item:
            deck.place(deck.at(item["move"])[0], item.get("after", 0))
    for number in sorted({item["remove"] for item in changes if "remove" in item}, reverse=True):
        deck.remove(number)
    deck.save(out)


def outline(path):
    deck = Deck(path)
    for number, (_, part) in enumerate(deck.slides, 1):
        texts = [text_of(shape) for shape in named(deck.dom(part), "sp") if text_of(shape).strip()]
        extra = " + chart" if charts_of(deck.dom(part)) else ""
        print(f"{number}. {texts[0] if texts else '(no text)'}{extra}")
        for fault in slide_faults(deck.dom(part)):
            print(f"   look at this: {fault}")


def main():
    if len(sys.argv) not in (3, 4):
        raise SystemExit("usage: python change_pptx.py DECK.pptx CHANGES.json [OUT.pptx]")
    with open(sys.argv[2], encoding="utf-8-sig") as handle:
        changes = json.load(handle)
    out = sys.argv[3] if len(sys.argv) == 4 else sys.argv[1]
    change(sys.argv[1], changes if isinstance(changes, list) else [changes], out)
    print(f"wrote {out}")
    outline(out)


if __name__ == "__main__":
    main()
