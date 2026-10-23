---
title: "Windows build prerequisites: Smart App Control and cargo git CLI"
author: Suyashkrishangarg
date: 2026-10-23
branch: main
id: l-f0525d2b
scope: repo
status: active
src: agent
touches:
  - scripts/cargo.ps1
  - Phases.md
---

# Windows prerequisites for building the Codex fork

Applies to `scripts/cargo.ps1` and the vendor/codex/codex-rs build used by C0.2
in Phases.md. Two Windows-only blockers cost ~15 minutes each on the first
native build. Neither comes from the Codex source, so no amount of reading the
crate explains them.

## 1. Smart App Control blocks freshly compiled build scripts

Symptom: `cargo build --package codex-cli` compiles for a while, then dies with:

    error: failed to run custom build command for `<crate>`
    Caused by: could not execute process `...\build-script-build.exe` (never executed)
    Caused by: An Application Control policy has blocked this file. (os error 4551)

The failing crate changes between runs (windows_x86_64_msvc, then
codex-build-info), so it looks transient or like a cache bug. It is not.
CodeIntegrity/Operational logs the cause:

    Code Integrity determined that a process (...\cargo.exe) attempted to load
    ...\build-script-build.exe that did not meet the Enterprise signing level
    requirements ... (Policy ID:{0283ac0f-fff1-49ae-ada1-8a933130cad6})

That policy ID is Smart App Control. It blocks unsigned binaries with no cloud
reputation, and every build script Codex compiles is exactly that. Retrying
sometimes lets an individual script through, so a retry loop looks like progress,
but codex.exe itself hits the same wall.

Check with:
    (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy' -Name VerifiedAndReputablePolicyState).VerifiedAndReputablePolicyState
    1 = enforced, 0 = off

Fix (needs admin, owner approval): set VerifiedAndReputablePolicyState to 0.
Microsoft says reboot, but the policy relaxed immediately here - a freshly
compiled probe exe ran without rebooting.

Do not paper over this with a retry loop; it burns multi-minute builds and does
not fix the final binary.

## 2. Cargo git fetches need the git CLI

Without `CARGO_NET_GIT_FETCH_WITH_CLI=true`, the first fetch dies updating
https://github.com/openai-oss-forks/crossterm even though `git ls-remote` on the
same URL succeeds. libgit2 is the failing path, not the network. Export the
variable before fetch/build in this workspace.

## 3. scripts/cargo.ps1 silently drops single-dash flags

`cargo.ps1 build -p codex-cli` does not pass `-p codex-cli` to cargo: PowerShell
binds `-p` as a parameter name and drops it, so cargo receives only `build` and
builds the whole workspace. Nothing warns you.

Two symptoms that look unrelated:
- 900+ crates compile instead of codex-cli's ~300.
- The full workspace pulls codex-voice-host, which enables GStreamer on
  windows-msvc, so the build dies at `glib-sys` with "The pkg-config command
  could not be found" - a crate codex-cli never needs.

The same drop hit `cargo clean -p cached`, which is why it removed 12606 files /
5.1 GiB: it ran a full `cargo clean`.

Double-dash flags are fine (`--depth 0` passes). Always use long forms:
`cargo.ps1 build --package codex-cli`. Verify with
`cargo.ps1 tree --package codex-cli --depth 0`, which must print one package.

## 4. codex-core tests need three Windows workarounds

`cargo test --package codex-core --lib` does not go green out of the box here:

- Set `RUST_MIN_STACK=33554432`. At the default test-thread stack, two
  `agent::control::tests` cases die with `STATUS_STACK_OVERFLOW` and abort the
  whole run; at 32 MiB both pass in ~1s. The `/STACK:8388608` link arg does not
  apply to libtest threads.
- `agents_md::tests::agents_md_paths_preserve_symlinked_cwd` needs Developer Mode
  or an elevated shell (`Os { code: 1314 }`, symlink privilege).
- The two `code_mode_host::tests::grpc_stdio_*` cases need
  `target/debug/codex-code-mode-host.exe`. `--lib` never builds it, and building
  it fails at `v8 v152.2.0` because the prebuilt binding URL for that tag returns
  HTTP 404. Only `V8_FROM_SOURCE=1` would work, which is not worth it for a
  baseline. Expect exactly these 3 failures, nothing else.
