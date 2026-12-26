## What's new in v0.9.0

**Long jobs**

- **A job ends when the work is done.** Until now a turn stopped after 200 steps, finished or not. Now it may take thousands.
- **Very long jobs sum up their oldest steps** and go on, so each step stays small. What you wrote meanwhile is kept word for word.
- **What it had to read twice stays.** To save tokens, old file contents are cleared. In long jobs more than half of all reads fetched such a file again. A file that was needed again now stays longer.
- **A server you asked for keeps running.** The agent used to tidy it away before it replied.

**Undo and safety**

- **Undo works on every computer.** It needed git; now it needs nothing, and it is quicker. Copies from before the update still work.
- **It notices when a command destroys something.** Some programs delete or empty a file nobody asked them to: opening a database can remove its journal. If a file is gone and the command did not name it, the agent is told and gets a copy to put back.

**Models**

- **It finds out whether a model can see pictures.** It used to go by the model's name, and many new models that see were treated as blind. Now an unknown model is asked once, and the answer is kept.

**Linux**

- **Computer use on Wayland.** The agent can now see the screen and use the mouse and keyboard on Wayland too, not only on X11. GNOME and KDE ask you first: turn on "Allow Remote Interaction" and choose Share. Tried on GNOME and Sway; KDE should work the same way and is not tried yet. Letters that are not on your keyboard may be left out on GNOME and KDE.

**Fixed**

- A search for files with a pattern like `./src/*.rs` found nothing. A pattern may now also start from the folder that is searched, or be a whole path.
- **A busy disk no longer stops a job from starting.** Opening the list of your sessions could take minutes then, and the job ended before it began.
- **"Nothing found" is no longer called an error.** When a search in the terminal had no match, the agent was told its command had failed, and tried again.

## What we measured

All three programs ran the same model, Nemotron 3.5 Super VL 120B, on the same tasks, once each. This does not show how Claude Code does with Claude, the model it is made for.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Aider's 34 Python exercises, two tries: solved | **27** | 23 | 25 |
| The same at the first try | 9 | **12** | 9 |
| Tokens for them | **6.4 M** | 8.7 M | 28.7 M |
| Twelve new terminal tasks: solved | **7** | 6 | **7** |
| Tokens for them | **11.5 M** | 21.2 M | 20.1 M |

Fewer tokens in both. The differences in solved tasks are small enough to be chance. The builds were from shortly before this release. Every number, and where ramharness does not lead: [benchmarks](https://github.com/suyashkrishangarg/ramharness/blob/{TAG}/docs/benchmarks.md).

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
