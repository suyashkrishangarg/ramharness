# Design: the terminal UI (`ramharness chat`)

Status: v1, 19 December 2026. Phases.md §3.1a allows a TUI before engine GA; this file comes first,
as §2 requires before UI work.

## Principles

- **Inline, not full screen.** The conversation is written to the terminal's normal scrollback,
  so it can be scrolled, searched and copied with the terminal's own tools. Only a small *live
  area* at the bottom is redrawn: the prompt editor, a spinner, a question, and the status line.
- **The engine is the server.** The UI is one more client of `ram_server::Server`. It uses the
  methods `serve` offers (`session/prompt`, `session/cancel`, `session/mode`, `session/model`),
  so the terminal can do nothing that a `serve` client cannot.
- **Testable without a terminal.** The UI core takes events (keys, server events, approvals) and
  writes to any `Write`. Tests drive it with synthetic keys and the `echo` provider. Only the
  thin shell around it touches the real terminal (raw mode, the key-reading thread).
- **Keys follow Claude Code** where they exist there, so users can carry their habits over.

## Layout

```
● Read(calc.py)                          tool call: name in bold, the main argument
  └  def add(a,b):  (+1 lines)           its result: first line, dim
● Fixed `add`; it now returns a + b.     the model's text, lightly styled Markdown
                                         (blank line between blocks)
> fix the tests too▌                     editor, multi-line, `>` on its first row
  gemini:gemini-3.5-flash-lite · workspace-write · ctx 13.6k · 41k tokens   status line, dim
```

While a turn runs, the editor is replaced by the partial line being streamed and a spinner:
`▖ Working 4s · enter to steer · esc to stop`.

## Colour

The terminal follows the house style (docs/brand/house-style.md): a calm afternoon in pixels, with
moss green as the one accent. Colours are 24-bit (`chat/style.rs`). Nothing depends on colour
alone; every state also has a symbol or a word.

- **Welcome bar:** three `▌` rows shading light moss, moss, then sea; the brand word in bold moss.
- **Tool name:** bold, after a moss `●`.
- **Tool result:** dim.
- **Failed or denied result:** red `#f0937e`, with the word "denied" or "failed".
- **Diffs:** removed lines in warm red on a dark red chip, added lines in light moss on a dark moss chip.
- **Code:** sea blue `#7fd3ff` on a faint night chip, in fenced blocks and inline spans.
- **Rules around the editor:** night moss `#3f543a`, brighter moss `#5fbf4a` while a turn runs.
- **Selection:** ink on moss.
- **Headings:** bold.
- **Questions:** yellow `?`.
- **Spinner:** one pixel walking round a 2x2 square, `▖ ▘ ▝ ▗`.
- `NO_COLOR` turns styling off.

## Keys

| Key | Idle | While a turn runs |
|---|---|---|
| Enter | send (a line ending in `\` continues instead) | queue the prompt; it is sent when the turn ends |
| Shift+Enter, Alt+Enter, Ctrl+J | new line | — |
| Esc | clear the editor | interrupt the turn; queued prompts go back into the editor, unsent |
| Ctrl+C | clear the editor; on an empty editor, press twice to exit | interrupt the turn, as Esc |
| Ctrl+D | exit on an empty editor | — |
| Up / Down | history (on the first / last row) | the same |
| Tab | complete a slash command | the same |
| Shift+Tab | toggle plan mode | the same |
| Alt+V, Ctrl+V | paste the clipboard's image as `[Image #N]` | the same |
| ← → Home End, Ctrl+A/E/U/W | edit | the same |

Pasted text, newlines included, goes into the editor as typed (bracketed paste).

**Images.** Alt+V (or Ctrl+V, where the terminal passes it through) reads the clipboard's
image. Pasting or dropping the path of a PNG, JPEG, GIF or WebP file does the same. Each image
puts `[Image #N]` in the editor. A prompt sends the images it still names, renumbered in the
order named. An image whose marker was deleted is not sent, and a later prompt can still name
it.

**Typing ahead.** While a turn runs, the editor stays under the spinner. Each prompt queued
with Enter is shown dim (`queued: ...`) and sent in order when the turn ends. A local command
in the queue (`/cost`) is answered at once, and the next prompt starts the next turn.

**History.** What is typed is kept in `<root>/chat_history.jsonl`, one
`{"workspace", "text"}` line per entry. A new chat loads the last 500 entries typed in the same
workspace. Past 10,000 lines the file is cut back to the last 5,000.

## Slash commands

| Command | What it does |
|---|---|
| `/help` | list keys and commands |
| `/exit`, `/quit` | leave |
| `/clear` | end this session and start a new one |
| `/model [route]` | show the model, or switch it from the next turn (`session/model`, PreModelSwitch hooks) |
| `/mode [mode]` | show the mode, or set `read-only`, `workspace-write`, `danger-full-access` or `sandbox-only` |
| `/plan` | toggle plan mode |
| `/cost` | tokens used, by model |
| `/context` | the context size at the last step |
| `/status` | session id, workspace, model, mode |
| `/add-dir <path>` | let the session use another folder from the next turn (`session/add_dir`, ADR 0045) |
| `/export [file]` | write the conversation as plain text to `file`, relative to the workspace (default `conversation-<date-time>.txt`) |

Any other `/name` goes to the session as a prompt, so the engine's commands work unchanged:
`/review`, `/init`, `/compact` and custom commands.

## Status line command

As in Claude Code, a `statusLine` setting replaces the status line with a command's output:

```json
{ "statusLine": { "type": "command", "command": "~/.ramharness/statusline.sh" } }
```

- It is read from the files hooks read: `.ramharness/settings.json` and `settings.local.json`
  in the home folder, then in the workspace when the workspace is trusted. The last one wins.
- The command runs in the workspace with the platform's shell (`cmd /D /S /C` on Windows,
  `sh -c` elsewhere). It gets JSON on stdin: `session_id`, `cwd`, `model {id, display_name}`,
  `workspace {current_dir, project_dir}`, `version`, `mode`, `plan`, `context_tokens` and
  `usage`.
- Its first non-empty line of output is the status line. A failure, an empty output, or a run
  longer than 2 seconds leaves the built-in line.
- It runs at start, after each turn, and after `/model`, `/mode`, `/plan` and `/clear`.

## Questions from the engine

- **Approvals.** The live area shows `? Allow <tool>: <summary>` with the reason, and waits for
  `y` or `n` (Esc means no). Enter does nothing, so a stray key cannot approve a command. The
  answer is written to the scrollback.
- **`ask_user` questions** are shown one at a time with numbered options. Typing a number
  picks an option, and several numbers (`1,3`) pick several where the question allows it. Any
  other text is a free answer. Esc cancels the questions. Text typed ahead is set aside while
  the questions use the editor, and put back after.

## Accessibility

- Everything is plain text in the scrollback, so screen readers read the conversation as it is
  written.
- No meaning depends on colour or animation. The spinner only adds to the elapsed seconds.
- `NO_COLOR` is honoured.

## Not in v1

These are left for later:

- `/resume` picker (use `--resume` / `--continue`);
- vim keys.
