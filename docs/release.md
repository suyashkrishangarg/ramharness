# Making a release

The `release` workflow (`.github/workflows/release.yml`) builds and publishes every file a user
downloads. This page covers what it needs and how to run it.

## One-time setup: the updater's signing key

The desktop app installs an update only if the installer is signed with the key whose public half
is in `desktop/src-tauri/tauri.conf.json` (`plugins.updater.pubkey`; ADR 0055). Since v0.3.3 the
workflow fails without the private half.

Add two repository secrets (Settings → Secrets and variables → Actions → New repository secret):

| Secret | Value |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | the whole contents of the private key file |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | its password |

With the GitHub CLI, from the machine that holds the key:

```powershell
gh secret set TAURI_SIGNING_PRIVATE_KEY --repo suyashkrishangarg/ramharness < "$env:USERPROFILE\.tauri\ramharness-updater.key"
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo suyashkrishangarg/ramharness < "$env:USERPROFILE\.tauri\ramharness-updater.password"
```

Keep a copy of both files somewhere safe, such as a password manager. Do not commit them. If the
key is lost, the app's updater cannot accept a new key. Generate a new pair
(`npx tauri signer generate -w <file>`), put the new public key in `tauri.conf.json`, and expect
users of older versions to download that release by hand once.

## Each release

1. Set one version in `engine/Cargo.toml` (and `Cargo.lock`), `desktop/package.json` (and its
   lock), `desktop/src-tauri/Cargo.toml` (and its lock), `desktop/src-tauri/tauri.conf.json` and
   `ide/vscode/package.json` (and its lock). `scripts/release-assets.ps1` refuses to run when they
   differ.
2. Write the release's section in `.github/release-notes.md`.
3. Commit, then push a matching tag: `git tag v0.4.0 && git push origin v0.4.0`.

The workflow builds:

- On Windows (`scripts/release-assets.ps1 -RequireUpdater`): the CLI zip, the desktop installer
  (twice: versioned, and as `ramharness-setup-x64.exe`), the installer's updater signature
  (`.sig`), `latest.json`, the `.vsix`, and `install.ps1`.
- On Linux and macOS, x64 and arm64 (`scripts/package-release.sh`): a CLI tarball each.
- Then `SHA256SUMS.txt` over everything, with `install.sh` added. It publishes these as the latest
  release.

To try a release without publishing: `gh workflow run release -f tag=v0.4.0 -f dry_run=true`. The
files are attached to the run. Or run `scripts/release-assets.ps1` locally: the files land in
`dist/release/`. Without the key it builds the installer with no updater files and warns.

## After publishing

- The desktop app finds the new `latest.json` the next time it starts (a quiet check after 8 s) or
  on Settings → About → Check for updates.
- `ramharness update` and the daily check in `ramharness chat` follow `releases/latest`.
- The VS Code extension checks once a day and offers the new `.vsix`.
- Update the website (ramyaai.tech): the version and what is new.

## Code signing

The installer and binaries are not Authenticode-signed yet, so Windows SmartScreen warns on first
run. The SignPath Foundation signs open-source projects for free. This repository meets its basic
conditions as it is (public, with an OSI license), and SignPath reviews each application. Applying
is an owner decision (PROGRESS.md §21).
