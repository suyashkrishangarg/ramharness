# ADR 0051: Take the fork's exec loop out of the binary

Status: Accepted, 19 December 2026.

## Context

`ramharness exec` has run on the session actor since the engines were unified. The fork's own
exec loop stayed behind `--legacy`, "kept for comparison only". It also ran when a user gave
one of the few options only it implemented: `resume`, `fork`, `review`, `--image`,
`--output-schema` and `--profile`.

That one dependency (`codex-exec`) pulled in the whole Codex engine:
- `codex-core`, the app server and its daemon;
- the ChatGPT, cloud and analytics clients.

Measured with `cargo tree -e normal`, the CLI had 972 crates. Without `codex-exec` it would
have 746. Without `codex-exec` and `codex-utils-cli`, the crate that only described the old
flags, it would have 368. The release exe was 299 MB (98 MB zipped).

`codex-arg0` stays. It is how the binary re-enters itself as a sandbox helper (MXC, the
Windows sandbox) and as `apply_patch`.

## Decision

- **Flags.** `ram-cli` defines its own `exec` arguments: every flag the actor path used (`-m`,
  `-C`, `-s`, `-o`, `--json`, `--yolo`, `--oss`, `--local-provider`, `--worktree`,
  `--ephemeral`, `--provider` and the routing flags). `--add-dir` now maps to `run`'s
  `--add-dir` instead of falling back to the old loop. `--skip-git-repo-check` is still
  accepted and does nothing.
- **Removed options.** `--legacy`, `--image`, `--output-schema`, `--profile` and the old
  subcommands (a one-word prompt `resume`, `fork` or `review`) stop with exit 1. The message
  names what to use instead, for example `run --resume --session-id ID`. Other old flags
  (`--approve-for-me`, `--cyber-access-program`, the top-level `-c key=value`) are now usage
  errors.
- **Dependencies.** `codex-exec` and `codex-utils-cli` are no longer dependencies of `ram-cli`.
  Their source stays in the tree for reference.

## Consequences

- The debug exe went from 278 MB to 96 MB. The static release exe went from 299 MB to 65 MB
  (22 MB zipped, was 98 MB), and the release build took 21 minutes instead of 56.
- There is no in-binary way to compare against the fork's loop any more. A comparison needs an
  older release (v0.1.0 still has it).
- Tests: `exec_alias` unit tests cover parsing, `--add-dir`, and the message for each removed
  option. A smoke run of the built binary checked `exec --provider echo`, `exec --legacy` and
  `exec resume`.
