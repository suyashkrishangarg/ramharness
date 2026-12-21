#!/usr/bin/env bash
# Installs ramharness on Linux or macOS from a GitHub release, the Unix counterpart of
# scripts/install.ps1. Downloads the tarball for this machine, checks its SHA-256 and puts
# `ramharness` in the install folder (default ~/.local/bin). It needs no root.
#
# The download goes through the GitHub CLI (`gh`) when it is installed and signed in, which also
# works while the repository is private. Otherwise it uses GitHub's API, with the token in
# GITHUB_TOKEN when that is set.
#
#   bash install.sh                       # the latest release into ~/.local/bin
#   bash install.sh --version v0.3.2 --dir /opt/ramharness/bin
set -euo pipefail

repo="suyashkrishangarg/ramharness"
version=""
dir="${HOME}/.local/bin"
while [ $# -gt 0 ]; do
  case "$1" in
    --version) version="$2"; shift 2 ;;
    --dir) dir="$2"; shift 2 ;;
    --repo) repo="$2"; shift 2 ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    *) echo "Unknown option $1" >&2; exit 1 ;;
  esac
done

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=macos ;;
  *) echo "install.sh is for Linux and macOS; on Windows use install.ps1 or the installer." >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64|amd64) arch=x64 ;;
  arm64|aarch64) arch=arm64 ;;
  *) echo "No ramharness build for $(uname -m)." >&2; exit 1 ;;
esac
pattern="$os-$arch.tar.gz"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
  echo "Downloading through the GitHub CLI..."
  # shellcheck disable=SC2086
  gh release download $version --repo "$repo" --pattern "*$pattern" --pattern "*$pattern.sha256" --dir "$work"
else
  api="https://api.github.com/repos/$repo/releases/"
  if [ -n "$version" ]; then api="${api}tags/$version"; else api="${api}latest"; fi
  auth=()
  if [ -n "${GITHUB_TOKEN:-}" ]; then auth=(-H "Authorization: Bearer $GITHUB_TOKEN"); fi
  if ! release="$(curl -fsSL -H 'Accept: application/vnd.github+json' "${auth[@]}" "$api")"; then
    echo "No release found at $api. If the repository is private, sign in with 'gh auth login' or set GITHUB_TOKEN." >&2
    exit 1
  fi
  # Each asset's API url comes just before its name; pair them up.
  urls="$(printf '%s\n' "$release" | tr ',' '\n' | awk -v want="$pattern" '
    /"url": *"[^"]*\/releases\/assets\// { sub(/.*"url": *"/, ""); sub(/".*/, ""); url = $0; next }
    /"name": *"/ && url != "" {
      sub(/.*"name": *"/, ""); sub(/".*/, "")
      if ($0 ~ want "$" || $0 ~ want "\\.sha256$") print url, $0
      url = ""
    }')"
  [ -n "$urls" ] || { echo "This release has no $os $arch download." >&2; exit 1; }
  while read -r url name; do
    echo "Downloading $name..."
    curl -fsSL -H 'Accept: application/octet-stream' "${auth[@]}" -o "$work/$name" "$url"
  done <<< "$urls"
fi

tarball="$(ls "$work"/*"$pattern" 2>/dev/null | head -n 1)"
sum="$(ls "$work"/*"$pattern.sha256" 2>/dev/null | head -n 1)"
[ -n "$tarball" ] || { echo "The download has no tarball." >&2; exit 1; }
[ -n "$sum" ] || { echo "The download has no checksum; refusing to install an unchecked file." >&2; exit 1; }
expected="$(cut -d' ' -f1 < "$sum" | tr 'A-F' 'a-f')"
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$tarball" | cut -d' ' -f1)"
else
  actual="$(shasum -a 256 "$tarball" | cut -d' ' -f1)"
fi
[ "$expected" = "$actual" ] || { echo "Checksum mismatch: expected $expected, got $actual." >&2; exit 1; }
echo "Checksum OK."

mkdir -p "$work/unpacked" "$dir"
tar -xzf "$tarball" -C "$work/unpacked"
install -m 0755 "$work/unpacked/ramharness" "$dir/ramharness"
if [ "$os" = macos ]; then
  # A downloaded binary carries the quarantine flag; the checksum above vouches for it.
  xattr -d com.apple.quarantine "$dir/ramharness" 2>/dev/null || true
fi
"$dir/ramharness" version

case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "Add $dir to your PATH, for example: echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile" ;;
esac
if [ "$os" = linux ] && ! command -v bwrap >/dev/null 2>&1; then
  echo "The sandbox needs Bubblewrap: install the 'bubblewrap' package (and 'slirp4netns' for network rules)."
fi
