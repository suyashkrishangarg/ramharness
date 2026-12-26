## What's new in v0.7.0

This release gives the agent a browser of its own, and lets it work on until a job is really done.

**A browser of its own**

- **It uses web sites as you would**: it searches a shop, compares prices, fills in forms, looks for hotels and flights and puts things in the cart. When we tried it, it found the cheapest well-rated kettle on amazon.in, put it in the cart and turned down the extra warranty, and it compared one pair of headphones across three Indian shops.
- **"Order me this book from amazon.in" works**: it finds the right edition, puts it in the cart, opens the checkout and asks you to sign in.
- **It never orders or pays by itself.** Before a button that orders, pays or books, you see what, from whom and for how much, and only your yes presses it, in every mode.
- **Passwords, codes and cards stay with you.** You type them in the browser window; the agent does not see them.
- It is the Chrome, Edge, Brave or Chromium you have, with a profile of its own, so your daily browser is not touched. The app asks once for each site. You can turn it off under Permissions.
- Some sites do not let any program in. It does not trick them or solve captchas: it says so, or uses another source.

**Work that goes on until it is done**

- **`/goal` and a task**: the agent works until its checks pass and a second look at the files finds nothing missing. It waits out an outage and keeps the computer awake, and at the end it says honestly whether it finished. In the terminal: `ramharness run --check "npm test" "..."`.
- In our test of a long job it made no mistake with a goal and one without, for about twice the tokens.

**Less asking**

- In a chat without a folder, commands in the sandbox run without a question.
- On Linux, a web page the agent serves in the sandbox opens in your own browser at the usual address.

**What ten ordinary jobs taught us**

- Workbooks are read with their cell addresses, so formulas land in the right column, and it says when a formula uses an empty cell.
- Files it makes can be opened by other programs, and commits carry your name.
- `ramharness "fix the tests"` works, `ramharness run` prints readable lines, and a long command may take hours.
- It is now told to copy a database or a damaged file before it opens it, and to say when something it needs is blocked or gone. In our test that helped three times out of four.
- When an update of the app fails, it says so and offers to try again.

**How it compares**

OpenCode and Claude Code did the same work with the same model (Nemotron 3.5 Super). Claude Code is made for Claude models, so this does not show how it does with Claude.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| 26 hard bugs solved (measured with v0.6.2) | **15** | 12 | 11 |
| Tokens for them | **41.6 M** | 78.8 M | 73.0 M |
| Small everyday jobs right, of 22 | 20 | 20 | 20 |
| Time and tokens a job | **36 s, 20.5 k** | 45 s, 33.3 k | 41 s, 70.1 k |

Fewer tokens is well shown. Three or four bugs more is a good sign and no proof. More in [the benchmarks](https://github.com/suyashkrishangarg/ramharness/blob/main/docs/benchmarks.md).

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
