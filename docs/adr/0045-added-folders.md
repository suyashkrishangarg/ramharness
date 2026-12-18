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
