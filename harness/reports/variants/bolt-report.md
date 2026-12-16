# Evolve report

Target: `nim:nvidia/nemotron-3.5-bolt-e4b`. Proposer: `nim:qwen/qwen4-35b-a3b`. Rounds per task: 1.

Training tasks: 0001, 0006, 0010, 0020, 0028, 0030, 0036, 0041. Held-out tasks: 0002, 0007, 0015, 0024, 0039, 0046, 0049.

| Candidate | Parent | Training | Held-out | Decision |
| --- | --- | --- | --- | --- |
| c0 | - | 6/8 · 99660 tok · 61 s | 7/7 · 49151 tok · 20 s | baseline |
| c1 | c0 | 8/8 · 104512 tok · 43 s | 7/7 · 88826 tok · 32 s | promoted |
| c2 | c1 | 7/8 · 80868 tok · 25 s | - | rejected: training 7/8 does not beat 8/8 |
| c3 | c1 | 8/8 · 85871 tok · 37 s | 7/7 · 83907 tok · 34 s | promoted |

Best: `c3` (harness/.runs/evolve-bolt\candidates/c3.json).

**c0 rationale:** starting variant

**c1 rationale:** Both failures came from botched file writes via pwsh: in 0036 the agent retyped header lines from memory and got the '#' prefixes wrong; in 0041 PowerShell's '|' bound only to the last string, so only one line was written, and the agent declared success without checking the file. Added three general rules: derive output files from source files instead of retyping content, mind PowerShell pipe binding when writing multiple lines, and verify written file content before claiming success. No earlier change in history tried these.

**c2 rationale:** All 8 runs passed; target is token/step cost. Waste in 0006: the agent treated the read tool's injected line numbers as file content, built regexes around them, silently got 0, then re-ran the exact same command and hit PowerShell syntax traps (piping to a cast). Waste in 0030: Out-File wrote UTF-16, which read refused as 'binary', costing a failed step plus a fallback; the agent also globbed a path the prompt already gave. New rules cover read output format, never re-running identical commands, UTF-8 writes, and skipping redundant exploration. The two rules that fixed c0's failures (derive output from source, verify writes) are kept but tightened, and the pipe-binding lesson now includes the cast-pipe error seen in 0006.

**c3 rationale:** All 8 runs passed, so the goal is token/step cost. Waste in 0006: the agent read the read-tool's injected line-number prefixes as file content, regexed around them, silently got 0, re-ran the identical wrong command, then hit the PowerShell 'expressions only as first element' trap piping into [int]. Waste in 0030: it globbed a path the prompt already gave, and Out-File wrote UTF-16 which read refused as binary, costing a failed step plus a fallback. Six new rules cover these exactly. c1's three rules (derive output from source, pipe binding, verify writes) are kept verbatim: c2 tightened them and regressed 0041, so this candidate only appends without weakening them.
