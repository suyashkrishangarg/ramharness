## What's new in v0.8.0

This release makes long jobs cheaper, and asks less about web sites.

**Long jobs use fewer tokens**

- **Old steps are cleared fully.** Every step sends the conversation to the model again. Until now only old command output was cleared; files the agent had written and rewritten, and its old thinking, stayed. Now they go too, while the newest work stays. The session log still keeps everything.
- **It says when a write changes nothing.** In one run the agent sent the same file five times because it was told "written" each time.
- **Fixed:** in a step with several calls, a later edit could start before a command that was still waiting. Calls that depend on each other now run in order.

**Less asking about web sites**

- **A site you name is opened without a question**: write its address, or the name of one of nine well-known sites such as Amazon, OLX or Flipkart. Addresses in files, in scheduled tasks and in messages of more than 1,000 characters do not count.
- **A yes to one page covers reading the rest of that site** in the chat.
- Ordering and paying still ask every time, in every mode. Sending and deleting ask in every mode but full access.
- The card that hands the browser to you has one Skip button, not two.

**What we measured**

ramharness before and after, with the same model (Nemotron 3.5 Super), on long tasks of Terminal-Bench 2 that we had studied while making the change. Few runs, so read them as a direction.

| Tokens | Before | v0.8.0 |
|---|---|---|
| Edit a million lines with Vim macros (solved each time) | 1.6 M, 5.9 M, 1.0 M | 0.7 M, 0.2 M, 1.3 M, 2.7 M |
| Write a program for a terminal (solved each time) | 0.42 M, 0.25 M, 0.14 M | 0.12 M, 0.06 M, 0.13 M |
| Modernise a COBOL program (solved each time) | 0.15 M, 0.24 M, 0.13 M | 0.22 M, 0.23 M, 0.15 M |
| Write a MIPS interpreter (not solved in its hour) | 13.7 M | 10.5 M |
| Draw a picture again in C (not solved in its hour) | 5.7 M | 3.8 M |

Shorter work is as before: of 22 small everyday jobs 21 were right (20 before) for about as many tokens, and a set of 14 real bugs gave 11 fixes, not 12. The one bug lost had failed in 10 of 11 earlier runs.

Against OpenCode and Claude Code, the version before this one solved 11 of 15 terminal tasks, OpenCode 10 and Claude Code 11, and it did not lead on tokens there. More in [the benchmarks](https://github.com/suyashkrishangarg/ramharness/blob/main/docs/benchmarks.md).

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
