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
| 2 | Windows 11 | ARM64 | MXC `processcontainer` | **Partly verified** | CI `extended (windows arm64)` on `windows-11-arm`, run 50831855730: live sandbox suite 11/11. The AppContainer tests failed there as they did on the x64 runner: the runner's `TEMP` is an 8.3 short path (`C:\Users\RUNNER~1`), which PowerShell inside an AppContainer cannot expand. Reproduced locally and fixed on 21 December 2026 (see Findings); not yet re-run on this runner |
| 3 | Windows 10 (22H2, build < 22000) | x64 | `AppContainerBackend` (`ram-appcontainer-helper`) | **Library only** | The backend passes `tests/appcontainer.rs` (11/11), but the engine does not run commands in it: on Windows 10 they are not sandboxed |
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
- **Windows 10 ARM64 (cell 4):** still unverified. GitHub has no Windows 10 ARM64 runner and there
  is no hardware. The AppContainer backend has no architecture-specific code, but nothing has run
  it there.
- **Linux ARM64 network allow (cell 6):** the one failing check is an *allowed* request through
  slirp4netns on `ubuntu-24.04-arm`, which times out. A denied request fails closed as it should.
  The cause is not found yet: candidates are slirp4netns on the arm64 image and the AppArmor
  user-namespace limit (below), which the job lifts with a sysctl. Until it passes, allowed
  network inside the Linux ARM64 sandbox is not claimed.
- **Ubuntu 24.04 and later (cells 5 and 6):** AppArmor's
  `kernel.apparmor_restrict_unprivileged_userns=1` (the default there) stops Bubblewrap from setting
  up its loopback, and every sandboxed command fails. The sandbox's error names this cause and the
  two fixes: an AppArmor profile for `bwrap`, or clearing that sysctl. ramharness does not change
  the user's AppArmor settings itself.
- **Fixed 21 December 2026:** the egress parallel flake
  (`absolute_form_requests_are_forwarded_as_origin_form`) and the window-station test flake (see
  Findings).
- Verify `a_denied_write_returns_a_structured_violation` on the Windows 11 dev host.

## Findings from the extended matrix (21 December 2026)

- **Ubuntu 24.04 limits user namespaces.** With `kernel.apparmor_restrict_unprivileged_userns=1`
  (the arm64 runner's default), Bubblewrap cannot set up its loopback (`RTM_NEWADDR: Operation not
  permitted`) and every sandboxed command fails. Users on Ubuntu 24.04+ may need an AppArmor
  profile for `bwrap` or that sysctl cleared; the sandbox's error names this cause.
- **Only the system's folders are readable.** On Intel Macs a Homebrew program in `/usr/local`
  (and on Linux a PowerShell in `/opt/microsoft`) is on PATH but cannot load inside the sandbox.
  This is by design (`/usr/local` is user-managed); use the system copy, or add the folder with
  `--add-dir`. *Changed 21 December 2026:* when a Homebrew `bin` is exposed as a toolchain folder,
  its `Cellar`, `opt` and `lib` are exposed read-only too, because Homebrew's own programs load
  their libraries from there. `macos-15`'s Homebrew git stopped at `libpcre2-8.0.dylib`, which
  failed three `git_sandbox` tests. With its libraries loaded, that git then stopped at
  `/opt/homebrew/etc/gitconfig` ("Operation not permitted": git ignores a missing system config
  but not an unreadable one), so that one file is readable too, not the rest of `<prefix>/etc`.

## Findings, 21 December 2026 (CI fixes)

- **Windows runners and 8.3 paths.** GitHub's Windows runners set `TEMP` to
  `C:\Users\RUNNER~1\...`. Inside an AppContainer, PowerShell cannot expand that short name: it
  would have to list folders the container may not read. Every test that wrote under such a path
  failed with "Access to the path ... is denied". Reproduced locally with `TMP` set to a short
  name. The backend now starts the process in the long form of its folder. The tests use long
  workspace paths, as the engine does (`workspace_policy` canonicalizes). A user whose `%TEMP%` is
  a short path (a long or spaced user name) would have hit the same failure with a workspace there.
- **Denials from wrapped PowerShell errors.** PowerShell wraps an error at the console width, so
  "is denied" can sit on a line without the command, and the quoted path can be split. The denial
  was then classified `other` with no path. A denial is now read with the line before it and
  classified by its whole error record. The record's `+ CategoryInfo` line no longer counts as a
  second denial.
- **Egress flake.** Under load, a forwarded plain-HTTP answer sometimes ended in a reset instead of
  a clean close on Windows, and the client lost it (os error 10054, with the whole answer already
  received). The forward path now ends with the same graceful close (`linger`) that the proxy's own
  answers use. Before: about 2 in 100 runs failed under four parallel copies of the suite. After:
  0 in 200.
- **Window station flake.** Granting and revoking a profile's entry on the window station and
  desktop is a read-modify-write of one shared list. Two at once (parallel sandboxed commands, or
  parallel tests) could write back an entry the other had just removed. These changes are now
  serialized in the process. Two engines changing the list at the same moment can still race.
- **Recovery on Linux.** `SIGKILL` is delivered asynchronously, so right after a reap the killed
  process could still exist (dying, or a zombie until init collected it). The recovery test then
  saw an "orphan" (2 of 50 trials on `ubuntu-latest`). A zombie now counts as gone on Linux, and
  `reap` waits up to 2 s for the kill to land. Verified only by the next Linux CI run; there is no
  Linux build host here.
- **Timing tests under load.** Two pre-started process tests measured "counted from the send, not
  the start" with 200–400 ms margins, which a loaded machine can use up. The margins are now 1.5 s,
  with the same meaning. 0 failures in 60 runs under four parallel copies of the suite.
- **Windows PowerShell's module path.** With the short-path fix in, the runner tests still failed:
  `Set-Content` "is not recognized", or the command timed out. A diagnostic run on a runner
  (Windows Server 2025) showed why. With no `PSModulePath` in its environment, Windows PowerShell
  takes the machine's list from the registry, and the runner's list starts with
  `C:\Modules\az_15.6.1`, which an AppContainer cannot read. Command discovery then gives up
  after about 20 s, so no cmdlet outside the core loads; `Import-Module` by path still works and
  PowerShell 7 is not affected. The sandbox now sets `PSModulePath` to the system's own module
  folders (`System32\WindowsPowerShell\v1.0\Modules` and `Program Files\WindowsPowerShell\Modules`).
  Any machine with an unreadable folder in its module path would have failed the same way.
- **PowerShell's location under a sandbox (fixed 22 December 2026).** PowerShell reads the folders
  above a path before it goes there, and a sandbox that shows only the workspace refuses that. It
  then started at `C:\` without a word, so every relative path in a command missed: Windows
  PowerShell 5.1 in the AppContainer fallback, and PowerShell 7 in MXC on build 26100. The shell
  now opens a drive, `work:`, at the topmost folder it may read and starts there
  (`POWERSHELL_LOCATION` in `ram-tools/src/shell.rs`). Programs get the real path, and `cd` to a
  full path works. No permission on the parent folders is needed. `Get-Location` shows `work:\...`
  in that case.
- **One failure hid the next.** `cargo test` stops at the first failing test binary, so on Linux
  the recovery failure hid three ram-tools tests that assumed Windows (a backslash path, `cmd.exe`,
  and an edit through a symlink that skipped the resolve step the tool does). They are fixed, and
  CI's big test steps now pass `--no-fail-fast`.
- **MXC on Windows build 26100 (GitHub's Windows Server 2025 runners).** With `--no-fail-fast`
  the runner showed MXC failures that earlier failures had hidden. This machine (build 26300)
  passes all of them. On 26100:
  - Denial capture needs MXC's guarded fallback: a Microsoft-signed `plm.exe` in a folder ordinary
    users cannot change. A test build cannot provide that, so MXC refuses a run that asks for
    capture. Host-loopback ingress (an allowed network reaching the host's own loopback) is
    "not supported by this version of Windows". MXC fails closed in both cases, which is right;
    the tests now skip with the reason printed. Capture is opt-in, so ordinary commands are not
    affected.
  - **git inside MXC does not work there.** It stops with `could not open '/dev/null'`: Windows
    resets the null device at every boot to a state these builds do not open to sandboxed
    programs, and only an administrator can change it. ramharness now says so in the command's
    output and in `ramharness doctor` (`sandbox.warnings`), and the three `git_sandbox` tests
    skip with that reason. Build 26300 opens the device.
  - **State file error, fixed.** "Failed to apply DACL ACEs: state file I/O error" (os error 2 or
    80) came from two commands starting in the same clock tick: MXC names its state file from the
    process id and the time, so both used one file. ramharness now starts them one after another.
  - Windows PowerShell 5.1 started by `cmd` is refused ("Access is denied."). Not investigated.
- **Windows ARM64 is now measured.** The `windows-11-arm` runner (build 26200) passes the MXC
  suite except an allowed network: the request to the host is cut off (`curl: (56) Recv failure:
  Connection was aborted`). Like the Linux ARM64 timeout, unexplained. Windows 10 ARM64 is still
  unverified.
- **macOS test assumptions.** A policy test compared `/var/...` with the canonical
  `/private/var/...` root; it now uses the canonical path, as the engine does. A scheduler
  ordering test used 10 ms steps, within a busy runner's jitter; now 40 ms.
