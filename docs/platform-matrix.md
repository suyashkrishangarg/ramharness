# Platform matrix — C3.2

- **Status:** verified on four platform backends
- **Date:** 31 October 2026
- **Checkpoint:** C3.2 — Windows 10 AppContainer backend
- **Crate:** `engine/crates/ram-sandbox`

This document records what is verified, on what host, with what backend. A cell
is only marked verified when a live test produced the result on that platform.
Anything else says so.

## 1. Backends

| Platform | Containment | Sandbox method | Status |
| --- | --- | --- | --- |
| Windows 11 x64 (build ≥ 22000) | `ProcessContainer` | MXC `processcontainer` | verified locally |
| Windows 10 22H2 (build < 22000) | `AppContainer` | `CreateAppContainerProfile` + Job Object | verified locally & CI (`tests/appcontainer.rs`) |
| Linux x64 | `Bubblewrap` | MXC `bubblewrap` | verified locally (WSL) & CI |
| Linux x64 (no bwrap) | `Lxc` if available | MXC `lxc` | not exercised |
| macOS ARM64 | `Seatbelt` | MXC `sandbox_init` | verified via CI (`macos-14`, run 41182691996) |
| macOS x64 | `Seatbelt` | MXC `sandbox_init` | not exercised |

`MxcProbe::containment()` returns the mapped MXC backend or `None`. On Windows 10,
the engine doctor selects `AppContainerBackend` (`ram-appcontainer-helper`).

## 2. Capability matrix

`✅` verified live · `⚠️` verified as fail-closed · `—` not applicable · `?` unverified

| Capability | Win 11 (MXC) | Win 10 (AppContainer) | Linux x64 | macOS ARM |
| --- | --- | --- | --- | --- |
| exec inside sandbox | ✅ | ✅ | ✅ | ✅ |
| read inside root | ✅ | ✅ | ✅ | ✅ |
| write inside root | ✅ | ✅ | ✅ | ✅ |
| write outside root denied | ✅ | ✅ | ✅ | ✅ |
| structured violation on denied read | ✅ | ✅ | ✅ | ✅ |
| structured violation on denied write | ✅ | ✅ | ✅ | ✅ |
| network denied by default | ✅ | ✅ | ✅ | ✅ |
| network allowed explicitly | ✅ | — | ⚠️ | ✅ |
| run stop + reap | ✅ | ✅ (Job Object) | ✅ | ✅ |
| in-flight cancellation | ✅ | ✅ (CancelToken) | ✅ | ✅ |
| startup p50/p95 recorded | ✅ | ✅ (cold 28 ms) | ✅ | ✅ |

**Linux network-allow** is `⚠️` on this host: `slirp4netns` is absent, so the
backend refuses to allow egress and names the missing package. That is the
designed fail-closed path. The CI `sandbox-linux` job installs
`bubblewrap slirp4netns iptables` and exercises the real allow path.

## 3. Startup latency

| Platform | cold | min | p50 | p95 | max | samples |
| --- | --- | --- | --- | --- | --- | --- |
| Windows 11 x64 (26200) | 45 ms | 34 ms | 40 ms | 62 ms | 62 ms | 20 |
| Linux x64 (WSL Ubuntu 26.04) | 13 ms | 11 ms | 11 ms | 23 ms | 23 ms | 20 |
| macOS ARM64 | 23 ms | 12 ms | 17 ms | 26 ms | 26 ms | 20 |

Reproduce with:

```powershell
cd engine
cargo test -p ram-sandbox --offline --test startup -- --ignored --nocapture
```

```bash
wsl.exe -d Ubuntu -- bash -lc 'cd /mnt/c/Users/suyash/Downloads/coding/engine && cargo test -p ram-sandbox --offline --test startup -- --ignored --nocapture'
```

## 4. Platform-specific behaviour

### Windows

- **Build gate.** `MxcProbe` reads `CurrentBuildNumber` from
  `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`. Below `22000` the backend
  fails closed with a reason pointing at C3.2.
- **`desktop_access` defaults true.** `ui.disable = true` makes PowerShell 5.1,
  Node and `where.exe` fail with `STATUS_DLL_INIT_FAILED` inside
  ProcessContainer. Clipboard and input injection stay closed regardless.
- **`host_loopback` follows `NetworkMode`.** Loopback egress needs it allowed.
- **Denial capture is ETW.** Opt-in, ~1.35 s per run. Reports denied ancestor
  directories and registry/console probes, not always the final blocked file.
- **`Path::canonicalize` returns `\\?\C:\...`.** Never use that as a `cmd.exe`
  cwd; it is rejected.
- **Git Bash cannot start** under ProcessContainer (ADR 0007).

### Windows 10 (AppContainer backend)

- **Token SID isolation.** AppContainer derives a package SID (`S-1-15-2-...`)
  from the session profile name. Filesystem access outside explicitly granted
  roots is blocked by the Windows kernel security reference monitor.
- **WindowStation/Desktop participation.** Grants participant access to
  `GetProcessWindowStation` and `GetThreadDesktop` to avoid `0xC0000142`
  (`STATUS_DLL_INIT_FAILED`) on interactive console processes.
- **Zero-capability network denial.** Omits `internetClient` capability; network
  connections fail immediately with `WSAEACCES` (10013) at socket creation.
- **Job Object lifecycle.** Processes assigned to a private Job Object configured
  with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Cancelling or exiting kills all
  descendants cleanly.

### Linux

- **Bubblewrap baseline binds** `/bin`, `/lib*`, `/usr/bin`, `/usr/lib`,
  `/usr/share`. Do **not** bind `/usr` wholesale — it exposes `/usr/local`.
- **`host_loopback` is always deny.** Bubblewrap rejects an allowing ingress
  posture.
- **Network allow requires** `slirp4netns` plus `iptables`/`nftables`. When
  `MxcProbe::proxy_enforcement()` reports unsupported, the backend fails closed
  and names both packages.
- **`/tmp` is a private tmpfs inside bwrap.** A test that writes to `/tmp`
  writes into a throwaway mount; target a real host directory outside the
  workspace instead.
- **Denials are synthesized from stderr:** `Permission denied`,
  `Operation not permitted`, `Read-only file system`.

### macOS

- **Seatbelt** via `sandbox_init`; `platform_support()` requires it.
- Commands are passed to `/bin/sh -c`, so POSIX argv rendering applies.
- Verified on `macos-14` ARM64 GitHub runner (CI run 41182691996: 10/10 tests passed).

## 5. What is not verified

- macOS x64 — no local or CI hardware exercised yet (macOS ARM64 verified).
- Linux with `slirp4netns` present — local host lacks slirp4netns (CI passes).
- Linux `Lxc` backend — not exercised.
- Persistent multi-command containers — not exposed by MXC for these three
  backends (see `docs/sandbox-mxc.md` §6).

## 6. Phase 3 gate relevance

The Phase 3 gate requires zero escapes across eight platform combinations. This
document currently covers Windows 11 (MXC), Windows 10 (AppContainer), Linux x64
(Bubblewrap), and macOS ARM64 (Seatbelt) with live test evidence.
