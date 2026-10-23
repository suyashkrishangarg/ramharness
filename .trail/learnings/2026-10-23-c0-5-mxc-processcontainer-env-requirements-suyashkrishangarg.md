---
title: "C0.5 MXC ProcessContainer: env requirements, capture cost, denial matching"
author: Suyashkrishangarg
date: 2026-10-23
branch: main
cost: { minutes: 90 }
id: l-36c8bfd3
scope: repo
status: active
src: agent
touches:
  - Memory.md
  - PROGRESS.md
---

MXC ProcessContainer works on this Windows 11 host from a normal (medium-integrity) shell with zero setup: no elevation, ACL edits, sandbox user or provisioning. `platform_support()` reports `processcontainer`, `available_backends()` reports tier `base-container` with `captureDenials`, `filesystemDeniedPaths`, `filesystemEnumeratePaths`, `ingressHostLoopbackAllow` and `identitylessLoopbackProxy`. `cmd.exe /d /c echo hello` under deny-all network costs ~40-60 ms, so ProcessContainer is cheap enough to be the default command path.

The SDK validates a verbatim environment block (`process.inheritDefaultEnv = false`) even though it never reads those values: a Windows process container refuses to launch without `SystemDrive` and `LOCALAPPDATA` present. The first probe run failed all four steps with `policy_validation` on exactly those two names. Add them explicitly (point `LOCALAPPDATA` inside the writable root) instead of switching to an inherited profile, which would leak the user environment into the sandbox.

`captureDenials` with `mode: Block` costs ~1.35 s per invocation because it starts and decodes a learning-mode ETW trace; the same step without capture is ~50 ms. Enable it only on steps that expect a denial, never on the default tool path. The resulting document also records unrelated denials (registry Console read, UI `ConvertToGui`, ancestor directory reads such as `C:\` and `C:\Users\`), so a test must match the exact canonical target path plus `accessType: "write"` rather than merely asserting the document is non-empty.

Version skew to remember: the fork's `codex-mxc-sandbox` pins the MXC git revision `b21120168d70befe12356411423266bfef168446` (crate 1.0.0), while the C0.5 probe builds against published `mxc-sdk 1.0.1`; `mxc-sdk`'s default features download no NanVix binaries. The C1 sandbox seam must re-run these checks against whatever version the engine links.
