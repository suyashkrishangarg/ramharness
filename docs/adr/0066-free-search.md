# ADR 0066: Searching the web needs no approval, and commands may read kept outputs

Status: Accepted, 24 December 2026, at the owner's direction. Changes ADR 0026 (who may use the web tools) and ADR 0065 (who
may read kept outputs).

## Context

A session in the ask modes stopped at every web search, and a session without a mode or `--allow-network` could not search
at all. And a model that wanted to filter a long kept output tried a shell command first, which the sandbox refused; one
run then paged through the file for 394,000 tokens.

## Decision

- **`web_search` runs in every session and mode without a question.** Your own `deny` and `ask` rules, `--disallowed-tools` and
  a managed policy that turns off the network or the browser still count.
- **`web_fetch` may open a page that a search of the same session returned,** also without a question. The address must be the
  same, except for the part after `#`, and an https address of a named site: not an IP address, a port, or a local name.
  Any other page is asked about as before, or needs `--allow-network`.
- **Sandboxed commands may read the kept outputs of their own project,** and not change them.
- Unchanged: shell commands reach the network only with `--allow-network`.

## What this gives up

The words of a search go to the search service (Exa first, see ADR 0026). A page or file with hidden instructions could make a
model put something private into a search. Fetching is kept narrow for the same reason: an address the model wrote itself
can carry anything to anyone, one that came from the search service cannot. Whoever does not want this adds
`"deny": ["WebSearch"]`, or `"ask"`, to the permissions.

A kept output can contain what an earlier command printed. A later command in the same project could already have
printed it again.

## Evidence

`a_free_call_is_not_asked_about_unless_a_rule_says_so` (ram-policy), `a_page_it_found_may_be_read_and_no_other` (ram-server) and
`a_command_reads_a_kept_output_and_cannot_change_it` (ram-server, in the real sandbox).
