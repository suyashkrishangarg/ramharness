---
title: "MXC Windows shell: pwsh works, Git Bash cannot start"
author: Suyashkrishangarg
date: 2026-10-25
branch: main
id: l-402b6499
scope: repo
status: active
src: agent
---

C1.4 Windows shell facts, learned by probing MXC directly.

Git Bash cannot run inside an MXC Windows ProcessContainer on this host. MSYS2
calls NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0S5-<key>) in
winsup/cygwin/shared.cc; the container's object namespace denies it with
STATUS_ACCESS_DENIED (0xC0000022), and bash exits with STATUS_DLL_INIT_FAILED
(-1073741502) before running a command. Reproduced with ui.disable=false, with
processContainer.leastPrivilege=true (legacy AppContainer tier), and with the
whole Git installation as a read-only root. msys2-runtime master still uses
BaseNamedObjects unconditionally, so upgrading Git does not fix it. The engine
therefore treats pwsh as the Windows acceptance shell and maps the MSYS2
signature in ram-tools/src/dispatch.rs to a model-visible backend failure whose
remedy names pwsh. Do not fix this by silently running bash scripts under
PowerShell: the languages differ.

MXC's default ui.disable=true is fatal to PowerShell 5.1, Node and where.exe:
they exit with STATUS_DLL_INIT_FAILED (0xC0000142) with empty stderr. Setting
ui.disable=false (clipboard none, input injection false) makes all three run.
cmd.exe and Python 3.14 run either way. ram-sandbox/src/mxc.rs owns this policy.

Two more constraints that cost time: MXC refuses to build a security
environment when a denied path does not exist or sits outside every granted
root, so denied_paths_for_mxc filters to existing in-root paths and the
in-process ProtectedPaths check stays authoritative; and MXC needs
<workspace>/localappdata to exist or it fails with
CreateProcessSecurityEnvironment 0x80070003.

The dispatch barrier is deliberate: prepare() returns a ToolPlan and execute()
accepts only a plan, so a caller cannot reach a spawn without a plan it could
have logged. Logging tool.started is the caller's job (C1.5 actor); do not add a
public raw-call spawn path to make a test simpler.
