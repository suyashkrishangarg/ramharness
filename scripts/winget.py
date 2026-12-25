"""Writes the winget manifests of a published release, for a pull request to microsoft/winget-pkgs.

    python scripts/winget.py 0.6.2 <folder>
    winget validate <folder>

The hash is GitHub's own of the uploaded installer. Nothing is sent anywhere.
"""

import json
import sys
import urllib.request
from pathlib import Path

REPO = "suyashkrishangarg/ramharness"
ID = "ramyaai.ramharness"
SCHEMA = "1.28.0"


def main() -> None:
    version, folder = sys.argv[1].removeprefix("v"), Path(sys.argv[2])
    with urllib.request.urlopen(f"https://api.github.com/repos/{REPO}/releases/tags/v{version}", timeout=30) as answer:
        release = json.load(answer)
    name = f"ramharness_{version}_x64-setup.exe"
    installer = next(asset for asset in release["assets"] if asset["name"] == name)
    digest = installer["digest"].removeprefix("sha256:").upper()

    def write(kind: str, suffix: str, body: str) -> None:
        text = (
            f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind}.{SCHEMA}.schema.json\n"
            f"PackageIdentifier: {ID}\nPackageVersion: {version}\n{body}ManifestType: {kind}\nManifestVersion: {SCHEMA}\n"
        )
        (folder / f"{ID}{suffix}.yaml").write_text(text, encoding="utf-8", newline="\n")

    folder.mkdir(parents=True, exist_ok=True)
    write("version", "", "DefaultLocale: en-US\n")
    write(
        "installer",
        ".installer",
        f"""InstallerType: nullsoft
Scope: user
InstallModes:
- interactive
- silent
UpgradeBehavior: install
ReleaseDate: {release["published_at"][:10]}
AppsAndFeaturesEntries:
- DisplayName: ramharness
  Publisher: ramharness
  ProductCode: ramharness
Installers:
- Architecture: x64
  InstallerUrl: {installer["browser_download_url"]}
  InstallerSha256: {digest}
""",
    )
    write(
        "defaultLocale",
        ".locale.en-US",
        f"""PackageLocale: en-US
Publisher: ramya ai
PublisherUrl: https://ramyaai.tech
PublisherSupportUrl: https://github.com/{REPO}/issues
PackageName: ramharness
PackageUrl: https://github.com/{REPO}
License: Apache-2.0
LicenseUrl: https://github.com/{REPO}/blob/main/LICENSE
ShortDescription: An open agent for coding and knowledge work, with any model, local or cloud, in a sandbox.
Description: |-
  ramharness runs an AI agent that reads, edits and runs code. It works with local models (on raminfer or
  Ollama) and with cloud models (NVIDIA, Gemini, OpenAI, OpenRouter, or any OpenAI-compatible API).
  Commands run in an operating-system sandbox on Windows 11, and every step is kept in a log you can replay.
Moniker: ramharness
Tags:
- agent
- ai
- cli
- coding
- llm
ReleaseNotesUrl: {release["html_url"]}
""",
    )
    print(f"{ID} {version}: {folder}")


if __name__ == "__main__":
    main()
