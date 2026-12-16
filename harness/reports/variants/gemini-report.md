# Evolve report

Target: `gemini:gemini-3.5-flash-lite`. Proposer: `nim:qwen/qwen4-35b-a3b`. Rounds per task: 1.

Training tasks: 0001, 0006, 0010, 0020, 0028, 0030, 0036, 0041. Held-out tasks: 0002, 0007, 0015, 0024, 0039, 0046, 0049.

| Candidate | Parent | Training | Held-out | Decision |
| --- | --- | --- | --- | --- |
| c0 | - | 7/8 · 89866 tok · 127 s | 7/7 · 88091 tok · 174 s | baseline |
| c1 | c0 | 8/8 · 90204 tok · 94 s | 7/7 · 80926 tok · 145 s | promoted |
| c2 | c1 | 8/8 · 66319 tok · 115 s | 7/7 · 70302 tok · 119 s | promoted |
| c3 | c2 | 7/8 · 52154 tok · 102 s | - | rejected: training 7/8 does not beat 8/8 |

Best: `c2` (harness/.runs/evolve-gemini\candidates/c2.json).

**c0 rationale:** starting variant

**c1 rationale:** The only training failure (0041) ended after the model merged two independent read calls into one malformed tool call (concatenated tool name and two JSON objects -> invalid_arguments) and then stopped with an empty reply. The variant adds rules to emit exactly one tool call per invocation with a single valid JSON object, to reissue a failed call as a separate well-formed call instead of ending the turn, and to prefer a single shell command for simple multi-file operations (fewer steps, no batching mistakes). Everything else stays at base since the other runs passed.

**c2 rationale:** All 8 runs passed, so the goal is cost. The expensive runs (0028, 0030, ~19k tokens each) burned steps on: exploratory directory listings when the prompt already named the file, dry-run shell probes before the real command, a pytest run in a repo with no tests, and re-reading a file right after a successful edit. The variant compresses the promoted malformed-call rules into shorter text, adds direct-start and verify-cheaply-once rules to cut those wasted steps, and records the waste as a lesson. Correctness rules from the promoted variant are preserved.

**c3 rationale:** All 8 runs pass (66k tokens), so the goal is fewer tokens without risking correctness. The remaining overhead is prompt and tool surface, not behaviour: the four rules and two lessons partly restate each other, and the background-job tools (job_output, job_stop, forget) are dead weight in tasks that finish in 2-4 foreground steps. The variant compresses the rules to three short ones, drops the lesson that only restated a rule while keeping the malformed-call failure lesson that fixed a real c0 failure, and disables the three unused tools. No correctness rule is removed; history shows these rules passed on both train and holdout.
