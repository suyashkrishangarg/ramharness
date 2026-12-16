# Evolve report

Target: `raminfer:Qwen3.5-2B-Q8_0`. Proposer: `nim:qwen/qwen4-35b-a3b`. Rounds per task: 1.

Training tasks: 0001, 0006, 0010, 0020, 0028, 0036. Held-out tasks: 0002, 0007, 0015, 0039.

| Candidate | Parent | Training | Held-out | Decision |
| --- | --- | --- | --- | --- |
| c0 | - | 2/6 · 123222 tok · 694 s | 0/4 · 31168 tok · 469 s | baseline |
| c1 | c0 | 2/6 · 113275 tok · 603 s | - | rejected: training 2/6 does not beat 2/6 |
| c2 | c0 | 1/6 · 83802 tok · 571 s | - | rejected: training 1/6 does not beat 2/6 |
| c3 | c0 | 2/6 · 55176 tok · 763 s | 1/4 · 28471 tok · 495 s | promoted |

Best: `c3` (harness/.runs/evolve-2b\candidates/c3.json).

**c0 rationale:** starting variant

**c1 rationale:** All four failures share one cause: the model re-sent the exact same failing tool call until the step limit, and each loop stemmed from a specific misuse — pasting read-tool output (header + line numbers) into edit's old_string, using edit with empty old_string on an existing file to create a new file, malformed apply_patch markers, and a bogus relative cwd for pwsh. Added general rules: never resend an identical failing call, match file text from raw content not tool formatting, create new files with apply_patch, and never pass cwd unless needed. Tightened edit/apply_patch/pwsh descriptions with the exact pitfalls seen.

**c2 rationale:** Same failure as c0 despite c1's general rules, so this variant takes a different angle: make the tools and outputs hard to misuse instead of hoping the model follows more rules. The failure causes are: (1) the model pasted read-tool output (header line + line numbers) into edit's old_string, (2) it retried the exact same failing call 5+ times and only the harness's repeat-detector stopped it, (3) pwsh was called with cwd:'workspace' which resolved to workspace\workspace, (4) to create output files the model misused edit (empty old_string on an existing file) and wrote malformed apply_patch markers, (5) in a copy task it emptied copy.txt instead of writing the source content. Fixes: pwsh now runs in the workspace root with cwd disabled (kills the workspace\workspace loop class outright); edit's description forbids using tool-formatted output as old_string and states new files must be created via apply_patch Add File; apply_patch gets a full worked example with the three markers so the 'unknown patch marker' errors cannot recur; a rule tells the model to write output files via apply_patch and copy files via Copy-Item -Raw; a rule says never resend a call that failed the same way twice, change the approach instead; and clear_tool_outputs_at is raised to 0.9 so read-tool formatting stays in context, making it easier for the model to copy raw file text instead of formatted output.

**c3 rationale:** Every failure is the same pattern: for simple file tasks the model tried to transform or create files by hand with edit (pasting read-tool display formatting into old_string, empty old_string on an existing file, emptying a file instead of copying it) or looped an identical failing pwsh call with a bogus cwd until steps/time ran out. History shows steering new files to apply_patch (c1, c2) did not help or regressed, so this variant instead routes file operations to pwsh, which the model already writes correctly: one Get-Content | ... | Set-Content pipeline for transforms, Copy-Item for copies, Set-Content for new files; plus the cwd fix, a no-identical-retry rule, a read description stating its numbering is display-only, and tighter edit/pwsh descriptions. No context-management changes.
