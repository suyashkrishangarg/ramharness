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
| Saves long outputs to a file and shows a part | Shows the start and the end; the middle is gone | To build |
| No guard that I found against a model repeating itself | Notes, then a stop | We are ahead |

## Claude Code 2.1.309, seen from outside

Skills, plugins, MCP, connectors and artifacts have a page of their own: [claude-code-study.md](claude-code-study.md).

How: Claude Code ran with an empty profile and a made-up key against a small server of ours on the same computer. The
server logged each request and answered with a fixed list of tool calls. Nothing was taken from the program itself.
These are observations in our own words. Its prompts are Anthropic's text, so we do not copy them.

**Shape of a request**

- Order: a short identity line, the main instructions, the tools, the user's message, and then a **late system message**
  with everything that changes: folder, date, deferred tools, agent types, skills. What never changes stays in front
  and stays cached. There are up to three cache marks: identity, instructions, newest message.
- **Two sizes of prompt.** Opus gets about 5,700 characters of instructions, Haiku 8,600, Sonnet 27,000 with longer
  tool texts as well. A model it does not know gets the short one, so our benchmark used that.
- The tools are 14 in full (34,000 characters; 51,000 for Sonnet). About ten more are only named and are loaded with a
  search tool when needed.
- It asks the provider to **keep all earlier thinking**, not just the current turn's.
- After every tool result it adds one line with the tokens left. Every fifth step or so without words for the user it
  asks the model to say how things are going.

**Tools and their answers**

| Case | Claude Code | ramharness |
|---|---|---|
| Error text | One or two plain sentences, no advice | A sentence and a remedy |
| Same file read again, unchanged | One line: look at the earlier result | The same idea |
| Same command again, 25 times | Nothing said, runs each time | Notes, then a stop |
| `"5000"` for a number | Taken as 5000 | Refused |
| A field that does not exist | Refused | Refused |
| Edit text not found | Says so and repeats the text | Also shows the closest place |
| Command output over about 30,000 characters | First 2 KB, all of it in a file | Start and end, 30,000 bytes together; the middle is gone |
| File over 256 KB | Refused; read a part or ask for all | Reads a part |
| Overwriting a file it has not read | Its tool text says it fails | Refused |
| Search | File names only unless lines are asked for; 250 lines at most | Lines |
| Long command | Moves to the background, reports when done | `job_output` |

**Other parts**

- Helpers: a read-only explorer, a read-only planner, a general one and a background one. They have shorter prompts of
  their own and fewer tools (seven for the explorer). The main prompt argues against using helpers for small things.
- Plan mode is one long note with five steps, and the plan is a file the model may edit.
- A summary is asked for in the same conversation, so the cache is used. It first thinks in a draft part, then fills
  nine sections, and quotes the user's messages and safety rules word for word.
- Notices from background work are marked as not coming from the user.

## To test, most promising first

1. Save a long output to a file the model can read and search, and show much less of it. Nothing is lost, no command has
   to run again, and every later step is shorter.
2. Keep thinking across turns for providers that read it.
3. Start tools while the reply is still coming in.
4. Take `"20"` for 20 and drop an unknown field when the call is otherwise complete, with a note.
5. File names first in `grep`, lines when asked.
6. Write the summary of a long chat ahead of time.
7. Check that nothing that changes stands before what does not in our requests.
