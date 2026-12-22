# ADR 0064: The last of the Codex fork is gone

Status: Accepted, 23 December 2026. Closes ADR 0003 and ADR 0004.

## Context

`engine/` still held 48 packages of the Codex CLI fork: 333,000 lines of Rust beside 105,000 of ours.
The program used two functions of them: one that starts it (load `.env`, make a large stack, build
the runtime) and one that finds the home folder. Those two brought in 43 packages, their
dependencies, and 27 exceptions in the security audit for code we never ran.

## Decision

- `ram-cli/src/start.rs` does what the two functions did. `CODEX_HOME` no longer counts: with it
  set, ramharness kept its chats in Codex's folder.
- Before removing the rest we compared it with ours and took over what was better:
  - **Patches** use the line named after `@@` to pick a place when several fit, and accept an
    omitted first `@@`, an empty context line, and a here-document or code fence around the patch.
  - **Commands that only read** may be chains and pipes of such commands, with quotes read properly.
    The scheduler can run them beside other reads; permissions are unchanged.
  - **Pictures** over 2048 pixels or 5 MB are made smaller instead of refused.
- Not taken: the network proxy (ours is `ram-sandbox/src/egress.rs`), process hardening (it stops
  debuggers, and our sandbox does not rely on it), and the terminal library.
- The workspace is `crates/*`. Its dependency list holds only what they use.

## Consequences

- A debug build of the program is 65 MB instead of 103 MB, and its dependency tree has 492 entries
  instead of 1,048.
- Features of shared libraries that the fork turned on by accident are now asked for where they are
  used.
