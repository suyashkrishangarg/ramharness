# Platform Matrix Report — C3.8

- **Version:** 1.1
- **Date:** 20 December 2026
- **Status:** Honest matrix across all 8 target combinations (5 verified, 2 partly verified in CI, 1 without a runner; 21 December 2026)
- **Owner:** Suyash
- **Crate:** `engine/crates/ram-sandbox`, `engine/crates/ram-computer`

This document records the exact support tier for every platform combination. A cell is only marked **verified** when a live test produced evidence on that platform. Unexercised cells are stated plainly — no unsupported platform is advertised.

## 1. Eight-combination support matrix

| # | OS | Arch | Sandbox Backend | Status | Evidence |
| --- | --- | --- | --- | --- | --- |
| 1 | Windows 11 (build ≥ 22000) | x64 | MXC `processcontainer` | **Verified** | Local dev host (build 26200) & CI `engine` (`windows-latest`) |
| 2 | Windows 11 | ARM64 | MXC `processcontainer` | **Partly verified** | CI `extended (windows arm64)` on `windows-11-arm`, run 50831855730: live sandbox suite 11/11. The AppContainer tests fail there as they do on the x64 runner (the runner refuses access to its temp folder); they pass on a local Windows host |
| 3 | Windows 10 (22H2, build < 22000) | x64 | `AppContainerBackend` (`ram-appcontainer-helper`) | **Verified** | Local & CI (`tests/appcontainer.rs`, 8/8 pass) |
| 4 | Windows 10 (22H2) | ARM64 | `AppContainerBackend` | **Unverified** | No ARM64 Windows 10 hardware, and GitHub has no Windows 10 ARM64 runner |
| 5 | Linux (5.13+) | x64 | MXC `bubblewrap` | **Verified** | WSL Ubuntu & CI `sandbox-linux` (`ubuntu-latest`) |
| 6 | Linux (5.13+) | ARM64 | MXC `bubblewrap` | **Partly verified** | CI `extended (linux arm64)` on `ubuntu-24.04-arm`, run 50831855730: live sandbox suite 10/11 after lifting AppArmor's user-namespace limit; an allowed network request through slirp4netns timed out |
| 7 | macOS (13+) | Apple Silicon (ARM64) | MXC `sandbox_init` (Seatbelt) | **Verified** | CI `sandbox-macos` (`macos-14`, run 41182691996, 10/10 pass) |
| 8 | macOS (13+) | Intel (x64) | MXC `sandbox_init` (Seatbelt) | **Verified** | CI `extended (macos intel)` on `macos-15-intel`, run 50831855730: live sandbox suite 11/11, ram-sandbox, ram-policy and ram-checkpoint tests, red-team suite, startup latency |

Additional non-primary backends:
- **Linux `lxc` (when `bubblewrap` is unavailable):** unverified / not exercised.
- **Desktop computer use (`ram-computer`, ADR 0048):** **Windows only**; non-Windows returns an explicit error.

## 2. CI runner list (`.github/workflows/engine.yml`)

| Job | Runner | Scope |
| --- | --- | --- |
| `engine` | `windows-latest` (x64) | fmt, secret scan, build `ramharness-cli`, test + clippy across all 16 `ram-*` crates, event-log throughput floor, red-team suite, branding audit |
| `sandbox-linux` | `ubuntu-latest` (x64) | installs `bubblewrap slirp4netns iptables`, live sandbox suite, test + clippy across all 16 `ram-*` crates, red-team suite, startup latency |
| `sandbox-macos` | `macos-15` (ARM64; `macos-14` is no longer offered) | live sandbox suite, test + clippy across all 16 `ram-*` crates, red-team suite, startup latency |
| `audit` | `ubuntu-latest` (x64) | `cargo-deny` license/advisory check on `engine/Cargo.toml` |
| `extended-matrix` (run by hand) | `windows-11-arm`, `ubuntu-24.04-arm`, `macos-15-intel` | live sandbox suite, ram-sandbox, ram-policy and ram-checkpoint tests, red-team suite, startup latency |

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

## Findings from the extended matrix (21 December 2026)

- **Ubuntu 24.04 limits user namespaces.** With `kernel.apparmor_restrict_unprivileged_userns=1`
  (the arm64 runner's default), Bubblewrap cannot set up its loopback (`RTM_NEWADDR: Operation not
  permitted`) and every sandboxed command fails. Users on Ubuntu 24.04+ may need an AppArmor
  profile for `bwrap` or that sysctl cleared; the sandbox's error names this cause.
- **Only the system's folders are readable.** On Intel Macs a Homebrew program in `/usr/local`
  (and on Linux a PowerShell in `/opt/microsoft`) is on PATH but cannot load inside the sandbox.
  This is by design (`/usr/local` is user-managed); use the system copy, or add the folder with
  `--add-dir`.
