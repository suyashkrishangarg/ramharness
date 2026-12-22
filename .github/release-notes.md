## What's new in v0.4.0

- **A new desktop app.** Rebuilt around the conversation: chats without a project folder, chats that name themselves, search over everything said, replies you can edit and compare, side chats, a terminal, a page preview, Git changes, and new chats in a worktree of their own.
- **Artifacts and a library.** Pages, drawings, diagrams and documents open beside the chat, and every one is kept in the library.
- **Any model, any provider.** Settings → Providers adds any server that speaks the OpenAI API (Groq, DeepSeek, Mistral, LM Studio, your own) and asks it for its models at once. In the terminal: `ramharness providers add`.
- **A new model picker.** A short menu with the models you use, and a window with every model by provider, with search. The list keeps itself up to date.
- **Effort up to extra high and max**, temperature and every other setting a provider takes. A level the model refuses becomes the next lower one.
- **Plugins and skills from anywhere.** Look at a collection on GitHub or in a folder, see what is inside, including every program it runs, then add, update, switch off or remove it. In the terminal: `ramharness plugins look`.
- **Scheduled tasks**, a quick question from anywhere (Ctrl+Alt+Space), dictation and reading aloud.
- **Terminal chat.** Pick sessions, files and earlier prompts from a list; `/resume`, `/rewind`, `/diff`, `/copy`, `/usage` and more; `!command` runs a command yourself.
- **A steadier agent.** It gets out of loops, says why an edit missed, reads PDF and Office files itself, and is told when it has worked a long time without changing anything. Rate limits that arrive in the middle of a reply are waited out.
- **Windows sandbox.** Python virtual environments, Rust, Java and Go start in it, PowerShell starts in the project folder, and it no longer changes the permissions of your desktop, which could leave windows black until a restart. Windows 10 has no command sandbox yet, and the app says so.
- **No pretend answers.** Without a key, ramharness says what to set up instead of repeating your prompt.

## Install (Windows 10/11, x64)

Download **[ramharness-setup-x64.exe](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-setup-x64.exe)** and run it. One installer gives you both:

- **the desktop app**, with a Start menu entry;
- **the `ramharness` command** for the terminal (`ramharness chat`), added to your PATH. Open a new terminal after installing.

It installs for your user only into `%LOCALAPPDATA%\ramharness`. Then it installs Node.js (if npm is missing), trail and the ego lite browser; ego lite's own installer asks for administrator approval. A step that fails is logged in `%LOCALAPPDATA%\ramharness\setup-deps.log` and does not stop the install. To uninstall, go to Windows Settings → Apps; that also removes it from PATH. The installer is not code-signed yet, so Windows SmartScreen may warn you: choose **More info → Run anyway**.

Add an API key in the app under Settings → Providers (NVIDIA NIM, OpenAI, OpenRouter, Gemini), or run a local model with raminfer or Ollama.

## Install (Linux and macOS, x64 and arm64)

The command line only (the desktop app is Windows only for now):

```sh
gh release download {TAG} --repo suyashkrishangarg/ramharness --pattern install.sh && bash install.sh
```

`install.sh` picks the tarball for your machine, checks its SHA-256 and puts `ramharness` in `~/.local/bin`. Then it installs trail with npm and, on macOS, ego lite (`--no-deps` skips both). On Linux the sandbox needs Bubblewrap (`sudo apt install bubblewrap slirp4netns`).

## Other downloads

- `ramharness_{VERSION}_x64-setup.exe`: the same installer under its versioned name.
- `ramharness-{VERSION}-windows-x64.zip` (+ `.sha256`): the CLI only, for servers and CI. `install.ps1` installs it into the same folder the desktop installer uses.
- `ramharness-{VERSION}-linux-x64.tar.gz`, `-linux-arm64`, `-macos-arm64`, `-macos-x64` (+ `.sha256`): the CLI for Linux and macOS.
- `ramharness-{VERSION}.vsix`: the VS Code extension (`code --install-extension ramharness-{VERSION}.vsix`).
- `SHA256SUMS.txt`: checksums for every file (`sha256sum -c SHA256SUMS.txt`).
