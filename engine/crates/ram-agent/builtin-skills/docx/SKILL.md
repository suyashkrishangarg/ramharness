---
name: docx
description: Create or change Word documents (.docx). Use when the user asks for a Word file, a document to email or print as Word, or a change to a .docx. To read one, use the `read` tool.
---

# Word documents

`make_docx.py SPEC.json OUT.docx` writes a document from a JSON spec. It needs Python 3 and
nothing else. Run it where it is: the `Folder:` line above this text is this skill's folder.
For example: `python "<Folder>/make_docx.py" spec.json out.docx`.
Keep the spec and the output in the workspace. Do not copy the script.

## Changing a document

For new wording, a new paragraph or one less, use the `edit` tool on the .docx with the text `read`
shows. For many changes at once, or to say which style a new paragraph takes, use the script:

`python "<Folder>/edit_docx.py" in.docx edits.json out.docx` keeps the look of everything it does not
change. `out.docx` may be the same file. The edits are done in order:

```json
[
  {"replace": "[NAME]", "with": "Ada Moss"},
  {"after": "text in a paragraph", "add": [
    {"text": "5. Costs", "like": "4. Dates"},
    {"text": "Each side pays its own."}
  ]},
  {"before": "text in a paragraph", "add": [{"text": "A new paragraph."}]},
  {"delete": "text in a paragraph"}
]
```

`like` names a paragraph whose style the new one takes; without it, that of its neighbour. When a text
is not there, nothing is written and it says so. Check the result with `read` once.

## Making a document

1. Write the content first, then the spec. The spec is one JSON object:

```json
{
  "title": "Quarterly report",
  "page": "a4",
  "blocks": [
    {"type": "title", "text": "Quarterly report"},
    {"type": "heading", "level": 1, "text": "Summary"},
    {"type": "paragraph", "text": "Revenue rose **12%**; costs were *flat*. Code looks like `x = 1`."},
    {"type": "bullets", "items": ["First point", "Second point"]},
    {"type": "numbered", "items": ["Step one", "Step two"]},
    {"type": "table", "header": true, "rows": [["Region", "Sales"], ["North", "120"]]},
    {"type": "quote", "text": "A quoted passage."},
    {"type": "page_break"}
  ]
}
```

2. Run `python make_docx.py spec.json out.docx`. It prints the path and the number of blocks.
3. Check the result with the `read` tool before you report.

Formatting rules:

- **Inline formatting:** `**bold**`, `*italic*` and `` `code` `` work in paragraphs, list items,
  quotes and table cells. A newline in `text` is a line break.
- **Headings:** levels 1 to 3. Word builds a table of contents from them.
- **Page size:** `page` is `a4` (the default) or `letter`. Margins are 2.5 cm.
- **Lists:** each `numbered` block starts again from 1.
