# ADR 0072: The agent sees the web page it wrote

Status: Accepted, 25 December 2026.

## Context

Asked for an animated page, Nemotron 3.5 Super wrote one in which nothing moved, searched the file for links to the web, and told the
user it was "verified". Claude Code with the same model delivered a page that stood still as well. A model cannot see from the code
that a page is broken, and it rarely opens it, because that takes several steps and a program for it.

## Decision

- After `edit`, `write` or `apply_patch` changes a whole HTML page, the browser on this computer (Edge, Chrome or Chromium) opens it
  unseen. The result of the edit says what went wrong: errors of its scripts with their line, files that were not found,
  nothing to be seen, or animation code while nothing moves. When all is well it says so in a line, which saves the model a check.
- `view_image` takes an `.html` file, for models that see pictures.
- No new tool and no words in the prompt. It takes one to three seconds.
- Templates, parts of pages and pages that a project builds first are left alone. So is a page that needs something
  from the web: it cannot be judged without it, and the result says that.
- `RAMHARNESS_PAGE_CHECK=0` turns it off. Without a browser nothing happens.

## Safety

The page is code the agent wrote, and the browser runs outside our command sandbox, inside its own. So it must not become a way
around ours:

- The browser's only way out is a proxy in our process. It answers for one made-up host, with files of the workspace that the
  agent may read without a question. Every other address is refused, this computer's own ports included. WebRTC may not
  go around the proxy. A test knocks at another local port and finds that nobody comes.
- The page comes over that proxy, not from `file:`, so it cannot open files of the computer.
- The profile is new for each look and deleted after. The environment holds no provider keys.
- What reaches the model is the text of up to five errors and, when asked for, a picture.

The page is opened without a click, and questions such as `confirm` answer themselves.

## Left out

- **Clicks and typing.** That is a browser tool of its own.
- **The picture with every edit.** It costs 1,000 tokens or more each time; the model asks when it wants it.
