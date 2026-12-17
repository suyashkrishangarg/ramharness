# ADR 0035: Jupyter notebooks

Status: accepted, 18 December 2026

## Context

Claude Code's Read shows a `.ipynb` as cells with their outputs, and NotebookEdit changes one
cell. ramharness's `read` returned the raw JSON: long, hard to read, and unsafe to edit by text,
because one stray quote breaks the file.

## Decision

- **`read` renders notebooks** (`ram-tools/src/notebook.rs`). It prints:
  - `[notebook: N cells, language L]`;
  - for each cell, `--- cell <n> [<type>] id=<id>`, then its source;
  - `>>> output:` followed by stream text, `text/plain` results, errors as `Name: value`, and
    pictures named (`[image/png output]`); each cell's output is capped at 2,000 characters.

  The usual line window (`offset`, `limit`) applies to this text. A file that is not notebook JSON
  is shown as plain text.
- **`notebook_edit`** uses Claude Code's parameters: `notebook_path`, `cell_id` (an id, or a
  number as `read` shows it), `new_source`, `cell_type`, and `edit_mode` (`replace`, `insert` or
  `delete`; default `replace`).
  - `replace` clears a code cell's outputs and execution count, since they describe the old code.
  - `insert` places the new cell after `cell_id`, or first without it. It needs `cell_type`, and
    gets an id on nbformat 4.5 and later.
  - Everything else in the file is kept.
  - Like `write` (ADR 0033), it needs the notebook read in this session and unchanged since.
  - Class `write`, so plan mode removes it. The settings name `NotebookEdit` maps to it.
  - Deferred behind `tool_search` (ADR 0030): one prompt line until a notebook task needs it.

## Verification

- Unit tests:
  - the rendering of markdown, code, stream, display and error outputs, against the exact
    expected text; non-notebook JSON gives `None`;
  - replace (outputs cleared, id kept), insert after a cell, delete by id;
  - an unknown cell refused;
  - an unread notebook refused.
- `ram-tools/tests/dispatch.rs`:
  - `notebook_edit` before a `read` is refused;
  - `read` shows cells and outputs, not JSON;
  - the edit then succeeds, and a second read shows the new source with the old output gone.
