# What other harnesses do that we can learn from

Started 23 December 2026. Source read: OpenCode (`anomalyco/opencode`, main branch that day), partly. Next: the rest
of OpenCode, Codex, and Claude Code (closed source: its documentation, and what it sends in our own benchmark runs).
We take ideas, and test each one before it stays.

| OpenCode | ramharness | Worth it? |
|---|---|---|
| Sends a model's earlier thinking back | Since v0.4.11, within a turn | Being measured |
| Starts a tool while the reply is still coming in | Tools start after the whole reply | To test: saves time when a reply has several calls |
| Writes the summary of a long chat in the background, before it is needed | The turn waits for the summary | To test: saves a wait in long chats |
| Repairs a call: drops unknown fields, `"20"` becomes 20, `cwd` for `workdir`, `bash` for `shell` | Refuses the call and names the right fields | Small: 1 refused call for this in 33 recorded runs |
| Tells the model to go on in smaller pieces after a reply hit the output limit | Asks again when the reply was empty | To compare |
| Base prompt of about 1,100 characters | About 1,340 characters of coding rules | About the same |
| Extra prompts for GPT, Claude, Kimi and others | None, by choice: one general prompt | No |
| Keeps a provider's cache warm between messages (off by default) | No | Later: costs requests |
| Lets the model write a small program that calls tools (behind a flag) | No | Later |
| Shows the closest lines when an edit does not match | Yes | Have it |
| Saves long outputs to a file and shows a part | Yes | Have it |
| No guard that I found against a model repeating itself | Notes, then a stop | We are ahead |
