---
name: docx
description: Create or read Word documents (.docx). Use when the user asks for a Word file, a .docx, or a document to download, email or print as Word, or gives a .docx to read or summarize.
---

# Word documents

Two scripts come with this skill. They need Python 3 and nothing else.

- `make_docx.py SPEC.json OUT.docx` writes a document from a JSON spec.
- `read_docx.py IN.docx` prints a document's text as Markdown: headings, lists and tables.

Run the scripts where they are: the `Folder:` line above this text is this skill's folder.
For example: `python "<Folder>/make_docx.py" spec.json out.docx`.
Keep the spec and the output in the workspace. Do not copy the scripts.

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
3. Check the result with `python read_docx.py out.docx`. Read the output before you report.

Formatting rules:

- **Inline formatting:** `**bold**`, `*italic*` and `` `code` `` work in paragraphs, list items,
  quotes and table cells. A newline in `text` is a line break.
- **Headings:** levels 1 to 3. Word builds a table of contents from them.
- **Page size:** `page` is `a4` (the default) or `letter`. Margins are 2.5 cm.
- **Lists:** each `numbered` block starts again from 1.

## Reading a document

`python read_docx.py in.docx` prints the document's text:

- headings as `#`, list items as `-`, tables as Markdown tables;
- tracked insertions as text; deletions are left out.

Quote what you use from it. Do not guess at content the output does not show, such as images
or text boxes, which it skips.
