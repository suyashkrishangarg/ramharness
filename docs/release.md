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
3. Commit, then push a matching tag: `git tag v0.4.1 && git push origin v0.4.1`.

The workflow builds:

- On Windows (`scripts/release-assets.ps1 -RequireUpdater`): the CLI zip, the desktop installer
  (twice: versioned, and as `ramharness-setup-x64.exe`), the installer's updater signature
  (`.sig`), `latest.json`, the `.vsix`, and `install.ps1`.
- On Linux and macOS, x64 and arm64 (`scripts/package-release.sh`): a CLI tarball each.
- The Intel Mac files are built on Apple silicon (`RAM_TARGET=x86_64-apple-darwin`), which takes about
  half the time. The `intel-mac` job then installs and opens the app on a real Intel Mac; nothing is
  published if that fails.
- On macOS, arm64 and x64 (`scripts/package-desktop-macos.sh`): the desktop app as an
  installer (`.pkg`, from `scripts/macos-pkg/`: the app and the command), as a `.dmg`, and as an
  `.app.tar.gz` with its updater signature, which is added to `latest.json`.
- On Linux, x64 and arm64 (`scripts/package-desktop-linux.sh`): the desktop app as a `.deb`, an `.rpm`
  and an AppImage, each with its updater signature.
- Then `SHA256SUMS.txt` over everything, with `install.sh` added. It publishes these as the latest
  release.

To try a release without publishing: `gh workflow run release -f tag=v0.4.1 -f dry_run=true`. The
files are attached to the run. Or run `scripts/release-assets.ps1` locally: the files land in
`dist/release/`. Without the key it builds the installer with no updater files and warns.

When that run is green, push the tag on the same commit. The release then publishes exactly its
files, without building them again, which takes a minute or two.

## After publishing

- The desktop app finds the new `latest.json` the next time it starts (a quiet check after 8 s) or
  on Settings → About → Check for updates.
- `ramharness update` and the daily check in `ramharness chat` follow `releases/latest`.
- The VS Code extension checks once a day and offers the new `.vsix`.
- Update the website (ramyaai.tech): the version and what is new.

## Code signing

Nothing is signed with a certificate that Windows or macOS knows yet. The updater's signature
(above) is a different one: it proves an update to the app itself, not to the system. Without a
known signature:

- **Windows SmartScreen** warns about an unknown publisher: More info → Run anyway.
- **Windows Smart App Control**, where it is on, blocks the app, and there is no "run anyway". It
  lets an app run when Microsoft knows it or when a trusted certificate signed it
  ([overview](https://learn.microsoft.com/windows/apps/develop/smart-app-control/overview)).
- **macOS Gatekeeper** refuses the first start of an app downloaded with a browser, until System
  Settings → Privacy & Security → Open Anyway. `install.sh --app` downloads it without a browser
  and checks its SHA-256, so macOS does not ask.

Each program carries its name, version and publisher (Properties → Details). `install.ps1 -App`
downloads the installer without a browser and checks its SHA-256, so SmartScreen does not ask. Smart
App Control still does.

### Windows, free: SignPath Foundation

SignPath signs open-source projects at no cost, in its own name
([conditions](https://signpath.org/terms)), and decides about each project. Smart App Control accepts
a trusted certificate; SmartScreen may go on warning until enough people have run the file.

Ready: an OSI licence in the repository's root, the [code signing policy](code-signing-policy.md), the
[privacy policy](https://ramyaai.tech/ramharness/privacy), product details in both programs, a notice
before the installer adds other programs, an uninstaller, and builds made only by GitHub Actions.

Still open: SignPath looks at a project's reputation, and does not sign tools that get around the
security of the system they run on. ramharness does the opposite, but it does run commands, so say in
the application that the sandbox and the approvals limit what the agent may do.

1. The owner turns on two-factor sign-in on GitHub and applies at <https://signpath.org/apply>.
2. Once accepted, the release workflow sends `ramharness.exe` and `ramharness-desktop.exe` to be
   signed first, then the installer around them, and only then makes the updater's signature: it
   covers the installer's bytes, which signing changes.
3. The owner approves each signing request, and the policy page gets SignPath's credit line.

### Windows, free: a false alarm

If Defender names a threat in a release (that is more than "unknown publisher"), send the file to
<https://www.microsoft.com/wdsi/filesubmission> as "Software developer". It needs a Microsoft account.

### Windows, paid

An OV certificate costs about $150 to $300 a year. Azure Artifact Signing costs about $10 a month,
but a person can use it only from the USA or Canada, and an organization only from there, the EU or
the UK. Neither stops SmartScreen's warning on the first day, and neither does a dearer EV
certificate.

### macOS

Only an Apple Developer Program membership ($99 a year) removes Gatekeeper's question. The build is
ready for it. Add these repository secrets, and `scripts/package-desktop-macos.sh` signs the app
and has Apple notarize it:

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE` | the "Developer ID Application" certificate as a `.p12`, in base64 |
| `APPLE_CERTIFICATE_PASSWORD` | the password of the `.p12` |
| `APPLE_ID`, `APPLE_PASSWORD` | the Apple account and an app-specific password for it |
| `APPLE_TEAM_ID` | the team's id |

Until then the app is signed "ad hoc", for one build at a time. macOS may therefore ask again after
an update whether ramharness may read its keys from the Keychain.
