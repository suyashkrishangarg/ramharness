# Edit failure baseline — C2.1

- **Status:** recorded
- **Date:** 28 October 2026
- **Checkpoint:** C2.1 — edit and patch
- **Test:** `engine/crates/ram-tools/tests/baseline.rs`
- **Command:** `cargo test -p ram-tools --offline --test baseline -- --nocapture`

## 1. What is measured

The baseline answers one question: when a model issues a realistic `edit`
call, how often does the engine apply it, which matching strategy does it need,
and how often is the edit refused instead of applied in the wrong place?

Two deterministic sets are used. Neither calls a model, so the numbers are
reproducible on every run:

1. **Synthetic corpus** — 22 edits written from the failure modes seen in
   practice: exact edits, multi-line blocks, tokens inside a line, repeated
   text, trailing-whitespace drift, tab/space indentation drift, a one-character
   typo, CRLF and BOM files, UTF-16LE/BE files, line-ending mismatches between
   `old_string` and the file, and the refusal cases.
2. **Real source sample** — one unique, non-trivial line from each of the 15
   `ram-tools` source files. For each file the longest line that occurs exactly
   once is edited and the whole file is compared byte-for-byte with the expected
   result.

Every case declares its expected outcome. An unexpected refusal, an unexpected
strategy, or a byte mismatch fails the test, so the corpus doubles as a
regression suite.

## 2. Results

| Set | Cases | Applied | Refused as expected | Unexpected |
| --- | ---: | ---: | ---: | ---: |
| Synthetic corpus | 22 | 16 | 6 | 0 |
| Real source sample | 15 | 15 | 0 | 0 |
| **Combined** | **37** | **31** | **6** | **0** |

Applied edits by strategy:

| Strategy | Synthetic | Real source | Total |
| --- | ---: | ---: | ---: |
| Exact | 10 | 15 | 25 |
| Trailing whitespace | 2 | 0 | 2 |
| Indentation | 3 | 0 | 3 |
| Fuzzy | 1 | 0 | 1 |
| **Total** | **16** | **15** | **31** |

Refusals by error code:

| Code | Count | Cases |
| --- | ---: | --- |
| `ambiguous_match` | 3 | two identical lines, three identical tokens, two near-identical fuzzy lines |
| `invalid_arguments` | 2 | empty `old_string`, `replace_all` requested for a fuzzy match |
| `no_match` | 1 | text that does not occur in the file |
| **Total** | **6** | |

Derived rates:

- **Fallback rate:** 6 of 31 applied edits (19.4%) needed whitespace,
  indentation or fuzzy matching. The other 25 (80.6%) were exact.
- **Refusal rate:** 6 of 37 cases (16.2%) were refused. Every refusal left the
  file byte-identical.
- **Silent wrong-region edits:** 0. A multi-match is always an error unless the
  caller sets `replace_all=true`, and `replace_all` is rejected for fuzzy
  matching.

The real-source sample is deliberately biased toward exact matching: a unique
line copied from a file is exactly the input an agent usually has. It shows
that exact matching is sufficient for the common case, not that fallback is
rare in general. The synthetic corpus is the stress case for drift.

## 3. Safety properties exercised by the corpus

- A pattern that occurs twice or more is refused with `ambiguous_match` and a
  remedy that names `replace_all=true`; the file is not modified.
- Fuzzy matching that finds more than one near-identical line is refused, even
  with `replace_all=true`.
- `replace_all` only applies to exact, whitespace and indentation matches; a
  fuzzy match with `replace_all=true` is an argument error.
- A refused edit never writes. The test reads the file after every refusal and
  compares it with the original bytes.
- UTF-8 BOM, UTF-16LE/BE BOM, CRLF and bare-CR files round-trip unchanged
  outside the edited region.
- An `old_string` with CRLF matches an LF file and the file keeps its own line
  ending; an `new_string` with LF is written with the file's line ending.

## 4. Known limits

- **Mixed line endings are normalized to the dominant ending.** The decoder
  detects the dominant ending (CRLF, LF or CR) and re-encodes every line with
  it. A file with one stray CRLF among LF lines comes back with all LF lines.
  This is deliberate: preserving per-line endings through an arbitrary edit
  would make matching and replacement ambiguous. The behavior is covered by
  `text::tests::mixed_line_endings_are_normalized_to_the_dominant_ending`.
  The repository's own files are uniform, so this does not affect the baseline;
  `dispatch.rs` had one stray CRLF at end of file and was normalized once.
- **Symlink behavior is not exercised on this host.** The symlink tests need
  `SeCreateSymbolicLinkPrivilege`; this Windows account does not have developer
  mode or elevation, so the tests skip. The code paths are:

  - `edit` resolves a symlink to its target and writes the target atomically;
    the link stays a link.
  - `apply_patch` refuses `Delete File` and `Move to` when the source is a
    symlink (`unsupported`), because the resolved path is the target.
  - `apply_patch` refuses `Add File` over any existing path, including a
    dangling symlink, using `symlink_metadata`.

  The non-symlink half of `Workspace::resolve_no_follow` is always tested; the
  symlink half runs on Linux/macOS and on Windows with developer mode.
- **Fuzzy matching is line-based and bounded.** It is a similarity fallback for
  a single region, not a semantic diff. A hunk that spans a large block with
  many changed lines should be expressed as an exact block or split into
  smaller edits.

## 5. Reproduction

```powershell
cd engine
$env:RUST_MIN_STACK = '33554432'
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p ram-tools --offline --test baseline -- --nocapture
```

The test prints one line per case, then the corpus summary, strategy counts and
refusal counts. The summary lines are the source of the numbers above.
