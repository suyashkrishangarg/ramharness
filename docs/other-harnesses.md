# What other harnesses do that we can learn from

Started 23 December 2026, second round on 24 December. Source read: the main parts of OpenCode (`anomalyco/opencode`,
commit d203f076) and of Codex (`openai/codex`, commit c38deaa): the loop, summaries, outputs, tools, retries and MCP.
Not their apps. Claude Code is closed source: its documentation, and what it sends to a server of ours. We take ideas, in
our own code and words, and test each one before it stays.

## What makes them good

- **OpenCode does not give up on a turn.** A full context, a cut reply, a broken connection, an empty reply and a refused
  picture each have an answer of their own. This, more than its prompt, is what a user feels.
- **OpenCode and Codex guard the cache.** A summary is asked for at the end of the unchanged conversation. Facts that
  change (folder, date, permissions, instructions) are added at the end as changes, never rewritten at the front.
- **Codex treats a command as a session.** It answers after ten seconds at most with what there is, and the model can wait,
  read on or type into it. No command is lost to a time limit.
- **Claude Code shows little and keeps all.** 2 KB of a long output, the rest in a file.

## Side by side

| They | ramharness before | Now |
|---|---|---|
| OpenCode goes on after a reply cut at the output limit | The half reply ended the turn as if it were done | Goes on, up to 3 times in a row; the answer is the whole text (v0.4.15) |
| OpenCode keeps the text of a broken connection and goes on | The turn failed | Same as above (v0.4.15) |
| OpenCode tries about 84 s to reach a provider, Codex several times | 3 attempts in 3 s | 6 attempts in about 30 s; 3 for a server on the same network (v0.4.15) |
| All three keep a long output whole in a file, or let the model ask for more | The middle was gone | A file the model reads or searches; 20,000 bytes shown instead of 30,000 (v0.4.15) |
| OpenCode, Codex and Claude Code move a slow command to the background | Stopped, and its work was lost | Goes on in the background (v0.4.15) |
| All three ask for the summary in the conversation itself | A separate request with a shortened copy | In the conversation when the provider has it cached, else as before, which costs less without a cache (v0.4.15) |
| OpenCode tells the summary which background work runs | No | Yes (v0.4.15) |
| OpenCode repairs a call: `"20"` is 20, a list sent as text, other names | Refused | Repaired when there is one reading of it, before it is logged (v0.4.15) |
| OpenCode reads a subfolder's `AGENTS.md` with its first file | Only the project's own | Yes (v0.4.15) |
| Both show MCP pictures and instructions, and follow tool changes | No | Yes (v0.4.15) |
| OpenCode and Codex reconnect to an MCP server | Its tools were lost for the rest of the chat | Started again by the next call; a server that keeps stopping gets longer pauses (v0.4.15) |
| Claude Code's search lists files first, lines when asked | Lines only | `files_only` (v0.4.15) |
| OpenCode shows the closest lines when an edit does not match | Yes | |
| Not seen in the parts we read: a syntax check after an edit | Only with a language server | Also without one (after v0.4.15, ADR 0067) |
| OpenCode sends earlier thinking back | Within a turn, since v0.4.11 | In later turns too (after v0.4.15, ADR 0068). DeepSeek refused a second message without it |
| OpenCode starts a tool while the reply is still coming in | After the whole reply | No: it helps only a reply with several calls, and the ones that can start early take milliseconds |
| OpenCode writes the summary ahead, in the background | The turn waits | No: it saves one short wait in a long chat, and is paid for in vain when the chat ends first |
| Codex can type into a running command | No | `interactive` and `job_input` (after v0.4.15, ADR 0069) |
| Codex takes a snapshot of the user's shell set-up once | To check | Open |
| Codex learns from old chats in the background | The agent writes notes itself | Later: costs tokens nobody asked for |
| OpenCode and Codex let a model write a small program that calls tools | No | Open. On by default in OpenCode 2.6, for MCP tools and web requests; our shell does the rest |
| Extra prompts for GPT, Claude, Kimi and others | None, by choice: one general prompt | No |
| Keep a cache warm between messages, or warm it up at the start | No | Later: costs requests |
| Nothing found against a model that repeats itself | Notes, then a stop | We are ahead |

**Clearing old outputs, checked.** OpenCode no longer has such a step (its old `prune` setting is reported as unsupported). It
breaks the cache from that place on, so we did the sum:
with a cache at a tenth of the price, 25,000 tokens kept and 1,500 new ones per step, the cheapest moment to clear is at about
28,000 old tokens. We clear at 20,000, where the cost is nearly the same, and without a cache it saves from the first step. It
stays.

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
| `"5000"` for a number | Taken as 5000 | Refused; taken since v0.4.15 |
| A field that does not exist | Refused | Refused |
| Edit text not found | Says so and repeats the text | Also shows the closest place |
| Command output over about 30,000 characters | First 2 KB, all of it in a file | Start and end, 20,000 bytes together; all of it in a file since v0.4.15 |
| File over 256 KB | Refused; read a part or ask for all | Reads a part |
| Overwriting a file it has not read | Its tool text says it fails | Refused |
| Search | File names only unless lines are asked for; 250 lines at most | Lines |
| Long command | Moves to the background, reports when done | The same since v0.4.15 |

**Other parts**

- Helpers: a read-only explorer, a read-only planner, a general one and a background one. They have shorter prompts of
  their own and fewer tools (seven for the explorer). The main prompt argues against using helpers for small things.
- Plan mode is one long note with five steps, and the plan is a file the model may edit.
- A summary is asked for in the same conversation, so the cache is used. It first thinks in a draft part, then fills
  nine sections, and quotes the user's messages and safety rules word for word.
- Notices from background work are marked as not coming from the user.

## Open, most promising first

1. A program that calls MCP tools, offered only when there are any.

Checked: in our requests what never changes stands first. The date, the folder's contents and the notes come last in the
instructions and are read once per session.
