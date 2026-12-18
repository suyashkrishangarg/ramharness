---
name: pptx
description: Create or read PowerPoint decks (.pptx). Use when the user asks for slides, a deck, a presentation or a PowerPoint file, or gives a .pptx to read or summarize.
---

# PowerPoint decks

Two scripts come with this skill. They need Python 3 and nothing else.

- `make_pptx.py SPEC.json OUT.pptx` writes a 16:9 deck from a JSON spec.
- `read_pptx.py IN.pptx` prints each slide's text and speaker notes.

Run the scripts where they are: the `Folder:` line above this text is this skill's folder.
For example: `python "<Folder>/make_pptx.py" spec.json out.pptx`.
Keep the spec and the output in the workspace. Do not copy the scripts.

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
    {"title": "Regional sales", "table": {"header": true, "rows": [["Region", "Sales"], ["North", "120"]]}},
    {"title": "Before and after", "left": ["Manual", "Slow"], "right": ["Automated", "Fast"]},
    {"layout": "content", "title": "Next steps", "text": "A paragraph instead of bullets."}
  ]
}
```

3. Run `python make_pptx.py spec.json out.pptx`.
4. Check the result with `python read_pptx.py out.pptx`.

Slide rules:

- **Layouts:**
  - `title`: a large title and an optional subtitle;
  - `section`: a divider slide;
  - `content`, the default: a title and one of `bullets`, `text`, `table`, or `left` with
    `right` for two columns.
- **Bullets:** a list nested inside `bullets` is a second level under the bullet before it.
  `**bold**` works in bullets, text and table cells.
- **`notes`:** speaker notes for the slide.
- **`theme.accent`:** a hex colour for title bars and section slides.
- **Text that does not fit is not shrunk.** Keep bullets short, and split a long slide into
  two.

## Reading a deck

`python read_pptx.py in.pptx` prints `## Slide N` followed by the slide's text, in shape order,
with tables as rows, and then `Notes:` and the speaker notes.
