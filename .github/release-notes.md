## What's new in v0.3.2

- **Undo a turn in VS Code.** A turn that changed files has an **Undo changes** button that puts them back as they were before it. The desktop app's undo now works while the chat is open, too.
- **A browser on your own computer.** The new `browser` tool drives [ego lite](https://github.com/citrolabs/ego-lite), a Chromium browser made for agents, where you may already be signed in. Each use is asked about unless you allow it. On in the desktop app (Settings → Browser); `--browser` in the CLI.
- **The installer sets up the extras.** After installing ramharness it installs Node.js (if npm is missing), [trail](https://www.npmjs.com/package/@trailhq/trail-code), and ego lite. ego lite's installer asks for administrator approval once, and opens its short onboarding the first time.
- **Linux and macOS.** The CLI now ships for Linux and macOS, x64 and arm64, with `install.sh`.
- **Scheduled prompts in `ramharness chat`.** A job that fires while chat is open shows as its own turn.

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
