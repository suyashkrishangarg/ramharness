# ramharness for VS Code

The ramharness coding agent in a VS Code sidebar. It works with any model ramharness supports,
local or cloud, and runs every command in ramharness's sandbox.

## Requirements

`ramharness` on your PATH, or its full path in the `ramharness.path` setting. See the main
[README](https://github.com/suyashkrishangarg/ramharness#quick-start) to install it, and set your
provider's key (for example `GEMINI_API_KEY`) in the environment VS Code starts with.

## Use

Open a folder, then click the ramharness icon in the activity bar.

- **Enter** sends. While the agent works, Enter **steers** it: the agent reads your message at its
  next step. Shift+Enter adds a line.
- **Esc** or **Interrupt** stops the turn. **New session** starts over.
- Each tool call shows as a line you can open to see its output: ✓ done, ✗ failed, ⊘ denied.
  An edit or a write opens in VS Code's diff view.
- The active file and your selection go with each prompt; the chip under the input turns this
  off (`ramharness.attachActiveContext`).
- **Undo changes**, on a turn that changed files, puts them back as they were before the turn
  (after you confirm). Commands the turn ran are not undone.
- A call the permission mode does not allow opens a dialog: **Allow** or **Deny**.
- When the agent asks you a question, VS Code's picker shows the options, or you can type your
  own answer.
- The **ramharness** output channel shows the engine's messages.

## Settings

| Setting | Default | Meaning |
|---|---|---|
| `ramharness.path` | `ramharness` | The executable |
| `ramharness.provider` | (routing file) | `raminfer`, `ollama`, `nim`, `gemini`, `openai`, `openrouter` or `compatible` |
| `ramharness.model` | (provider default) | Model id |
| `ramharness.permissionMode` | `workspace-write` | What runs without asking |
| `ramharness.extraArgs` | `[]` | More `ramharness serve` flags, such as `["--allow-network"]` or `["--browser", "--allow-network"]` |
| `ramharness.attachActiveContext` | `true` | Send the active file and selection with each prompt |
| `ramharness.checkForUpdates` | `true` | Once a day, look for a newer release on GitHub and offer to install its extension |

## Updates

The extension is not on a marketplace yet, so VS Code does not update it. Once a day it asks
GitHub for the newest release. If that is newer, it offers **Install**: it downloads the release's
`.vsix`, checks it against the release's `SHA256SUMS.txt`, installs it and offers to reload the
window. Run **ramharness: Check for Updates** to check now. The engine updates separately:
`ramharness update`, or the desktop app (ADR 0055).

## How it works

The extension starts `ramharness serve --stdio` in the workspace and talks JSON-RPC to it. It
uses `session/start`, `session/attach`, `session/prompt`, `session/steer`, `session/cancel`,
`session/events`, `session/rewind` and `approval/resolve`. The panel is built from the engine's durable events.

## Develop

```powershell
npm install
npm test        # unit tests, and a session against the real engine (offline echo provider)
$env:RAMHARNESS_LIVE = "1"; npm test   # also the live approval test (needs GEMINI_API_KEY)
```

Press F5 in this folder to open a VS Code window with the extension loaded.
