# ADR 0059: Terminal, preview, worktrees and the quick question

Status: Accepted, 22 December 2026.

## Context

The desktop app could show what the agent did, but to run the project, see its page or start a second
piece of work you had to leave it.

## Decision

- **Terminal.** The panel beside the chat runs your own shell (PowerShell, or `$SHELL`) in the chat's
  folder, through `portable-pty` and xterm.js. It is yours, not the agent's: no sandbox, and none of
  the app's stored keys in its environment. It opens only in a folder you trust.
- **Preview.** An address on this computer that a command or the agent printed opens in a frame beside
  the chat, and is drawn again after each turn. Other addresses open in your browser: the app's
  content policy lets the frame load `localhost` and `127.0.0.1` only.
- **Worktrees.** A new chat in a Git project can work in a worktree of its own, under
  `~/.ramharness/worktrees`, on a branch `chat/<words>`. It starts from the last commit. It counts as
  its project for the chat list and for trust. Deleting the chat runs `git worktree remove` and
  `git branch -d`, never with force: changed files, or commits that are nowhere else, stay.
- **Quick question.** Ctrl+Alt+Space opens a small box over any app; what you type starts a chat. A
  tray icon does the same. Closing the window quits the app unless you turn on "Keep running in the
  tray".
- **Usage and search.** `ramharness usage` and `ramharness search` read the session logs. The app's
  Usage page and search box show their output. They give tokens, not prices: the logs do not
  know what you pay.
- **Reading and dictating** use what the system has: its voices to read an answer aloud, and Windows'
  voice typing (Win+H) for the microphone button.
- **Questions before a step that cannot be undone** are the app's own dialogs, not system message boxes.

## Checked

In the built app on Windows 11: a shell with accented text, a page from a local server, a chat in a
worktree with `git status` in the sandbox, deleting it with and without changes, the box from another
window, and voice typing. Unit tests cover the parts without a window.
