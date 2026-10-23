# mxc-probe (C0.5)

A standalone Windows probe that answers one question: **can the engine trust
MXC ProcessContainer on this host, without elevation?**

It is deliberately separate from `vendor/codex`. C0.5 does not change the fork;
the probe uses the published `mxc-sdk 1.0.1` crate and records what the host
reports and what four contained commands actually do.

## What it checks

| Step | Command | Expected result |
| --- | --- | --- |
| `echo-network-denied` | `cmd.exe /d /c echo hello` | exit 0, output `hello` |
| `write-root` | `echo write-root-ok> <root>\allowed.txt` | exit 0, file contains the marker |
| `write-readonly` | `echo should-not-write> <readonly>\readonly.txt` | write denied, target unchanged, structured `write` denial |
| `write-outside` | `echo denied> <outside>\outside.txt` | write denied, target unchanged, structured denial |

Before the steps it calls `platform_support()` and `available_backends()` and
records both JSON documents and their timing.

## Policy used for every step

- Containment: explicit `Containment::ProcessContainer(ProcessContainerConfig)`.
- Filesystem: the temporary `root` is the only read-write path; `%SystemRoot%`
  and a separate `readonly` root are read-only. `outside` is not granted.
- Network: egress, ingress and host loopback all `Deny`.
- UI: default disabled policy.
- Environment: explicit and verbatim, with no inherited user profile. MXC
  requires `SystemDrive` and `LOCALAPPDATA` to be present for a Windows process
  container even when `inheritDefaultEnv` is false; `LOCALAPPDATA` points inside
  the writable root.
- Timeout: 30 seconds per step.
- Denial capture: `captureDenials` with `mode: Block` for the two denied writes.
  The runner writes its own JSON document inside the writable root; the probe
  copies that document into `evidence/` unchanged.

## Run it

From the repository root, in a normal (non-elevated) shell:

```powershell
powershell -NoProfile -File scripts\mxc-probe.ps1
```

Or directly:

```powershell
cargo build --release --manifest-path probes\mxc-probe\Cargo.toml
.\probes\mxc-probe\target\release\mxc-probe.exe --out probes\mxc-probe\evidence\c05-mxc-probe.json
```

`--keep` retains the temporary policy roots for inspection. Without it the
probe deletes its temp tree; the report and raw denial documents are written
first.

Exit codes: `0` every acceptance item passed, `1` a step or acceptance item
failed, `2` the probe could not run (setup error, missing `cmd.exe`, no report
path).

## Result on this host

Run on 24 October 2026, Windows 11 25H2 (build 26200.9711), normal user shell:

- `platform_support`: supported, methods `["processcontainer"]`.
- `available_backends`: `processcontainer`, tier `base-container`, capabilities
  `captureDenials`, `filesystemDeniedPaths`, `filesystemEnumeratePaths`,
  `ingressHostLoopbackAllow`, `identitylessLoopbackProxy`.
- Elevation: `false` (medium integrity, `whoami /groups` `S-1-16-8192`).
- Timings: echo 49-57 ms, write-root 39-52 ms, write-readonly 1,375-1,399 ms,
  write-outside 1,381-1,396 ms; total ~2.9 s.
- Both denied writes exited 1 with `Access is denied.` on stderr, left the
  target unchanged, and produced 12 structured denials each. Each document
  contains an exact `accessType: "write"` record for the denied target.
- Every acceptance item passed. No elevation, ACL edit, user creation or host
  setup was required.

The capture steps are slower than the baseline because `captureDenials` starts
and decodes a learning-mode trace; the baseline echo and allowed write are the
numbers that matter for ordinary command latency.

## Evidence files

- `evidence/c05-mxc-probe.json` - full report: host, capabilities, policy,
  per-step commands/timings/exit codes/errors, acceptance matrix.
- `evidence/c05-mxc-probe.write-readonly.denials.json` - raw structured denial
  document for the read-only write.
- `evidence/c05-mxc-probe.write-outside.denials.json` - raw structured denial
  document for the ungranted write.

The denial documents are the runner's own output, not a probe reconstruction.
`matchingDenials` and `matchingWrite` in the report are derived from those
documents by comparing canonical paths.

## Tests

```powershell
cargo test --manifest-path probes\mxc-probe\Cargo.toml
cargo clippy --manifest-path probes\mxc-probe\Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path probes\mxc-probe\Cargo.toml -- --check
```

The unit tests cover request construction, deny-by-default network policy,
explicit ProcessContainer selection, capture opt-in, exact/negative denial
matching, path normalization, and the acceptance matrix. The live run above is
the integration and failure-path evidence: the two denial steps are expected to
fail the write while the probe itself succeeds.

## Limits

- **SDK version:** the Codex fork pins the MXC git revision
  `b21120168d70befe12356411423266bfef168446` (crate version 1.0.0) for its
  existing `codex-mxc-sandbox` wrapper. This probe uses the published
  `1.0.1` release so the checkpoint does not depend on a moving git checkout.
  The C1 sandbox seam must re-run the equivalent checks against the version the
  engine actually links.
- **Network:** the echo step runs under a deny-all network policy, but it does
  not attempt a connection. This checkpoint proves policy acceptance and
  process behavior, not packet-level enforcement. A dedicated egress-denial
  step belongs with the sandbox seam tests.
- **Scope:** one Windows 11 host, one user, no domain, no Windows 10 or AppContainer
  fallback run. Phases.md still requires the Windows 10 path and non-x64 hosts
  later.
- The raw denial documents contain local temp paths and process IDs. They are
  evidence, not production telemetry; do not ship them.
