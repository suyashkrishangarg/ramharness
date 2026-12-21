# ADR 0058: Forking a session

Status: Accepted, 22 December 2026.

## Context

Two things people do in a chat need a second chat that starts as a copy of the first: changing a
message they sent and going on from there, and asking something on the side. A session's log is
append-only (it is also the audit record), so neither can be done by changing the log.

## Decision

- **`session/fork {session_id, before_seq}`** copies the log up to that event into a new session and
  returns its id. The client then resumes it like any other. Without `before_seq` it copies every
  finished turn.
- **The original is only read.** It may be open, or running a turn: a turn that is not finished is
  left out of the copy.
- **Events keep their numbers, times and payloads.** Checkpoints and call ids still match. A payload
  in the blob store is written to the new session's own store, so either session can be deleted.
- **Files are not part of it.** Both sessions work in the same folder. A client that wants the files
  back as they were calls `session/rewind` first; the desktop app offers this when you edit a message.

**In the desktop app** (`desktop/src/lib/branches.ts`):

- An edited message makes a new version of the chat. The message shows "2 / 3" with arrows, and the
  chat list shows the version you looked at last. "Try again" on an answer does the same with the
  same words. Deleting a chat deletes all its versions.
- A side chat is a fork in read-only mode, shown in the panel beside the chat. It is thrown away when
  the app closes, unless you make it a chat of its own.

## Checked

`ram-server/tests/session_fork.rs`: a fork before the second turn has the first turn only, goes on by
itself, and leaves the original as it was, including a prompt kept in the blob store.
