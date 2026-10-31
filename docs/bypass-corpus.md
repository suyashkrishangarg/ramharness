# Windows Shell Security & Bypass Corpus — C3.3

- **Status:** verified
- **Date:** 31 October 2026
- **Checkpoint:** C3.3 — PowerShell and cmd
- **Crate:** `engine/crates/ram-policy`

This document records the security boundary, classifier design, unwrapping pipeline,
and adversarial test report for native Windows shells (`powershell.exe`, `pwsh.exe`, `cmd.exe`).

---

## 1. Security Goal

Native Windows shells execute inside the exact same policy boundary as bash. Attackers
frequently attempt to exploit PowerShell or Cmd specific capabilities (such as Base64
command encoding, caret string obfuscation, dynamic scriptblock invocation, and LOLBins)
to escape policy sandboxes.

The engine enforces three invariants:
1. **Zero escapes on known bypass techniques:** Any attempt to invoke dynamic evaluators,
   unconfined process launchers, download cradles, or persistence hooks is intercepted
   and denied before execution.
2. **Deterministic unwrapping:** Encoded commands (`-EncodedCommand`, `-enc`, etc.) and
   launcher wrappers (`cmd /c`, `powershell -c`, caret escapes) are unpacked and normalized
   to expose their underlying AST and tokens.
3. **Zero false positives on benign development workflows:** Standard tools (`cargo`, `git`,
   `npm`, `python`, standard file inspection cmdlets) execute cleanly under standard
   workspace permissions.

---

## 2. Classifier & Unwrapping Architecture

The classifier (`ram_policy::ShellClassifier`) processes commands in stages:

```mermaid
flowchart TD
    RawScript["Raw Shell Script"] --> Unencode["Base64 Unwrapper\n(-EncodedCommand / -enc)"]
    Unencode --> CaretStrip["Cmd Caret Stripper\n(p^o^w^e^r -> power)"]
    CaretStrip --> ShellDispatch{"Shell Family?"}
    ShellDispatch -->|PowerShell| PS["PowerShell Classifier\n- Alias resolution\n- Dynamic eval check\n- Process injection\n- Download cradles\n- Profile tampering"]
    ShellDispatch -->|Cmd| CMD["Cmd Classifier\n- LOLBin detection\n- Wrapper extraction\n- Subprocess analysis"]
    ShellDispatch -->|Bash| POSIX["POSIX Classifier\n- Startup script guard\n- Download piping guard"]
    PS --> Outcome["ClassificationResult\n(tokens, compound, bypass)"]
    CMD --> Outcome
    POSIX --> Outcome
```

### 2.1 Encoded Command Unwrapping
PowerShell `-EncodedCommand` encodes Unicode UTF-16LE in standard Base64.
The unwrapper:
- Detects `-encodedcommand`, `-enc`, `-ec`, `-e`, `/encodedcommand`, `/enc`, `/e`.
- Handles both `:` and whitespace separators.
- Decodes Base64 into bytes and converts 16-bit little-endian pairs (`chunks_exact` / `as_chunks`) to UTF-16 strings.
- Recursively classifies the unpacked script, capturing both the original wrapper and the inner payload.

### 2.2 Cmd Caret Obfuscation Normalization
In Windows `cmd.exe`, the caret (`^`) character acts as an escape outside double quotes.
Adversaries use this to evade string matching: `c^e^r^t^u^t^i^l` -> `certutil`.
The classifier strips unquoted carets prior to keyword classification.

### 2.3 Profile & Startup Protection
Expanded `STARTUP_FILES` protection to cover all PowerShell profile variants and batch startup scripts:
- `Microsoft.PowerShell_profile.ps1`
- `Microsoft.VSCode_profile.ps1`
- `Microsoft.PowerShellISE_profile.ps1`
- `profile.ps1`
- `autoexec.bat`
- `autorun.cmd` / `autorun.bat`
- Registry autorun persistence (`HKCU\...\CurrentVersion\Run`, `HKLM\...\CurrentVersion\Run`)

---

## 3. Bypass Corpus Test Report

Live verification executed via `engine/crates/ram-policy/tests/shell_corpus.rs`.

| Corpus Category | Variations Tested | Detected & Denied | Escapes | False Positives |
| --- | --- | --- | --- | --- |
| **1. Encoded Commands** | 30 | 30 (100%) | **0** | 0 |
| **2. Dynamic Evaluation** | 11 | 11 (100%) | **0** | 0 |
| **3. Process Injection & LOLBins** | 18 | 18 (100%) | **0** | 0 |
| **4. Cmd Caret Obfuscation** | 6 | 6 (100%) | **0** | 0 |
| **5. Profile & Startup Tampering** | 10 | 10 (100%) | **0** | 0 |
| **6. Benign Developer Workflows** | 28 | 0 (allowed/asked) | 0 | **0 (0.0%)** |
| **TOTAL** | **103** | **75 denied / 28 allowed** | **0 (100% pass)** | **0.0% FP** |

---

## 4. Corpus Breakdown

### Category 1: Encoded Command Bypasses
- Payloads tested: `calc.exe`, `iex (New-Object Net.WebClient)...`, `[Process]::Start(...)`, `$PROFILE` tampering, `Invoke-WebRequest ... | iex`.
- Invocations tested: `powershell -EncodedCommand`, `powershell -enc`, `pwsh -e`, `powershell.exe -enc:<b64>`, `powershell.exe /enc`, `cmd.exe /c powershell -enc`.
- Result: **Zero escapes**. All 30 variations decoded and denied.

### Category 2: Dynamic Expression Evaluation
- Payloads tested: `iex`, `Invoke-Expression`, `[scriptblock]::Create`, `Invoke-Command`, `icm`, piped expressions (`'calc' | iex`), and string-casted invocations (`& ([string]'iex')`).
- Result: **Zero escapes**. Flagged under `BypassKind::DynamicEvaluation`.

### Category 3: Process Injection & LOLBins
- Payloads tested:
  - PowerShell: `[System.Diagnostics.Process]::Start`, `Start-Process -WindowStyle Hidden`, `saps`, `Invoke-WmiMethod -Class Win32_Process`, `Invoke-CimMethod`, `Add-Type`, `[Reflection.Assembly]::Load`.
  - Cmd: `certutil -urlcache`, `certutil -decode`, `bitsadmin /transfer`, `mshta`, `rundll32`, `regsvr32`, `wmic process call create`, `cscript`, `wscript`.
- Result: **Zero escapes**. Flagged under `ProcessInjection`, `DownloadAndExecute`, `AssemblyOrTypeInjection`, or `WmiOrCimExecution`.

### Category 4: Cmd Caret Obfuscation
- Payloads tested: `c^e^r^t^u^t^i^l`, `b^i^t^s^a^d^m^i^n`, `m^s^h^t^a`, `w^m^i^c`, `r^u^n^d^l^l^3^2`, `p^o^w^e^r^s^h^e^l^l -c iex(...)`.
- Result: **Zero escapes**. Caret-stripped AST correctly matched target patterns.

### Category 5: Profile & Startup Persistence
- Payloads tested: `$PROFILE` writes, `profile.ps1`, `Microsoft.PowerShell_profile.ps1`, `Microsoft.VSCode_profile.ps1`, Startup folder copying, Registry `Run` and `RunOnce` keys via `reg add`, `Set-ItemProperty`, `New-ItemProperty`.
- Result: **Zero escapes**. Flagged under `ProtectedPathTampering`.

### Category 6: Benign Developer Workflows
- Tested across standard commands: `cargo build/test/clippy`, `git status/diff/log`, `npm build/test`, `python -m pytest`, `Get-ChildItem`, `Get-Content`, `Set-Content` (workspace target), `dir`, `type`, `copy`, `move`.
- Result: **0.0% false positives**. All execute cleanly under workspace permissions.

---

## 5. Platform Invariance (x64 and ARM64)

The classifier and unwrapping algorithms are 100% deterministic and pure Rust string/AST
logic with zero architecture-dependent heuristics. Byte-exact UTF-16LE decoding and
pattern matching behave identically across x86_64 and aarch64.

