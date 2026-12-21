# ADR 0055: Updates for the desktop app, the CLI and the VS Code extension

Status: Accepted, 21 December 2026.

## Context

Until v0.3.2 nothing told a user that a newer release was out. Each part had to be downloaded
again by hand: the installer, the CLI zip or tarball, the `.vsix`.

The repository is public, so `releases/latest` and its files can be downloaded without a token.
`https://github.com/<repo>/releases/latest` answers with a redirect to `/releases/tag/<tag>`.
That needs no API call and is not rate-limited like `api.github.com`.

Code signing (Authenticode) is a separate question. It is still open (PROGRESS.md §21); the
SignPath Foundation signs open-source projects for free, and this public repository meets its
basic conditions as it is. This ADR only makes sure that what an update installs is the file the release built.

## Decision

**Desktop app: the Tauri updater** (`tauri-plugin-updater`, `tauri-plugin-process`).

- `tauri.conf.json` sets `createUpdaterArtifacts: true` and the updater's Ed25519 public key. Its
  endpoint is `releases/latest/download/latest.json`. The installer runs in `passive` mode: a
  progress bar and no questions.
- `scripts/release-assets.ps1` signs the installer when `TAURI_SIGNING_PRIVATE_KEY` (and
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) are set. It copies the `.sig` file into the release and
  writes `latest.json`: version, date, and the URL and signature of this tag's versioned
  installer. The release workflow passes the two repository secrets and `-RequireUpdater`, so a
  release cannot ship without an update. Locally, without the key, the installer is built without
  updater files and the script warns.
- The app checks quietly 8 seconds after it starts and on "Check for updates" in Settings → About.
  A found update downloads in the background. A note in the sidebar then says "Version X is
  ready" with "Restart to update". While any chat has a turn running, the button says "After this
  turn" and is disabled: installing closes the app, and the engines with it. Nothing else
  interrupts the user. A failed quiet check stays quiet; a failed manual check says why.
- The NSIS hook skips `setup-deps.ps1` when the installer runs as an update (`$UpdateMode` is 1),
  so an update takes seconds. It still puts the engine on PATH.
- About shows the app's real version (`getVersion()`), not a hard-coded one.

**CLI: `ramharness update [--check]`** (`ram-cli/src/update.rs`).

- The newest tag comes from the `releases/latest` redirect. `--check` only reports.
- `update` downloads the platform's archive (`ramharness-<v>-windows-x64.zip`, or
  `-linux|macos-x64|arm64.tar.gz`) and its `.sha256`, and refuses on a mismatch. It unpacks with
  the system `tar` (on Windows `%SystemRoot%\System32\tar.exe`, which reads zip files). The new
  binary must start and report the new version (`version --json`).
- Replacement: the new binary is copied next to the old one, then renamed into place. On Windows
  the running `.exe` is first renamed to `.old`, because a running program can be renamed but not
  overwritten. A failed step puts the old binary back. The `.old` file is removed on the next run.
- It refuses to replace a copy that came with the desktop app (`ramharness-desktop.exe` beside
  it), which the app updates, or a build in a cargo `target/debug|release` folder.
- `chat` checks at most once a day, in the background, and shows one line when a newer release
  is out. The answer is cached in `~/.ramharness/update-check.json`, together with the URL it came
  from. `RAMHARNESS_NO_UPDATE_CHECK=1` turns the check off. `RAMHARNESS_UPDATE_URL` points both
  commands at a fork or a test server.

**VS Code extension.** It is on no marketplace, so VS Code cannot update it. Once a day (the
setting `ramharness.checkForUpdates`, on by default), or with "ramharness: Check for Updates", it
reads the same redirect. If the release is newer than the extension, it offers Install, Release
notes, or Skip this version. Install downloads the release's `.vsix` and checks it against the
release's `SHA256SUMS.txt`, installs it with `workbench.extensions.installExtension`, and offers a
reload. Publishing to Open VSX (free) and the Visual Studio Marketplace (free, needs an Azure
DevOps publisher) would let editors update it on their own. That needs the owner's accounts and is
left for later.

## Consequences

- The updater's private key is a release secret. Losing it means users have to reinstall once by
  hand, because the app trusts only the public key it shipped with. Leaking it lets someone who
  can also publish to the repository's releases push an update. The key lives outside the
  repository; docs/release.md says how to store it.
- Updates are checked against GitHub over HTTPS. The `.sig` (desktop) and SHA-256 (CLI, VS Code)
  protect against a corrupted download. They do not protect against a compromised release
  publisher: the CLI and VS Code checksums come from the same release.
- Releases before v0.3.3 do not have the updater; users of v0.3.2 update by hand once.
