# ADR 0057: Artifacts, the library and scheduled tasks in the desktop app

Status: Accepted, 22 December 2026.

## Context

Models make pages, documents and diagrams. In a chat they were only code blocks. Showing them means
running code a model wrote, inside an app that can start programs and read files.

## Decision

- **What counts.** A page, picture, document or diagram the model writes to a file, or puts in a
  marked block, is an artifact. It shows as a card, opens beside the chat, and keeps its versions.
  The library lists the artifacts of every chat.
- **A page runs in a frame with nothing.** It is served from its own `artifact:` address
  (`desktop/src-tauri/src/artifacts.rs`) with a `sandbox` policy that gives it an opaque origin. It
  cannot move the app to another address. It has no network unless you turn that on, and then only a
  short list of library and font hosts. It can load files only from the folder it is in.
- **Links and errors go through the app.** A small script passes both to the app by `postMessage`.
  The app opens links in your browser and shows the errors.
- **Tauri's bridge in the frame does nothing.** On Windows the webview adds the app's bridge to every
  frame. Messages from a frame do not reach the app's handler, and `connect-src 'none'` with an
  opaque origin closes the other way in. This was checked by calling an app command from an artifact.
- **Unstyled pages follow the theme.** A page without its own styles gets the app's colours and type.
- **Scheduled tasks belong to the app.** They run while the app is open, each in its own chat, with
  the model and permissions chosen for the task. The engine's own scheduled prompts (ADR 0040) are
  separate and unchanged.
