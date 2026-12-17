# ADR 0007 — Tools v1, the sandbox seam and the Windows shell

- **Status:** accepted, with one documented host limitation
- **Date:** 25 October 2026
- **Checkpoint:** C1.4
- **Crates:** `engine/crates/ram-sandbox`, `engine/crates/ram-tools`
- **Backend:** MXC `processcontainer` (Windows ProcessContainer)
- **Amended by:** C3.1 — see `docs/sandbox-mxc.md` and
  `docs/platform-matrix.md`. The Windows-only backend described here became
  cross-platform (`ProcessContainer` / `Bubblewrap` / `Seatbelt`), gained a
  host-build probe, a blocking pool, in-flight cancellation, an egress proxy
  and structured `SandboxViolation`s. The Git Bash limitation recorded below
  still stands.

## Context

C1.4 adds the first tools the model can call: `read`, `glob`, `grep`,
`list_dir`, `bash` and `pwsh`. The checkpoint requires that `read`, `grep` and
`bash` work through MXC, that a denial is model-visible with a remedy, that
protected paths are denied, and that no tool path bypasses policy.

Three constraints shape the design:

1. **No tool may reach the filesystem or a process without policy.** A file
   tool that reads a path directly, or a shell that assembles a command string
   and hands it to an opaque runner, is a bypass waiting to happen.
2. **The pre-spawn barrier must be structural.** The event log's write-ahead
   rule says `tool.started` is durable before a process exists. If the code
   that logs and the code that spawns can be called independently, the rule is
   a convention rather than a guarantee.
3. **MXC is the primary sandbox.** The engine must use the same policy object
   for file tools and for the shell, so a path denied to `read` is denied to
   the container and vice versa.

The Windows host also surfaced a hard limitation in MXC's ProcessContainer
backend: MSYS2/Cygwin cannot create its shared-memory directory under
`\BaseNamedObjects`, because the container partitions the object namespace.
Git Bash therefore exits before running a command. This ADR records the
limitation and the chosen response rather than hiding it behind a fallback that
would change the meaning of the `bash` tool.

## Decision

### Two crates, one dependency direction

`ram-sandbox` owns policy, the backend seam and command execution.
`ram-tools` owns tool semantics and the dispatch pipeline and depends on
`ram-sandbox`. Neither crate depends on a fork crate. The fork may depend on
`ram-*` through the existing seam, never the reverse; the dependency-fence test
keeps every `ram-*` crate except `ramharness-cli` fork-free.

This split keeps the sandbox usable without the tool layer (the CLI can probe
or run a command without a dispatcher) and keeps tool parsing out of the
security boundary.

### Policy is data

`SandboxPolicy` carries:

- `writable_roots` and `readonly_roots` (absolute, normalized);
- `denied_paths` (protected paths and secrets);
- `network` (`Deny` by default);
- a verbatim `environment` block;
- `allow_unconfined` (only `LocalBackend` reads it);
- `capture_denials` (opt-in; see below).

`SandboxPolicy::validate` rejects relative roots and any root containing `..`.
`path_is_within` returns false for a candidate with a `ParentDir` component, so
a lexical `..` never resolves into a granted root. The policy is immutable
after the dispatcher is built; `workspace_policy` is the one place that adds
the read-only roots and environment entries a shell needs.

`LocalBackend` refuses to execute unless `allow_unconfined` is set. That makes
"the test backend accidentally ran unsandboxed" impossible to do silently.

### Exact argv, never a shell string

`CommandSpec` holds an argv vector, a working directory and a timeout.
`windows_command_line` implements the `CommandLineToArgvW` quoting rules, so a
script argument with spaces, quotes or backslashes round-trips exactly. The
engine never concatenates a command line and hopes a backend quotes it.

### The dispatch split is the pre-spawn barrier

```text
prepare:  parse -> validate -> normalize -> classify -> policy
          [caller logs and syncs tool.started]
execute:  execute -> reduce -> ToolResult
```

`ToolDispatcher::prepare` returns a `ToolPlan` whose paths are canonical, inside
the granted roots and free of protected paths. `execute` accepts only a
`ToolPlan`; there is no public method that takes a raw call and spawns. A
caller therefore cannot reach a process without a plan it could have logged
first, and the actor's durable barrier is structural.

`ToolPlan` also carries the resources and access mode the call touches
(`read`, `write`, `execute`), which the session actor will use for conflict
detection.

### Denials are model-visible

A denial is a `ToolResult` with `ok = false`, a stable `denied` code and a
remedy, not an exception. The sandbox's `explain_denial` maps a denied path to
one of three concrete remedies:

- protected path: choose a different path; protected paths are never readable
  or writable by tools;
- write outside the writable roots: write inside the workspace;
- read outside the readable roots: read inside the workspace, or ask the user
  to widen the roots.

A shell that fails with captured denials renders every denial and every remedy
in the tool output, then selects the highest-severity one for the failure
message (write > execute > read). A refused write explains a failed command
better than a speculative read probe the shell made while starting.

### Protected paths are checked twice

The dispatcher checks `ProtectedPaths` in-process for every file tool and for
the shell's working directory. MXC also receives the same set as
`denied_paths`, but only for paths that exist and sit inside a granted root:
MXC refuses to build a security environment for a denied path that does not
exist or lies outside every root. The in-process check remains authoritative
for file tools, so filtering the MXC list never widens what a tool can read.

### MXC request construction

- Filesystem roots, network mode and environment are copied verbatim.
- `LOCALAPPDATA` points inside the writable root and is created before launch;
  MXC refuses to create a security environment when it does not exist.
- Denial capture uses `captureDenials.mode = Block` and is opt-in because it
  costs about 1.35 s per run on this host (ETW). Normal sessions do not pay it.
- UI isolation is disabled (`ui.disable = false`) with no clipboard and no
  input injection. MXC's default `ui.disable = true` is fatal to PowerShell
  5.1, Node and `where.exe`: they exit with `STATUS_DLL_INIT_FAILED`
  (`0xC0000142`) before running. The remaining UI settings stay closed.

### Windows shell strategy: `pwsh` works, `bash` reports the limitation

PowerShell 5.1 and PowerShell 7 run through MXC and are the Windows acceptance
shell (`pwsh`). Git Bash does not: MSYS2 calls
`NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0S5-…)`, the container denies
it with `STATUS_ACCESS_DENIED` (`0xC0000022`), and the process exits with
`STATUS_DLL_INIT_FAILED` (`-1073741502`). The failure reproduces with
`ui.disable = false`, with `leastPrivilege: true` (the legacy AppContainer
tier), and with the whole Git installation as a read-only root.

The `bash` tool still attempts Git Bash through MXC. When the signature above
appears, the dispatcher returns a `backend` failure whose remedy tells the
model to use `pwsh` and translate the script, or to use the file tools that
need no shell. The failure is model-visible, actionable and does not pretend a
different shell ran the command.

This is a documented deviation from the literal C1.4 acceptance line
"read/grep/bash work through MXC". `read` and `grep` work; the `bash` tool is
implemented and dispatched through MXC; the host cannot start MSYS2 inside the
container. Revisit when MXC grants MSYS2 a usable object namespace, or when the
engine ships a non-MSYS2 bash on Windows.

### What C1.4 deliberately leaves out

- Process-group kill and orphan reaping: C1.6, which owns cancellation of OS
  processes. C1.4 runs each command with a timeout and returns partial output.
- Secret redaction in tool output: C2.
- PTY-backed persistent shells, background jobs and shell sessions: the
  functional baseline describes them, but the Tier 0 checkpoint only requires
  one-shot commands. The `ShellRequest` seam is where a session will attach.
- Windows 10 AppContainer fallback, macOS Seatbelt and Linux Bubblewrap:
  `LocalBackend` is the test backend; the other production backends are
  post-GA platform work.

## Consequences

Positive:

- One policy object governs file tools and the container, so "no tool path
  bypasses policy" is checkable by construction and by test.
- The `prepare`/`execute` split makes the durable pre-spawn barrier a type
  boundary, not a code-review rule.
- Denials reach the model as a message and a remedy, which is what stops a
  retry loop or a false "I cannot do this" report.
- Exact argv removes a whole class of quoting bugs and shell-injection paths.
- The Windows limitation is explicit, tested and mapped to a remedy instead of
  producing an opaque exit code.

Negative:

- `SandboxPolicy` is Windows-shaped at the edges (`SystemDrive`,
  `LOCALAPPDATA`, `windows_process_container`). The non-Windows constructor
  exists but is only exercised by `LocalBackend` today.
- Denial capture is expensive; tests that need it are slower, and normal runs
  cannot explain a silent container refusal from denials alone.
- The `bash` tool is not usable on this host. Agents must prefer `pwsh` on
  Windows, which is a real behavioral difference from the baseline.
- The dispatcher is synchronous. Long commands block the calling thread until
  the timeout; the actor will run it on a blocking task in C1.5.
- Tool output is capped by bytes, not tokens; token-aware reduction is C2.

## Alternatives considered

- **Put tools and sandbox in one crate.** Rejected: the sandbox is a security
  boundary and should be testable and reviewable without tool parsing; the
  dependency direction also keeps the fork-free fence simple.
- **Accept a shell string and let MXC quote it.** Rejected: quoting is
  platform-specific and a shell string invites injection; exact argv is
  simpler to test and safer.
- **Let `read`/`grep` bypass the sandbox because they are in-process.**
  Rejected: the acceptance says no tool path bypasses policy, and an in-process
  read of an out-of-root path is exactly the bypass the checkpoint forbids.
- **Fall back from `bash` to PowerShell automatically.** Rejected: bash and
  PowerShell are different languages. Silently running a script under the wrong
  interpreter produces wrong results, not a working tool.
- **Disable the `bash` tool on Windows.** Rejected: the tool exists in the
  contract and may work on another host or a future MXC; an explicit,
  model-visible limitation is more honest than a missing tool.
- **Use MXC `IsolationSession` for Git Bash.** Rejected: on this host it
  requires `network.egress.default = allow`, `network.ingress.default = allow`
  and `network.ingress.hostLoopback = allow` with no rules, which is
  incompatible with the deny-network default. It also does not solve the
  object-namespace problem.
- **Force the legacy AppContainer tier with `leastPrivilege: true`.** Rejected:
  it still denies `\BaseNamedObjects`, and it gives up the BaseContainer tier
  MXC selects by default.
- **Leave `ui.disable = true` and require cmd-only shells.** Rejected:
  PowerShell is the only usable Windows shell on this host, and `ui.disable`
  makes it exit before running.

## Addendum (17 December 2026): the sandbox profile leaves the workspace

`HOME`, `USERPROFILE`, `TEMP`, `TMP` and `TMPDIR` used to be the workspace,
and `LOCALAPPDATA` and `APPDATA` folders inside it. Every MXC container
creates `LOCALAPPDATA\Packages\sandbox.{guid}\AC\Temp` and nothing removes
it, so each `pwsh` call left one folder in the user's repository. Package
caches (`.npm`, pip, cargo) and temp files landed there too.

A session now gives its commands a profile at
`<server root>/sandbox/<workspace key>`, next to the checkpoint store:
`home`, `tmp`, `localappdata` and `appdata`, with the profile folder as a
second writable root (`ram_tools::policy::with_profile`). It is kept across
calls, so caches survive. Container leftovers older than a day and temp files
older than a week are removed when a session starts. Without a server root,
the old layout stays. Inside a Windows AppContainer, `TEMP` is the
container's own `AC\Temp`; it now sits in the profile too.

The egress proxy also closes a refused connection gracefully: it shuts its
write side and drains the client before closing. Before, a close with unread
client bytes could reset the connection on Windows, and the client saw
"connection reset" instead of the 403 and its reason. The red-team suite
failed 4 runs in 80 under parallel load before and none after.

## Addendum (17 December 2026): PowerShell reads its script from stdin

Windows PowerShell 5.1 takes about 410 ms to start, and about 570 ms inside
MXC; `cmd` takes 63 ms there. Most `pwsh` calls run for less than that.

`SandboxBackend::prestart` starts a command with stdin open and returns a
`Prestarted` process: `send` writes the input and closes stdin, and `wait`
works like `execute_cancellable`, with the timeout and the reported duration
counted from the send. MXC and `local` implement it; MXC declines when the
policy wants a pty or denial capture, and those calls keep the argv path.

Every PowerShell call now starts the shell with a fixed bootstrap
(`POWERSHELL_STDIN_BOOTSTRAP`) and sends the script on stdin. The bootstrap
reads it as UTF-8, reports a parse error, and dot-sources the script with a
trailer that exits 1 when its last statement failed. Measured on 23 scripts
against `-Command <script>`, 20 give identical exit codes, stdout and stderr.
A parse error now also shows its position and every error, and a top-level
`Write-Error` names the script block. `-Command -` was rejected: it runs
input line by line and silently dropped multi-line `if`, `try`, `foreach`
and here-string scripts. Output is UTF-8; before, PowerShell wrote the OEM
code page to the redirected stdout and non-ASCII text reached the model
garbled.

The dispatcher keeps one such shell ready at the workspace root
(`ram_tools::standby`). A call takes it, and a replacement starts on a
background thread after the call ends, while the model reads the result. A
ready shell older than 10 minutes is replaced; its sandbox timeout covers
that plus the longest call. A call in another folder, or while the ready
shell is taken, starts its own the same way. `RAMHARNESS_SHELL_STANDBY=0`
turns the ready shell off. A turn that offers `pwsh` starts the ready shell
when it begins, so its first call is warm too. Live MXC test: cold call
636 ms, warm call 46 ms. Live NIM run with three `pwsh` calls: 972, 663 and
613 ms per tool before; 92, 59 and 62 ms after.

## References

- `engine/crates/ram-sandbox/src/policy.rs`
- `engine/crates/ram-sandbox/src/backend.rs`
- `engine/crates/ram-sandbox/src/command.rs`
- `engine/crates/ram-sandbox/src/denial.rs`
- `engine/crates/ram-sandbox/src/mxc.rs`
- `engine/crates/ram-sandbox/src/egress.rs`
- `engine/crates/ram-sandbox/src/pool.rs`
- `engine/crates/ram-sandbox/tests/mxc.rs`
- `engine/crates/ram-sandbox/tests/startup.rs`
- `engine/crates/ram-tools/src/dispatch.rs`
- `engine/crates/ram-tools/src/path.rs`
- `engine/crates/ram-tools/src/policy.rs`
- `engine/crates/ram-tools/src/shell.rs`
- `engine/crates/ram-tools/tests/dispatch.rs`
- `engine/crates/ram-tools/tests/mxc.rs`
- `Phases.md` §5 (C1.4)
- `PROGRESS.md` §16
- `docs/sandbox-mxc.md` (C3.1)
- `docs/platform-matrix.md` (C3.1)

## Addendum, 18 December 2026: PowerShell's module cache stays out of the workspace

- **Found:** a live read-only run left `Microsoft/Windows/PowerShell/ModuleAnalysisCache` in the
  user's workspace.
- **How it was found:** a process watcher showed that the only PowerShell ramharness started was
  the warm standby shell. The file appeared 13 s after that shell started.
- **Cause:** inside the MXC container, `[Environment]::GetFolderPath('LocalApplicationData')` is
  empty. Windows PowerShell 5.1 builds its module analysis cache path from that folder, so the
  path became relative to the working directory, which is the workspace. Short runs never showed
  it because the cache is written after the shell has been idle for a while.
- **Fix:** the sandbox environment now sets `PSModuleAnalysisCachePath`, PowerShell's documented
  override (`ram_tools::policy::PS_CACHE_ENV`).
  - With a sandbox profile (`with_profile`), it is `<profile>/localappdata/PowerShell/ModuleAnalysisCache`.
  - Without one, it is `nul` (`/dev/null` elsewhere), which turns the file off.
- **Verified:**
  - Unit test: the profile's value sits inside the profile, and the base policy's is `nul`.
  - Live, NIM Super VL, read-only, in the same scenario: the workspace held only the model's
    file, and the cache was at `root/sandbox/ws-…/localappdata/PowerShell/ModuleAnalysisCache`.
