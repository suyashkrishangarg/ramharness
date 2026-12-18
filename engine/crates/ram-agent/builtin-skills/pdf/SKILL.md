---
name: pdf
description: Create PDFs, or read, merge, split and extract text from them. Use when the user asks for a PDF file, or gives a .pdf to read, summarize, combine or take pages from.
---

# PDF files

The scripts come with this skill and need Python 3:

- `make_pdf.py SPEC.json OUT.pdf` writes a text PDF from the same block spec the `docx` skill
  uses. It needs nothing else.
- `pdf_tool.py` reads and edits PDFs. It needs `pypdf` (`pip install pypdf`); when pypdf is
  missing it says so.
  - `pdf_tool.py text IN.pdf [--pages 1-3]` prints the text, page by page.
  - `pdf_tool.py info IN.pdf` prints the page count, page sizes and metadata.
  - `pdf_tool.py merge OUT.pdf A.pdf B.pdf ...` joins files in order.
  - `pdf_tool.py split IN.pdf OUT.pdf --pages 2,4-6` keeps the pages listed, in that order.

Run the scripts where they are: the `Folder:` line above this text is this skill's folder.
For example: `python "<Folder>/make_pdf.py" spec.json out.pdf`.
Keep the spec and the output in the workspace. Do not copy the scripts.

## Making a PDF

1. Write the spec:

```json
{
  "title": "Meeting notes",
  "page": "a4",
  "blocks": [
    {"type": "title", "text": "Meeting notes"},
    {"type": "heading", "level": 1, "text": "Decisions"},
    {"type": "paragraph", "text": "We ship on **Friday**."},
    {"type": "bullets", "items": ["Freeze on Wednesday", "Release notes by Thursday"]},
    {"type": "numbered", "items": ["Tag", "Build", "Publish"]},
    {"type": "table", "header": true, "rows": [["Owner", "Task"], ["Asha", "Notes"]]},
    {"type": "page_break"}
  ]
}
```

2. Run `python make_pdf.py spec.json out.pdf`.
3. Check it with `python pdf_tool.py text out.pdf` when pypdf is there.

What the writer supports:

- **Fonts:** Helvetica, in regular, bold and italic. `**bold**` and `*italic*` work inside text.
- **Characters:** the Latin-1 set (Western European) only. Any other character prints as `?`.
  For other scripts, make a Word file with the `docx` skill and convert it.
- **Layout:** text wraps, pages break by themselves, and every page is numbered at the foot.
  Table columns are equal widths, and long cells wrap.

## Reading a PDF

Use `pdf_tool.py text`. A scanned PDF has no text layer, and the output says a page is empty.
Say so; do not guess at its contents.
