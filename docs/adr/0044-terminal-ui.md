# ADR 0044: The terminal UI, `ramharness chat`

Status: Accepted, 19 December 2026. The design is in Design.md.

## Context

ramharness could be driven by one-shot `run` or by a `serve` client, but had no interactive
terminal session. That was the largest remaining gap against Claude Code in the parity audit.
Phases.md §3.1a allows a TUI before engine GA.

## Decision

- **A subcommand.** `ramharness chat [prompt]` takes the same options as `run`. Its prompt is
  optional, while `run` still requires one: `parse_cli` relaxes the argument for `chat` only.
  `run` and `chat` build their server with one function, `server_for`.
- **Inline rendering with crossterm, no full-screen framework.**
  - Finished lines go to the scrollback.
  - Only the live area at the bottom is redrawn: the editor, the streamed partial line with a
    spinner, a question, and the status line.
  - The UI writes a few ANSI sequences itself: cursor up, erase down, column, and SGR colours.
  - crossterm provides raw mode, key events, resize and bracketed paste. It is the one new
    dependency; ratatui is not used.
- **A UI core with no terminal in it.**
  - `chat/ui.rs` takes keys, session events, the end of each turn, and questions. It writes to
    any `Write`, and returns `Action`s.
  - `chat.rs` owns the terminal and turns each action into a server call:
    - `Prompt` into `session/prompt`;
    - `Cancel` into `session/cancel`;
    - `Mode` and `Plan` into `session/mode`;
    - `Model` into `session/model`;
    - `Clear` into ending the session and starting a new one.
- **Questions from the engine go through the UI.** `ChannelApprover` sends approvals and
  `ask_user` questions to the UI and waits for the answer.
  - Approvals take `y` or `n` only, so Enter cannot approve a command by accident.
  - A PreModelSwitch hook that asks becomes a yes or no question; a yes repeats the switch with
    `confirm`.
- **Windows.** Release key events are ignored, because Windows reports both presses and
  releases. `ESC[0C` is never written, because many terminals treat 0 as 1.

## Verified

- **Unit tests** in `ram-cli/src/chat/tests.rs`, editor and style:
  - Tests read the output through a small terminal emulator (cursor up and right, erase, wrap),
    so they check what a screen would show, not the bytes.
  - The emulator found two bugs, now fixed. A multi-line prompt echoed with bare newlines went
    down a staircase in raw mode. The last answer to a question list redrew past the list's end.
- **Mutation checks:** letting Enter approve, and writing bare newlines, both fail the tests.
- **End to end:** the loop against a real server with the `echo` provider covers a first prompt,
  a typed prompt, `/clear` and Ctrl+D.
- **Live:** `live_gemini_turn_shows_tools_text_and_usage` (ignored by default; needs
  `GEMINI_API_KEY`) shows `● read(notes.txt)`, the streamed answer with the code word, and the
  status line with the model, context and tokens.
- **Not verified by the developer:** typing in a real console window. The tests drive the same
  code with synthetic keys, and the real-terminal layer is about 40 lines: raw mode, the
  key-reading thread, and the guard that restores the terminal.

## Addendum (19 December 2026): typing ahead, history, `/export`, `statusLine`

- **Typing ahead.** While a turn runs, keys go to the editor. Enter queues the prompt, and
  `Ui::turn_done` returns the queued prompts' actions: it submits them in order until one starts
  a turn. Esc and Ctrl+C put the queue back in the editor, so an interrupt never sends
  something the user may no longer want.
- **History** is kept in `<root>/chat_history.jsonl`, keyed by workspace (`chat/history.rs`).
- **`/export [file]`** is a UI action that carries the conversation as plain text. The UI keeps
  every committed line with its escape codes removed, and the controller writes the file
  relative to the workspace.
- **`statusLine`** (`chat/status_line.rs`) is read from the hook settings files. A workspace's
  setting is read only when the workspace is trusted, because the setting runs a command. The
  command runs through `ram_agent::hooks::shell_process`, now public, with a 2 s timeout and
  `kill_on_drop`.
- **Verified:**
  - Tests: `prompts_typed_during_a_turn_are_queued_and_sent_after_it`,
    `queued_prompts_show_under_the_spinner`, `history_is_kept_across_sessions_per_workspace`,
    `export_gives_the_conversation_as_plain_text` and `a_custom_status_replaces_the_built_in_line`.
  - The end-to-end loop runs a real `echo custom status` command. `status_line.rs` tests cover
    settings precedence, the first output line, failure, and the JSON on stdin.
  - Mutation checks: dropping the queue, the history write, the custom status, or the escape
    stripping each fails its test.
  - The live Gemini test still passes.

## Not in v1

These are listed in Design.md, along with the reasons:

- a `/resume` picker;
- vim keys;
- `--worktree` in `chat`.

## Addendum (19 December 2026): image paste

- **In chat:**
  - Alt+V or Ctrl+V reads the clipboard's image (`chat/clipboard.rs`):
    - Windows: PowerShell with `System.Windows.Forms.Clipboard`;
    - macOS: `osascript`;
    - Linux: `wl-paste` or `xclip`.
  - A paste that is the whole path of an image file (quotes and `file://` allowed) becomes that
    image. Dragging a file onto the terminal pastes its path, so dropping an image works too.
  - Images load through `ram_agent::image::load`: at most 5 MB, and the type comes from the
    bytes, not the extension.
  - Each image puts `[Image #N]` in the editor. On send, the UI takes the images the text
    still names, in the order named, and renumbers the markers from 1 to match what the engine
    attaches.
- **`session/prompt`** takes `images`: at most 20 `data:image/(png|jpeg|gif|webp);base64,`
  URLs, each at most 5 MB. Anything else is refused before the turn starts.
- **Core:** `SessionActor::prompt_with_images` carries the images to `TurnRequest.images`.
- **Agent loop:** the images go in as one logged `paste` note after the prompt:
  `[Image #1] ...: pasted with the prompt`. A resumed session replays them as it does other
  image notes.
  - A model that takes no images (by name, and without `--vision`) gets a note saying they
    were not attached.
- **Verified:**
  - Tests:
    - `pasted_images_reach_the_model_with_the_prompt` (server): the content parts reach the
      model, there is one logged note with the images, bad URLs and more than 20 images are
      refused, and a model without vision gets the note;
    - `pasted_images_go_with_the_prompt_that_names_them` (chat): keys, renumbering, and images
      kept until named;
    - `a_pasted_image_path_is_recognized`.
  - `reads_an_image_from_the_windows_clipboard` (ignored by default) passed against the real
    Windows clipboard, and the user's clipboard text was put back. macOS and Linux reading is
    untested.
  - Mutation checks (each fails its test):
    - not attaching the images;
    - dropping them in the actor;
    - not checking them;
    - not renumbering.
  - Live: over `serve --stdio`, Gemini 3.5 flash lite answered "Blue" for a pasted solid-blue
    64x64 PNG.

