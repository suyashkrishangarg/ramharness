## What's new in v0.6.2

This release is about long work: a server the agent starts stays up, and long chats forget less.

**What it starts keeps running**

- **A web server started by the agent stays up after the command.** It used to be stopped without a word, and the agent took that for a crash and tried again, up to 26 times in one test. Now it goes on in the background, where the agent can read its output and stop it.
- **You see it and can stop it.** The desktop app shows what runs in the background above the message box, with a Stop button.
- **Stopping a program by its name no longer stops the agent's own shell** on Linux and macOS.
- **It says when something cannot stay.** In the Linux sandbox every command has a network of its own, so a later command cannot open the page; the agent is told, and does both in one command.
- A command that was stopped says so by name, instead of `exit=-1`.

**Long chats forget less**

- When a long chat is summarized, the files that were changed and read are listed by the program itself. It no longer depends on the model to remember them.
- The reminders in a long turn fit any task, not only bug fixes.

**The first start is clearer**

- The start screen says "Connect a model to start" and tells you which providers are free to try and what their limits are like. The same words stand in Settings, under Providers.

## From v0.6.1, the same day

This release is about what gets in the way: programs the sandbox hid, work that ended without an answer, and settings that were hard to find.

**On 20 real bugs nobody had tuned on**, all with Nemotron 3.5 Super VL 120B, three runs each:

| | v0.6.1 | v0.6.0 | v0.5.0 | OpenCode 2.6.7 | Claude Code 2.1.358 |
|---|---|---|---|---|---|
| Solved, of 60 | 54 | 55 | 53 | 55 | 54 |
| Tokens | 23.7 M | 27.6 M | 23.0 M | 39.0 M | 76.2 M |

All five fix about the same number. ramharness needs 39% fewer tokens than OpenCode for it. One run of Claude Code took 28.1 M; its other 59 took 48.1 M. Against our own older versions this is no clear step: the 14% fewer tokens than v0.6.0 may be luck, and v0.5.0 needed about as few. Every harness ran on the same model, so this does not show how Claude Code does with Claude.

**Commands find what you have**

- **Programs from winget work in the sandbox.** An agent on Windows used to say that ffmpeg was missing when you had installed it.
- **Python environments made by uv work on Linux and macOS.** `.venv/bin/python` ended in "No such file", and the agent went looking for a way around it.
- **No internet is said plainly.** When the sandbox keeps a command offline, the agent hears so at once, does what works without it, and tells you which setting changes it.
- **The desktop app asks right there.** When a command needed the internet, a card offers "Allow and continue".

**It knows when to stop**

- **Tests that pass with the change in are named once per edit,** so the agent replies instead of checking the same thing again.
- **A very long turn ends with an answer.** The last step is kept for a reply that says what was found and what is still open. It used to end in the middle of the work.
- When a test run could not start, the agent is told how your project runs its tests; and at the first failing test, how to tell an old failure from its own.

**The desktop app is easier to find your way in**

- **Providers** is a short list. The box for a key appears when you press Add key.
- **Permissions** starts with what the agent may do in new chats; the folders you trust come after it.
- **An empty library** offers three things to begin with.
- The button for a temporary chat has its name on it.

## Install (Windows 10/11, x64)

Download **[ramharness-setup-x64.exe](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-setup-x64.exe)** and run it. One installer gives you both:

- **the desktop app**, with a Start menu entry;
- **the `ramharness` command** for the terminal (`ramharness chat`), added to your PATH. Open a new terminal after installing.

It installs for your user only into `%LOCALAPPDATA%\ramharness`. Then it installs Node.js (if npm is missing) and trail. A step that fails is logged in `%LOCALAPPDATA%\ramharness\setup-deps.log` and does not stop the install. To uninstall, go to Windows Settings → Apps; that also removes it from PATH. The installer is not code-signed yet ([code signing policy](https://github.com/suyashkrishangarg/ramharness/blob/main/docs/code-signing-policy.md)), so Windows SmartScreen may warn about an unknown publisher: choose **More info → Run anyway**. Installing from PowerShell checks the file's SHA-256 for you instead:

```powershell
gh release download {TAG} --repo suyashkrishangarg/ramharness --pattern install.ps1 --dir $env:TEMP --clobber
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:TEMP\install.ps1" -App
```

Smart App Control, where it is on, blocks every unsigned app, this one too.

Sign in with ChatGPT (Plus or Pro) or add an API key in the app under Settings → Providers (NVIDIA NIM, OpenAI, OpenRouter, Gemini), or run a local model with raminfer or Ollama.

## Install (macOS 13 or newer)

Download the installer for **[Apple silicon](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-macos-arm64.pkg)** (M1 and later) or **[Intel](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-macos-x64.pkg)** and open it. It puts the app in Applications and the `ramharness` command in `/usr/local/bin`, then sets up trail (when Node.js is there) in the background.

Apple has not checked this installer, so macOS stops it the first time: open it once, then go to System Settings → Privacy & Security and choose **Open Anyway**. This command does the same without that step:

```sh
gh release download {TAG} --repo suyashkrishangarg/ramharness --pattern install.sh && bash install.sh --app
```

## Install (Linux, x64 and arm64)

- **Ubuntu 22.04 or newer, Debian 12 or newer:** [x64](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-linux-x64.deb) · [arm64](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-linux-arm64.deb). Open the file, or `sudo apt install ./ramharness-linux-x64.deb`.
- **Fedora:** [x64](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-linux-x64.rpm) · [arm64](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-linux-arm64.rpm). `sudo dnf install ./ramharness-linux-x64.rpm`.
- **Others:** the AppImage, [x64](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-linux-x64.AppImage) · [arm64](https://github.com/suyashkrishangarg/ramharness/releases/download/{TAG}/ramharness-linux-arm64.AppImage). Make it executable and open it. It is the app alone.

The `.deb` and `.rpm` bring the app, the `ramharness` command and Bubblewrap, which the sandbox needs. `install.sh --app` (above) picks the right one and sets up trail. The tray icon needs a desktop that shows tray icons (GNOME needs an extension), and the quick question's keys work on X11 only.

## Install the command only (Linux and macOS)

```sh
gh release download {TAG} --repo suyashkrishangarg/ramharness --pattern install.sh && bash install.sh
```

It picks the tarball for your machine, checks its SHA-256 and puts `ramharness` in `~/.local/bin`. Then it installs trail with npm (`--no-deps` skips it). On Linux the sandbox needs Bubblewrap (`sudo apt install bubblewrap slirp4netns`).

## Other downloads

- `ramharness_{VERSION}_x64-setup.exe`: the same installer under its versioned name.
- `ramharness-{VERSION}-windows-x64.zip` (+ `.sha256`): the CLI only, for servers and CI. `install.ps1` installs it into the same folder the desktop installer uses.
- `ramharness-{VERSION}-linux-x64.tar.gz`, `-linux-arm64`, `-macos-arm64`, `-macos-x64` (+ `.sha256`): the CLI for Linux and macOS.
- `ramharness-macos-arm64.dmg`, `-x64`: the Mac app by itself, to drag into Applications.
- `ramharness_{VERSION}_macos-arm64.app.tar.gz`, `-x64`: the Mac app that `install.sh --app` and the app's own updates use.
- `ramharness-{VERSION}.vsix`: the VS Code extension (`code --install-extension ramharness-{VERSION}.vsix`).
- `SHA256SUMS.txt`: checksums for every file (`sha256sum -c SHA256SUMS.txt`).
