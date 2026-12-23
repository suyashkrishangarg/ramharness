#!/usr/bin/env python3
"""Sets the version of every part of ramharness: python scripts/set-version.py 0.5.0

Only our own packages change. A plain search and replace also hits packages from others that
happen to have the same number, which breaks the lock files.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATE = r'name = "(?:ram|ramharness)-[a-z]+"\s+version = '
TOP = r'\A\{[^{]*?"version": '
FIRST = r'\A.*?"packages": \{\s*"": \{[^{]*?"version": '

# What stands before each version.
PLACES = [
    ("engine/Cargo.toml", r"\[workspace\.package\][^\[]*?\bversion = "),
    ("engine/Cargo.lock", CRATE),
    ("desktop/src-tauri/Cargo.toml", r"\[package\][^\[]*?\bversion = "),
    ("desktop/src-tauri/Cargo.lock", CRATE),
    ("desktop/src-tauri/tauri.conf.json", TOP),
    ("desktop/package.json", TOP),
    ("desktop/package-lock.json", TOP),
    ("desktop/package-lock.json", FIRST),
    ("ide/vscode/package.json", TOP),
    ("ide/vscode/package-lock.json", TOP),
    ("ide/vscode/package-lock.json", FIRST),
]


def main() -> None:
    if len(sys.argv) != 2 or not re.fullmatch(r"\d+\.\d+\.\d+", sys.argv[1]):
        sys.exit(__doc__)
    texts = {name: (ROOT / name).read_bytes().decode("utf-8") for name, _ in PLACES}
    for name, before in PLACES:
        texts[name], count = re.subn(
            rf'({before})"\d+\.\d+\.\d+"', rf'\g<1>"{sys.argv[1]}"', texts[name], flags=re.S
        )
        if not count:
            sys.exit(f"{name}: no version found; nothing was changed")
        print(f"{name}: {count}")
    for name, text in texts.items():
        (ROOT / name).write_bytes(text.encode("utf-8"))


if __name__ == "__main__":
    main()
