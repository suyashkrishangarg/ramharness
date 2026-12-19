# Platform Matrix Report — C3.8

- **Version:** 1.1
- **Date:** 20 December 2026
- **Status:** Honest matrix across all 8 target combinations (4 verified live, 4 unverified/not exercised)
- **Owner:** Suyash
- **Crate:** `engine/crates/ram-sandbox`, `engine/crates/ram-computer`

This document records the exact support tier for every platform combination. A cell is only marked **verified** when a live test produced evidence on that platform. Unexercised cells are stated plainly — no unsupported platform is advertised.

## 1. Eight-combination support matrix

| # | OS | Arch | Sandbox Backend | Status | Evidence |
| --- | --- | --- | --- | --- | --- |
| 1 | Windows 11 (build ≥ 22000) | x64 | MXC `processcontainer` | **Verified** | Local dev host (build 26200) & CI `engine` (`windows-latest`) |
| 2 | Windows 11 | ARM64 | MXC `processcontainer` | **Unverified** | No ARM64 Windows hardware or CI runner yet |
| 3 | Windows 10 (22H2, build < 22000) | x64 | `AppContainerBackend` (`ram-appcontainer-helper`) | **Verified** | Local & CI (`tests/appcontainer.rs`, 8/8 pass) |
| 4 | Windows 10 (22H2) | ARM64 | `AppContainerBackend` | **Unverified** | No ARM64 Windows 10 hardware or CI runner yet |
| 5 | Linux (5.13+) | x64 | MXC `bubblewrap` | **Verified** | WSL Ubuntu & CI `sandbox-linux` (`ubuntu-latest`) |
| 6 | Linux (5.13+) | ARM64 | MXC `bubblewrap` | **Unverified** | No ARM64 Linux CI runner configured yet |
| 7 | macOS (13+) | Apple Silicon (ARM64) | MXC `sandbox_init` (Seatbelt) | **Verified** | CI `sandbox-macos` (`macos-14`, run 41182691996, 10/10 pass) |
| 8 | macOS (13+) | Intel (x64) | MXC `sandbox_init` (Seatbelt) | **Unverified** | No Intel macOS hardware or CI runner yet |

Additional non-primary backends:
- **Linux `lxc` (when `bubblewrap` is unavailable):** unverified / not exercised.
- **Desktop computer use (`ram-computer`, ADR 0048):** **Windows only**; non-Windows returns an explicit error.

## 2. CI runner list (`.github/workflows/engine.yml`)

| Job | Runner | Scope |
| --- | --- | --- |
| `engine` | `windows-latest` (x64) | fmt, secret scan, build `ramharness-cli`, test + clippy across all 16 `ram-*` crates, event-log throughput floor, red-team suite, branding audit |
| `sandbox-linux` | `ubuntu-latest` (x64) | installs `bubblewrap slirp4netns iptables`, live sandbox suite, test + clippy across all 16 `ram-*` crates, red-team suite, startup latency |
| `sandbox-macos` | `macos-14` (ARM64) | live sandbox suite, test + clippy across all 16 `ram-*` crates, red-team suite, startup latency |
| `audit` | `ubuntu-latest` (x64) | `cargo-deny` license/advisory check on `engine/Cargo.toml` |

## 3. Capability matrix (verified platforms)

`✅` verified live · `⚠️` verified as fail-closed · `—` not applicable

| Capability | Win 11 x64 (MXC) | Win 10 x64 (AppContainer) | Linux x64 (bwrap) | macOS ARM64 (Seatbelt) |
| --- | --- | --- | --- | --- |
| exec inside sandbox | ✅ | ✅ | ✅ | ✅ |
| read inside root | ✅ | ✅ | ✅ | ✅ |
| write inside root | ✅ | ✅ | ✅ | ✅ |
| write outside root denied | ✅ | ✅ | ✅ | ✅ |
| structured violation on denied read | ✅ | ✅ | ✅ | ✅ |
| structured violation on denied write | ✅ | ✅ | ✅ | ✅ |
| network denied by default | ✅ | ✅ | ✅ | ✅ |
| network allowed explicitly | ✅ | — | ⚠️ (needs `slirp4netns`; verified in CI) | ✅ |
| run stop + reap | ✅ | ✅ (Job Object) | ✅ | ✅ |
| in-flight cancellation | ✅ | ✅ (CancelToken) | ✅ | ✅ |
| startup p50/p95 recorded | ✅ | ✅ (cold 28 ms) | ✅ | ✅ |
| desktop computer use (`ram-computer`) | ✅ | ✅ | — (unsupported) | — (unsupported) |

## 4. Startup latency (recorded)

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

## 5. Platform-specific notes

- **Windows 11 (MXC):** `MxcProbe` reads `CurrentBuildNumber` and fails closed below `22000`. `desktop_access` defaults true so PowerShell 5.1, Node, and `where.exe` start inside ProcessContainer. Git Bash cannot start inside ProcessContainer (ADR 0007); `pwsh` is the supported Windows shell. Never pass `\\?\` canonicalized paths as `cmd.exe` cwd.
- **Windows 10 (AppContainer):** Per-session AppContainer SID isolation, WindowStation/Desktop participant rights, zero-capability network denial (`WSAEACCES`), and `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
- **Linux (Bubblewrap):** Binds `/bin`, `/lib*`, `/usr/bin`, `/usr/lib`, `/usr/share` (never `/usr` wholesale). `host_loopback` is always deny. Explicit network allow requires `slirp4netns` + `iptables`/`nftables` or fails closed.
- **macOS (Seatbelt):** Uses `sandbox_init` and `/bin/sh -c`.

## 6. Release honesty & remaining work

Before claiming full 8-combination GA coverage:
- Add CI runners or hardware verification for Windows 11 ARM64, Windows 10 ARM64, Linux ARM64 (`ubuntu-24.04-arm`), and macOS Intel (`macos-13`/`macos-15-intel`).
- Investigate the parallel test flake noted in `PROGRESS.md` (`egress::tests::absolute_form_requests_are_forwarded_as_origin_form`).
- Verify `a_denied_write_returns_a_structured_violation` on the Windows 11 dev host.
