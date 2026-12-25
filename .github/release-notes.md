## What's new in v0.6.0

This release is about work you can rely on: more bugs fixed for good, and texts whose figures and claims are checked.

**On 16 real bugs nobody had tuned on**, all with Nemotron 3.5 Super VL 120B, one run each:

| | ramharness | OpenCode 2.6.7 | Claude Code 2.1.358 |
|---|---|---|---|
| Solved | 15 | 12 | 12 |
| Tokens | 14.6 M | 18.6 M | 25.5 M |
| Time | 2 h 12 min | 3 h 15 min | 2 h 30 min |

**On four new writing tasks** (a summary, a survey, an incident report, a memo), three runs each, a model from another maker scored the texts without knowing whose they were: ramharness 8.4 of 10, OpenCode 7.0, Claude Code 6.6.

Every harness ran on the same model with the same files and words. This does not show how Claude Code does with Claude. On everyday tasks with a right or wrong answer ramharness and OpenCode are level. [All numbers, and where we do not lead](https://github.com/suyashkrishangarg/ramharness/blob/main/docs/benchmarks.md).

**Texts that are checked**

- **Figures need a source.** When a report holds numbers that are in no file and no output the agent saw, it is told which, and calculates them before you read them. It is a safety net, not a proof: a small model corrected the totals of its sales report each time it was asked, but still named the wrong best month in one of five. Over four tasks as many texts passed with the check as without (38 and 39 of 48).
- **Big claims are checked.** "In every month", "the lowest", "despite fewer sales": such sentences are named once, and the agent holds them against the data.
- **It knows how long its text is,** so "at most 150 words" needs no second try.
- **A question gets a whole answer:** each thing you asked, with the code, output or line that shows it. Replies about changes stay short.

**Fewer detours in code**

- **A search for a function shows the function.** When there are only one or two definitions, their code comes with the result.
- **A long file opens as its outline,** and the agent reads the part it needs.
- It is told when pytest is missing, and does not mistake its own scratch scripts for changes that need tests.
- `shell` or `bash` is understood as the shell this computer has.

**It sees what it made**

- **Web pages** it writes are opened in your browser out of sight, without internet, and the agent hears about script errors, missing files, empty pages and animations that do not move. `RAMHARNESS_PAGE_CHECK=0` turns this off.
- **Pictures, videos and 3D models** a command makes are measured: size, length, sound, whether a part is closed.
- **PowerPoint files can be changed,** not only made: replace text and notes, add, move and remove slides, with the look kept.

**When a provider has a bad day**

- If it cannot take pictures for a while, the agent is told and goes on without them, instead of failing.

## From v0.5.0, the day before

We put ramharness next to other coding agents, gave all of them the same model and the same work, and fixed whatever cost it a step.

**On 23 real bugs we had not tuned on**, all with Nemotron 3.5 Super VL 120B:

| | ramharness | OpenCode 2.6.7 | Claude Code 2.1.358 |
|---|---|---|---|
| Solved | 16 | 15 | 13 |
| Tokens | 16.0 M | 22.6 M | 29.3 M |
| Time | 1 h 56 min | 2 h 49 min | 3 h 03 min |

On 14 everyday tasks with four models, it got as many right as OpenCode (47 of 56; Claude Code 42) with 1.6 M tokens against 4.1 M and 6.9 M.

This compares the harnesses on one model. It does not show how Claude Code does with Claude, and one bug more or less is luck. [All numbers, and where we do not lead](https://github.com/suyashkrishangarg/ramharness/blob/main/docs/benchmarks.md).

**Less wasted work**

- **It knows how your project runs its tests.** When the project's own files say so (`tox.ini`, `package.json`, a Makefile, `bin/test`), the agent is told at the start instead of guessing.
- **It stops when it is done.** After eight steps without an edit it is reminded that it may answer, and a check that already passed is not repeated in other words.
- **It does not explain a failing test away.** One that passed before its change counts against the change.
- **An edit that breaks a file says so at once,** also without a language server.
- **A wrong folder is an error with the nearest right one,** not "nothing found".
- **Your environment reaches its commands.** Variables such as `PYTHONPATH`, `VIRTUAL_ENV` and `JAVA_HOME` do, keys never do. Name others in `RAMHARNESS_SANDBOX_ENV`.
- **Rarely used tools load only when needed.** Every request is about 930 tokens smaller.
- **Old thinking is kept short.** Long thoughts from earlier steps go back to the model as their conclusion, not in full.
- **It knows which programs you have,** so it does not ask first.
- **PowerShell tables are no longer lost** when the last command of a script fails.
- Everyday Unix commands work in PowerShell: `ls -la`, `mkdir -p a b`, `rm -rf a b`, `a || b`, `grep -A 3`.

**Better at everything that is not code**

- **Long web pages can be searched.** The agent looks for a phrase and gets the passages that hold it, instead of reading the page part by part.
- **Excel files read right.** Every row shows its cell name, so formulas point at the right rows, and dates show as dates.
- **Reports and letters stay with their sources.** The agent is told to check each claim against them, and to add no fact or promise of its own.
- **Word files can be changed like any other file.** The agent edits the text it read, in one step, and fonts, tables and headers stay as they were.

**A new look for the desktop app**

- One clear typeface, and page titles you can read at a glance.
- **Everything about a message is in its box:** the folder, what the agent may do, and the model.
- The new chat page is a message box over a landscape that ends in a sunset at night.
- Lists of steps no longer show every blink of thought, the plugin list is easier to scan, and scheduled tasks start from cards.

**New things it can do**

- **Answer a command that asks something.** It can type into a command that is running.
- **Skills can run on their own.** A skill with `context: fork` works in the background as a subagent and brings back its result.
- **One small program instead of many calls.** With two or more MCP tools, a model can write a program that calls them and get only the result.
- Thinking stays with its steps in later messages, which providers such as DeepSeek ask for.
- `ramharness exec` ends as soon as the answer is there, even when a background command is still running.

## From v0.4.15, the day before

We read how OpenCode, Codex and Claude Code work and closed the gaps we found.

**The agent does not give up**

- **A reply that was cut goes on.** When a model reaches its output limit or the connection breaks in the middle, it is asked for the rest, up to three times in a row, and you get the whole answer. Before, the turn ended with half of it, or failed.
- **More patience with providers.** One that cannot be reached is tried for about 30 seconds instead of 3.
- **Small mistakes in tool calls are repaired,** such as a number sent as text, instead of costing another step.
- **A slow command is not stopped at its time limit.** It goes on in the background, for up to ten minutes, and the agent can wait for it.

**Nothing long is lost**

- **Long outputs are kept whole** in a file on your computer for seven days. The agent sees the start and the end, and searches the file for the rest instead of running the command again.
- **Better summaries of long chats.** When the provider still has the chat in its cache, the summary is written from all of it, and it says which background commands are running.
- Searches in a large project can list just the files that match, with a count for each, which costs far fewer tokens.
- An `AGENTS.md` or `CLAUDE.md` in a subfolder is read when the agent first opens a file there.

**Fewer questions**

- **The agent searches the web without asking,** in every mode, and opens the pages its search found. Any other page is still asked about, and commands have no internet until you allow it. To be asked about searches again, add `"ask": ["WebSearch"]` to your permissions.
- Commands can read, not change, the long outputs kept for their own project.

**MCP servers**

- Pictures they return are shown to models that take images, their own instructions reach the model, and tools they add or remove appear at your next message.
- **A server that stops is started again** at its next call, and you no longer lose its tools for the rest of the chat. One that keeps stopping is left alone for longer each time.
- A call may take ten minutes, or what you set as `"timeout"` (in milliseconds) for that server.

## From v0.4.14, earlier the same day

- **More places to search.** Web search still needs no key. You can now add TinyFish, Jina, Tavily or Firecrawl for when the free ones fail, each with a free allowance: Settings, Providers, Web search, or `ramharness keys add tinyfish`. `RAMHARNESS_SEARCH` sets your own order.
- **Pages that need JavaScript can be read.** When a page arrives almost empty, it is opened with Jina Reader, without a key. Only the page's address goes to Jina, and never a private one. `RAMHARNESS_READER=off` turns it off.
- **Search keys stay out of the agent's commands,** as the keys of your models already did.

## From v0.4.13, earlier the same day

- **Web search works again.** DuckDuckGo had begun to ask for a captcha after a few searches. Searches now go to Exa's public search for agents first, with DuckDuckGo behind it. You still need no key. Your search words go to Exa; nothing else does.
- **PDFs on the web can be read**, such as court orders, circulars and papers, and Word, Excel and PowerPoint files too.
- **ChatGPT plans:** the requests of a chat now say which chat they belong to, so ChatGPT can reuse what it has already read. This should make long chats faster and use less of your plan.
- The Preview and Code switch in the artifacts panel stays in one row beside a long title.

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
