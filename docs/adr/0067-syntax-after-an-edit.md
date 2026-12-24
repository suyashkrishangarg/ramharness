# ADR 0067: An edit that breaks a file says so

Status: Accepted, 24 December 2026.

## Context

A 30B model left an unmatched bracket in a Python file and noticed about 20 steps later, when a script of its own loaded that
file. It undid its work and broke the file the same way again. Language servers report such an error with the edit (ADR
0038), but only where one is installed.

## Decision

- After `edit`, `write` and `apply_patch` the changed file is parsed with the tree-sitter grammars the search index already
  brings: Python, Rust, JavaScript, TypeScript, JSON. No program is started, and the output grows only when there is an error.
- The model is told the file, the line and what stands there, once: when the file parsed before the change, or is new. A
  file that did not parse before is not spoken of, so a syntax the grammar does not know does not repeat itself.
- The change is kept. A model may break a file on the way to a larger change.
- For TypeScript the text says "may not parse", since that grammar lags behind the language.

## Evidence

Valid files called broken (`valid_files_are_not_called_broken`, run by hand): Rust 0 of 995, JavaScript and JSON 0 of about 100,
Python 1 of about 7,300 (two more are broken on purpose), TypeScript 13 of about 900. Whether it saves steps has not been
measured.
