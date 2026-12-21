## What's new in v0.3.3

- **Updates.** The desktop app checks for a new version when it starts and downloads it quietly; **Restart to update** appears in the sidebar and waits until no turn is running. Settings → About has **Check for updates**. In the terminal, `ramharness update` installs the newest release (`--check` only looks), after checking its SHA-256, and `ramharness chat` mentions a new version once a day (`RAMHARNESS_NO_UPDATE_CHECK=1` turns that off). The VS Code extension offers the new `.vsix` once a day. Updates to the desktop app are signed, and the app installs only an update signed with the project's key. This release is the first that can update itself: from v0.3.2, install it by hand once.
- **Today's date.** The agent is told the weekday, date, local time and time zone, so it stops answering with a date from its training.
- **Cut-short replies.** When a reply stops at the model's output limit, or is filtered, the TUI, desktop and VS Code say so.
- **Generative UI fixes.** Link buttons in generated interfaces open their link, and an interface that could not be drawn says why under the reply.
- **Smaller fixes.** A cancelled turn's queued message no longer leaks into the next turn. Clicking a starter prompt fills and focuses the message box. In the sandbox, Windows PowerShell no longer fails when the machine's module path includes a folder the sandbox cannot read, and Homebrew's git works on macOS.

## Install (Windows 10/11, x64)

Download **[ramharness-setup-x64.exe](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-setup-x64.exe)** and run it. One installer gives you both:

- **the desktop app**, with a Start menu entry;
- **the `ramharness` command** for the terminal (`ramharness chat`), added to your PATH. Open a new terminal after installing.

It installs for your user only into `%LOCALAPPDATA%\ramharness`. Then it installs Node.js (if npm is missing), trail and the ego lite browser; ego lite's own installer asks for administrator approval. A step that fails is logged in `%LOCALAPPDATA%\ramharness\setup-deps.log` and does not stop the install. To uninstall, go to Windows Settings → Apps; that also removes it from PATH. The installer is not code-signed yet, so Windows SmartScreen may warn you: choose **More info → Run anyway**.

Add an API key in the app under Settings → API keys (NVIDIA NIM, OpenAI, OpenRouter, Gemini), or run a local model with raminfer or Ollama.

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
