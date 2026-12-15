# Threat Notes: Windows 10 AppContainer Sandbox Backend

**Document:** C3.2 Security Specification & Threat Model  
**Date:** 31 October 2026  
**Crate:** `engine/crates/ram-sandbox`  
**Helper:** `ram-appcontainer-helper`  
**Target Platform:** Windows 10 22H2 (x64/ARM64) and Windows 11 fallback  

---

## 1. Executive Summary

Checkpoint C3.2 introduces the **Windows 10 AppContainer** backend for the ramharness. On Windows 10 (build < 22000), Microsoft's MXC ProcessContainer is unavailable. Rather than silently falling back to unconfined execution, ramharness provides a first-class, defense-in-depth isolation boundary utilizing the Windows AppContainer NT security model, Discretionary Access Control Lists (DACLs), and Windows Job Objects.

The base tier requires **zero administrative elevation** and runs cleanly under a standard user token.

---

## 2. Core Security Invariants

| # | Invariant | Enforcement Mechanism | Failure Mode |
|---|---|---|---|
| **I1** | **Network denied by default** | Token capability filtering (`dwCapabilityCount = 0`) | TDI/WFP/Winsock kernel drops all outbound/inbound connections (`WSAEACCES` / error 10013). |
| **I2** | **Filesystem confined to granted roots** | NTFS DACL ACEs for AppContainer SID (`S-1-15-2-...`) | Kernel filesystem driver (`FLTMGR`) denies access (`STATUS_ACCESS_DENIED`, error 5). |
| **I3** | **100% process tree containment** | Windows Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` | OS kernel reaps all direct children and descendant processes on cancellation, timeout, or crash. |
| **I4** | **No administrative privileges required** | Standard user APIs (`CreateAppContainerProfile`, `SetNamedSecurityInfoW`, `CreateJobObjectW`) | Fails closed if host security subsystem is corrupted. |
| **I5** | **No silent unconfined fallback** | `allow_unconfined` requirement in `SandboxPolicy` | Rejection via `SandboxError::UnconfinedDisabled`. Unsandboxed execution logs an immutable audit event. |

---

## 3. Architecture & Isolation Mechanisms

### 3.1 AppContainer Token & Capability Filtering

An AppContainer is an isolated execution context introduced in Windows 8 and enhanced in Windows 10. The sandboxed process executes under a restricted token marked with `SECURITY_MANDATORY_APP_CONTAINER_RID`.

- **Zero-Capability Default:** Capabilities represent rights to access system resources (e.g., `internetClient`, `privateNetworkClientServer`). By setting `dwCapabilityCount = 0` in `SECURITY_CAPABILITIES`, the Windows kernel blocks all network sockets, loopback connections, and device access.
- **Per-Session SID Isolation:** Each session derives a unique AppContainer SID (`S-1-15-2-...`) via `CreateAppContainerProfile` / `DeriveAppContainerSidFromAppContainerName`. Process isolation is cryptographically separated per session.

### 3.2 Filesystem DACL Enforcement

Standard user profiles grant access only to the user's personal SID, Administrators, and SYSTEM. They do not grant access to the AppContainer SID or `ALL APPLICATION PACKAGES`.

1. **Writable Roots:** The backend explicitly attaches an `ACCESS_ALLOWED_ACE` granting `FILE_ALL_ACCESS` with `CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE` to the session's AppContainer SID on the workspace and temporary directories.
2. **Read-Only Roots:** Explicit ACEs granting `FILE_GENERIC_READ | FILE_GENERIC_EXECUTE` are applied to explicitly permitted toolchain directories.
3. **Denied Paths:** Any path outside the granted roots (including `.ssh`, `.aws`, credential stores, host registries, and other user directories) has no ACE for the AppContainer SID. The kernel rejects any file access with `ERROR_ACCESS_DENIED`.
4. **Protected Paths Check:** ramharness's dispatcher verifies in-process that protected files (e.g., `.git/config`, `.git/hooks`) are never reachable.

### 3.3 WindowStation and Desktop Subsystem

Windows User32 and Console subsystems (`csrss.exe`, `conhost.exe`) require access to the calling process's WindowStation (`WinSta0`) and Desktop (`Default`). Without explicit grants, console processes like `powershell.exe` fail during DLL initialization with `STATUS_DLL_INIT_FAILED` (`0xC0000142`).

The backend grants the session AppContainer SID participant access to the process's WindowStation and Desktop handles using `SetSecurityInfo` under `SE_WINDOW_OBJECT`, eliminating initialization crashes without weakening filesystem or network isolation.

### 3.4 Job Object Process Supervision & Resource Limits

To guarantee that rogue or runaway commands cannot spawn detached background processes or consume unbounded resources, every AppContainer process is governed by a dedicated Windows Job Object:

- **Pre-Execution Attachment:** The process is spawned with `CREATE_SUSPENDED`. Before the primary thread is resumed, `AssignProcessToJobObject` locks the process into the Job Object.
- **Descendant Reaping:** `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION` ensure that when the job handle closes (or when `TerminateJobObject` is called), the Windows kernel terminates all active descendants atomically.
- **Resource Limits:** `AppContainerLimits` optionally enforces:
  - `active_process_limit`: Caps maximum concurrent processes (mitigating fork bombs).
  - `job_memory_limit_bytes`: Hard commit memory cap.
  - `cpu_rate_hard_cap_percent`: Kernel CPU rate throttle (1-100%).

---

## 4. Threat Matrix & Mitigations

| Threat | Risk Level | Mitigation |
|---|---|---|
| **Model writes outside workspace (e.g. `C:\Users\...\.ssh\id_rsa`)** | Critical | **Mitigated:** The AppContainer token possesses no ACE on user directories outside the granted roots; NTFS FLTMGR returns `ERROR_ACCESS_DENIED`. |
| **Model exfiltrates data via network** | Critical | **Mitigated:** Zero network capabilities in token. Kernel TDI/WFP drops all socket calls with `WSAEACCES`. |
| **Model starts background daemon (e.g. cryptominer, reverse shell)** | High | **Mitigated:** Job Object with `KILL_ON_JOB_CLOSE` terminates the process tree upon turn completion, timeout, or cancellation. |
| **Fork bomb / memory exhaustion** | Medium | **Mitigated:** Job Object limits cap concurrent active processes and total committed memory. |
| **Elevation of privilege attack** | High | **Mitigated:** The AppContainer token is low-integrity; bypasses of user tokens are rejected by kernel token integrity checks. |
| **Unsandboxed execution request** | High | **Mitigated:** Unconfined mode fails closed unless `allow_unconfined: true` is explicitly passed; an immutable audit record is logged. |

---

## 5. Verification & Test Evidence

All 8 integration tests in `crates/ram-sandbox/tests/appcontainer.rs` pass cleanly on Windows:

1. `appcontainer_backend_reports_available_on_windows` — verified SID generation and naming.
2. `appcontainer_writes_succeed_inside_granted_workspace` — verified file write in workspace.
3. `appcontainer_writes_fail_outside_granted_workspace` — verified out-of-root write rejected and structured `write` denial captured.
4. `appcontainer_network_is_denied_by_default` — verified outbound TCP connect blocked by token isolation.
5. `appcontainer_job_object_kills_descendant_on_cancel` — verified atomic kill of running processes on cancellation token trigger.
6. `appcontainer_limits_job_resources` — verified active process and memory caps.
7. `appcontainer_helper_binary_check_reports_available` — verified standalone helper CLI check.
8. `appcontainer_helper_binary_runs_command_in_workspace` — verified standalone helper CLI execution.

