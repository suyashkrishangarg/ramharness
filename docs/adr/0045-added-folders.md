# ADR 0045: Folders added to the workspace (`--add-dir`)

Status: Accepted, 19 December 2026.

## Context

A session could read and write only its workspace. Claude Code's `--add-dir` lets a session
work in more folders, such as a sibling repository or a shared library. ramharness confines paths
in two layers:

- the file tools' `Workspace::resolve`;
- the sandbox policy's roots, for shell commands.

Both had to widen without weakening what the workspace protects.

## Decision

- **Flag.** `run` and `chat` take `--add-dir DIR`, repeatable. `ServerConfig::with_added_dirs`
  passes the folders to every session, and to subagents through their options.
- **One entry point:** `ToolDispatcher::with_added_dirs`, so no caller can widen one layer
  without the others. Each folder must be an existing directory, or the session does not start
  ("--add-dir: ..."). It changes three things:
  - **`Workspace`** accepts paths inside an added folder. Relative paths are still relative to
    the workspace.
  - **`ProtectedPaths`** checks paths in an added folder with the workspace's rules: `.git/config`
    and `.git/hooks`, `.env*`, `secrets`, `.ram`, and shell startup files.
  - **`policy::with_added_root`** makes the folder a writable sandbox root. Its git `config` and
    `hooks` are read-only, and its `.env` and startup files are denied, so the MXC sandbox refuses
    them to shell commands too.
- **The model is told** in the system prompt, once per session: "These folders were added to
  the workspace: you may also read and write in them, with absolute paths: …".
- **DirectoryAdded hooks** run once at the session's first turn, for each folder, with
  `{directory, source: "add_dir"}`. Plain stdout or `additionalContext` reaches the model.
  They cannot block, since the user added the folder.

## Limits

- **Checkpoints** (`rewind`) cover the workspace only. Changes in an added folder are not
  snapshotted.
- **Fixed for the session.** Folders cannot be added mid-session: `chat` has no `/add-dir` yet,
  because the dispatcher's roots are fixed when the session starts.
- **No git snapshot.** The workspace snapshot (ADR 0043) does not list added folders.

## Verified

- `an_added_folder_is_usable_and_protected_like_the_workspace` (ram-tools): read and write in
  the folder; `.env` and `.git/config` there denied; an un-added folder still refused; the
  policy's roots and denied paths; a missing folder refused. Mutation-checked twice: dropping the
  folder protection, and dropping the folder from confinement.
- `an_added_folder_is_named_to_the_model_and_runs_directory_added_hooks` (ram-server): the
  prompt line, the hook's context at the first turn only, and a missing folder stopping session
  start. Mutation-checked: without DirectoryAdded in the events whose stdout is context, it fails.
  - The test found that bug before it shipped.
- **Live with Gemini 3.5 flash lite** (`run --add-dir`):
  - the model read `notes.txt` in the added folder;
  - it wrote `result.txt` there through `pwsh` inside the MXC sandbox;
  - its attempt to read the folder's `.env` was refused with Access Denied.

## Addendum, 19 December 2026: `/add-dir` during a session

- **Server method:** `session/add_dir {session_id, directory}`. A relative path is relative to
  the workspace. It returns `{directory, added, directories}` and is broadcast to the session's
  clients. In `chat`, the command is `/add-dir <path>`.
- **Refused:**
  - a missing folder;
  - a filesystem or drive root;
  - the server's session root (logs, checkpoints, sandbox state), or a folder that contains it;
  - a folder already in the workspace.
- **From the next turn**, the turn uses a copy of the session's dispatcher
  (`ToolDispatcher::with_more_dirs`) built with the folders added so far. The copy is built
  once per change and shares the sandbox backend, standby shells and read ledger. The folder
  gets the same confinement, writable root and protections as `--add-dir`.
- **The model is told** in a logged note: "[The user added the folder X to this session
  (/add-dir)...]". The prompt is left unchanged, so the cached prefix holds. DirectoryAdded hooks
  run with `source: "slash_command"`, and their context reaches the model.
- **Kept for resume** in `<root>/<session>/added_dirs.json`. A resumed session has the same
  folders, and is not told again, because the note is in its replayed history.
- **Subagents** start with the folders their parent added so far. They are not told again or
  given later ones.
- **Verified:**
  - `a_folder_added_during_a_session_is_usable_from_the_next_turn` (ram-server):
    - a `read` of the folder fails before the add and succeeds after it;
    - each refusal;
    - a second add is a no-op;
    - the note and the hook's context reach the model once;
    - the file is kept.
  - Mutation-checked three times: not applying the dispatcher, never announcing, and dropping
    the session-store refusal.
  - `folders_are_kept_announced_once_and_reloaded` (ram-agent) and the chat test
    `add_dir_asks_the_controller_and_needs_a_path`.
