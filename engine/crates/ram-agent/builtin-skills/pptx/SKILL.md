---
name: pptx
description: Make or change PowerPoint decks (.pptx) with real charts, speaker notes and a check of the layout. Use when the user asks for slides, a deck, a presentation or a PowerPoint file. To read one, use the `read` tool.
---

# PowerPoint decks

`make_pptx.py SPEC.json OUT.pptx` writes a 16:9 deck from a JSON spec. It needs Python 3 and
nothing else. Run it where it is: the `Folder:` line above this text is this skill's folder.
For example: `python "<Folder>/make_pptx.py" spec.json out.pptx`.
Keep the spec and the output in the workspace. Do not copy the script.

## Making a deck

1. Plan the story first: one idea per slide, a title that states the point, and at most about
   six short bullets. Put detail in the speaker notes, not on the slide.
2. Write the spec:

```json
{
  "title": "Q4 review",
  "theme": {"accent": "1F4E79"},
  "slides": [
    {"layout": "title", "title": "Q4 review", "subtitle": "Sales team, December 2026"},
    {"layout": "section", "title": "Results"},
    {"title": "Revenue grew 12% on new accounts",
     "bullets": ["New accounts: 48", "Churn fell to 3%", ["Two-level bullets nest in a list"]],
     "notes": "Mention the two largest deals."},
    {"title": "Sales doubled in three years",
     "chart": {"type": "column", "categories": ["2024", "2025", "2026"], "series": {"Sales": [60, 85, 120]}},
     "bullets": ["2025: the first shop"]},
    {"title": "Regional sales", "table": {"header": true, "rows": [["Region", "Sales"], ["North", "120"]]}},
    {"title": "Before and after", "left": ["Manual", "Slow"], "right": ["Automated", "Fast"]},
    {"layout": "content", "title": "Next steps", "text": "A paragraph instead of bullets."}
  ]
}
```

3. Run `python make_pptx.py spec.json out.pptx`.
4. It names slides to look at again: text that overlaps, leaves the page or has no room. Mend the
   spec and run it once more. No need to read the deck back.

Slide rules:

- **Layouts:**
  - `title`: a large title and an optional subtitle;
  - `section`: a divider slide;
  - `content`, the default: a title and one of `bullets`, `text`, `table`, `chart` (with
    `bullets` beside it, if any), or `left` with `right` for two columns.
- **Charts** are PowerPoint's own, with their numbers in them: `column`, `bar`, `line` or `pie`.
- **Bullets:** a list nested inside `bullets` is a second level under the bullet before it.
  `**bold**` works in bullets, text and table cells.
- **`notes`:** speaker notes for the slide.
- **`theme.accent`:** a hex colour for title bars and section slides.
- **Text that does not fit is not shrunk.** Keep bullets short, and split a long slide into
  two.

## Changing a deck

`change_pptx.py DECK.pptx CHANGES.json` changes a deck where it is; everything not named keeps its
look and place. Add a third path to write a copy instead. The changes are a list:

```json
[
  {"replace": "1,150 euros", "with": "1,400 euros", "slide": 3},
  {"add_after": 2, "like": 2, "title": "Who helps", "bullets": ["Ines: pruning"], "notes": "Thank them."},
  {"remove": 4},
  {"move": 5, "after": 1}
]
```

Slide numbers are those of the deck before any change, as `read` shows them. `slide`, `like` and
`notes` may be left out: a text is then replaced everywhere, and a new slide looks like the one before
it. The script prints the new order of the slides, so there is no need to read the deck back.
