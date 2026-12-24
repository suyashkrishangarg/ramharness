# ADR 0041 — Built-in document skills

**Version:** 1.0
**Date:** 19 December 2026
**Status:** Accepted (owner direction: every Claude Code and Cowork feature, and better)
**Owner:** Suyash

## Context

Cowork makes real office files: Word documents, Excel workbooks, PowerPoint decks and PDFs. It
does this with document skills, which are instructions plus scripts. ramharness had the skill
format (`skill` tool, progressive disclosure) but shipped no skills, so a fresh install could
not produce a `.docx`.

The usual scripts depend on python-docx, openpyxl, python-pptx and reportlab. Requiring them
would add about 50 MB of packages to every machine, against the lean-storage rule.

## Decision

- **Four built-in skills,** `docx`, `xlsx`, `pptx` and `pdf`, in
  `engine/crates/ram-agent/builtin-skills/`. They are compiled into the binary with
  `include_str!`.
- **Standard library only.** Each skill has a JSON-spec writer and a reader:
  - `make_docx.py`: title, headings 1 to 3, paragraphs with `**bold**`/`*italic*`/`` `code` ``,
    bullets, numbered lists (each restarting at 1), tables with a header row, quotes, page breaks,
    and A4 or Letter pages. `read_docx.py` prints Markdown.
  - `edit_docx.py` (24 December 2026): replaces, adds and deletes paragraphs of a document that exists,
    and leaves everything else as it was. Text split over several runs is found.
  - `make_xlsx.py`: several sheets, typed cells, formulas (recalculated on open), number formats
    by column, a bold, filtered header row, freeze panes and widths. `read_xlsx.py` prints CSV,
    with `--formulas` to show formulas.
  - `make_pptx.py`: 16:9 decks with title, section and content slides. Content slides take
    bullets on two levels, text, a table or two columns. Speaker notes and an accent colour are
    supported. `read_pptx.py` prints slides and notes.
  - `make_pdf.py`: the docx block spec, rendered with Helvetica, wrapping, page breaks, tables
    and page numbers, for Latin-1 text. `pdf_tool.py` reads text and info, and merges and
    splits, using pypdf when it is installed.
- **Where the files go.** Discovery writes the skills to `~/.ramharness/builtin-skills/<name>/`.
  It rewrites them only when a content hash (`.stamp`) differs, so an upgrade replaces them and
  an unchanged install is left alone.
  - A workspace, home or plugin skill of the same name wins.
  - `RAMHARNESS_NO_BUILTIN_SKILLS=1` turns the built-ins off.
- **Scripts run where they are.**
  - A `skill` answer now begins with `Folder: <path>`, and the skills tell the model to run
    `python "<Folder>/make_docx.py" …`.
  - The sandbox grants read-only access to the home skill folders, the built-in folder and
    plugin skill folders (`home_skill_roots`), never write access.
  - Without the grant the model copied the scripts through its own output, or could not run
    them at all.

## Consequences

- A fresh install makes Word, Excel, PowerPoint and PDF files with no extra packages. Each
  session's prompt lists four more skills, one line each.
- **Formula results:** the writer leaves formula values to Excel or LibreOffice, which compute
  them on open (`fullCalcOnLoad`). `read_xlsx.py` shows the formulas for files the script made.
- **PDF characters:** the PDF writer covers Latin-1 only. For other scripts the skill says to
  make a Word file instead.

## Verified

- **Parsers:** every writer's output was opened by an independent parser, in a temporary venv
  that was then deleted.
  - python-docx read the styles, the table and the A4 size.
  - openpyxl read the formulas, the formats (including `"₹"#,##0.00`), the bold header, the
    freeze pane, widths, autofilter and typed values.
  - python-pptx read 6 slides, notes, the table and the 16:9 size.
  - pypdf opened the PDF in strict mode: 4 pages, text in reading order, split and merge.
- **Unit test:** `builtin_document_skills_are_written_to_home_and_yield_to_a_skill_of_the_same_name`
  covers writing, the stamp, bundled-file listing (no `.stamp`), override by name and
  `home_skill_roots`.
- **Live with Gemini 3.5 flash lite:**
  - "Make a Word document named cats.docx …": the model loaded `docx` and ran the script from the
    skill folder inside the MXC sandbox, then checked the result with `read_docx.py`.
    python-docx confirmed the title, intro, three list items, a heading and the 4×2 table.
    Before the read grant, the same run failed with "can't open file".
  - "Make budget.xlsx …": the file has a `=SUM(B2:B4)` total and `#,##0.00` formats.

## Addendum: reading moved into the `read` tool

Reading no longer needs a skill. The `read` tool opens PDF, Word, Excel and PowerPoint files itself
(`ram-tools/src/document.rs`): it returns headings, lists and tables as Markdown, sheets as rows
with their formulas, slides with their notes, and pages with their numbers. It works in plan mode,
starts no Python and costs one call. `read_docx.py`, `read_xlsx.py`, `read_pptx.py` and the `text`
command of `pdf_tool.py` were removed; the skills now cover making and changing files. A scanned
PDF has no text to return, and the tool says so.

## Addendum: `edit` works on Word files (25 December 2026)

`read` shows the text of a `.docx`, so models tried `edit` on it, were refused, and then unpacked the file and changed its XML by
hand in 10 to 15 steps. `edit` now takes a `.docx` too. It matches on the text `read` showed. A change inside a paragraph keeps the
look of the words it starts in; a new line becomes a paragraph that looks like its nearest neighbour of the same kind (heading, list
item or plain text). What cannot be placed safely, such as a new table or a paragraph that holds a picture, is refused and nothing
is written. The `docx` skill and `edit_docx.py` stay for that.
