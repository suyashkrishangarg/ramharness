# Microsoft Store listing

What to paste into Partner Center when submitting the package (docs/release.md, "Windows, free: the
Microsoft Store"). Keep it to what the released app does.

**Properties**

- Category: Developer tools
- Privacy policy: <https://ramyaai.tech/ramharness/privacy>
- Website: <https://ramyaai.tech/ramharness>
- Support: <https://github.com/suyashkrishangarg/ramharness/issues>
- Price: Free
- Needs: Windows 10 version 2004 or later, x64

**Short description**

An open-source agent for code and everyday files. Use any model, in the cloud or on your own
computer.

**Description**

ramharness is an agent that reads your files, makes changes and runs commands, with the model you
choose. Bring a key for NVIDIA NIM, OpenAI, OpenRouter, Gemini or any service that speaks the
OpenAI API, or run a model on your own computer with raminfer or Ollama.

It asks before it does what you have not allowed. On Windows 11 every command runs in a sandbox
that can write only in your project, with the network off until you turn it on. Windows 10 has no
command sandbox yet, and the app says so.

Every chat is a log on your computer. There is no account and no telemetry.

**Features**

- Chats with or without a project folder
- Changes shown as a diff, and undone in one click
- Pages, drawings, diagrams and documents beside the chat, kept in a library
- A terminal, a page preview and Git changes in the same window
- Plan mode, side chats and scheduled tasks
- Skills, plugins and MCP connectors
- The `ramharness` command for any terminal

**Search terms**

coding agent, AI, developer tools, local model, MCP, terminal, code

**Notes for certification** (why the package asks for `runFullTrust`)

ramharness is a desktop program for developers. At the user's request it opens folders they pick
and runs their own tools, such as Git, Python and Node.js, which an app container does not allow.
Commands that a model writes run in a separate sandbox and follow the permission mode the user
chose. To try it without a paid service: open Settings → Providers and add a free key from
build.nvidia.com, or start Ollama and choose one of its models.

**Pictures**

At least one PNG of 1366 × 768 or larger, of the real app, with no personal paths in it.
