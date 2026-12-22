## What's new in v0.4.1

- **The desktop app on a Mac.** For Apple silicon and Intel, macOS 13 or newer, with an installer that brings the app and the command, and with the Mac's own window buttons, menu bar and ⌘ shortcuts. It finds the tools your terminal finds, and it updates itself.
- **The desktop app on Linux.** As a `.deb`, an `.rpm` and an AppImage, for x64 and arm64. It updates itself too.
- **Full access means full access.** In this mode there is no sandbox any more: the agent may use any file, run any command as you, and use the internet, without asking. That goes for `--permission-mode danger-full-access` too, so choose it only when you mean it. It can be chosen in any chat, also while the agent works; before, the choice was refused when new chats started in another mode.
- **"Sandbox only" works.** Choosing it in a chat did nothing.
- **Plans you can read.** A finished plan shows formatted, with **Start** and **Keep planning**. Starting it turns "Plan first" off, and so does choosing another mode.
- **Your message stays when it cannot be sent**, marked "Not sent", with the reason and a button to send it again.
- **You see why it waits.** When a provider asks to wait or does not answer, the app says so and when it tries again, instead of only "Thinking".
- **Chats open again.** A chat no longer needs the default provider's key when it uses another one, and a chat cut off in its first reply no longer disappears from the list.
- **New chats start with the model you picked last.**
- **Pictures follow the model.** After switching to a model that takes images, it gets yours; before, the model the chat began with decided. When a model takes none, the chat says so.
- **You see what you allow.** Asking to use the web or a connector shows the address, the search or what is sent.
- **Commands read as you typed them.** `/review` stays `/review` in the chat instead of turning into a page of instructions, and a command from a new plugin is offered at once.
- **Sign in to connectors in the app.** Web connectors such as Notion and Linear now have their **Sign in** button.
- **VS Code replies are formatted.** Headings, lists, tables and code show as they should, and tool output leaves out ramharness's own bookkeeping lines.
- **Terminal chat.** `/btw` asks something on the side without adding it to the conversation, and `/memory` shows what is remembered. Notes about retries no longer break the screen, long lines break between words, and `--continue` after `/clear` opens the new chat, not the one before it. A connector that does not start says why in plain words.
- **Windows files say who they are.** Each program carries its name, version and publisher, and the installer lists the other tools it adds before it starts.
- **Computer use on a Mac and on Linux.** The agent can see the screen and use the mouse and keyboard there too. A Mac asks for Screen Recording and Accessibility; Linux needs an X11 session, not Wayland.
- **ego lite is gone.** The installers no longer add it, and the `browser` tool and `--browser` are removed. If an earlier version installed ego lite and you do not use it, uninstall it like any other app.
- **A new app icon**, the pixel sprout, and a window that fits small screens.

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

Add an API key in the app under Settings → Providers (NVIDIA NIM, OpenAI, OpenRouter, Gemini), or run a local model with raminfer or Ollama.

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
