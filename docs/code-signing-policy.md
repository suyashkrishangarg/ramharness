# Code signing policy

**Status:** releases are not signed with a code signing certificate yet. The
[SignPath Foundation](https://signpath.org/), which signs open-source projects for free, turned our application down in
December 2026. How to check a download without a signature is below.

## How a release is made

- The `release` workflow on GitHub Actions builds every file from a version tag in this repository.
  Nobody uploads a file by hand.
- `SHA256SUMS.txt` in each release lists every file's SHA-256. `install.ps1` and `install.sh` check it
  before they install.
- The desktop app's own updates carry a separate signature, and the app refuses one that does not
  match its built-in key.

## Who does what

- Committers and reviewers: [suyashkrishangarg](https://github.com/suyashkrishangarg). A change from
  anyone else goes through a reviewed pull request.
- Approver: [suyashkrishangarg](https://github.com/suyashkrishangarg) approves every release that is
  to be signed.
- Only files built from this repository are signed.

## Privacy

ramharness sends what you ask it to work on to the model provider you choose, and checks GitHub for a
newer version. It has no account and no telemetry. The full text:
[privacy policy](https://ramyaai.tech/ramharness/privacy). The installer also sets up Node.js
and trail, which other people make and which have their own policies.

## Report a problem

Open an [issue](https://github.com/suyashkrishangarg/ramharness/issues) if a file does not match its
checksum or a security tool names a threat in it.
