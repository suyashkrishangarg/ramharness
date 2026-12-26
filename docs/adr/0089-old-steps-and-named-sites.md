# ADR 0089: Old steps are cleared whole, and named sites need no yes

Status: accepted (26 December 2026)

## Old steps

A long task sends its whole conversation again at every step. Only old tool outputs were cleared,
and only they counted towards clearing. In a recorded run of 195 calls (13.7 million tokens, not
finished) the late calls held about 85,000 tokens each, more than half of it files and scripts the
model had written, rewritten and no longer needed. Its thinking piled up as well, because short
outputs never set the clearing off.

- What clearing would free now counts together: an old call's output, texts of over 600 characters
  in its arguments, and the thinking of its step.
- The newest 30,000 tokens of that stay (a fifth of a smaller window). Behind them, 15,000 tokens
  set the clearing off.
- A cut text keeps its first 200 characters and says how much was left out. The path stays.
- A call that repeats a cut text is refused, so a stump can never be written into a file.
- The `context.reduced` event carries `inputs: true`. Logs without it replay as they were.

## Steps

- Calls of one step that conflict run in call order. A later edit could start before a command that
  was still waiting. In the recorded run 46 of 191 steps
  were an edit followed by another edit or a run, so a rule told the model that those fit in one
  step. In six runs it changed nothing, and it was dropped.

## Sites

The owner approved both on 26 December 2026.

- A site the user names in their own message may be opened and used without a question. Ordering
  and paying still ask in every mode, sending and deleting in every mode but full access. Only typed messages of up to 1,000 characters count: not
  schedules, files, subagents' prompts or steering. Addresses count, and a short list of shops by name.
- A yes to `web_fetch` covers reading the rest of that site in the chat, not acting on it.
- Only `https` sites with a public name. Deny rules and a managed policy still win.
