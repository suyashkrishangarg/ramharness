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
#   bash install.sh --app                 # the desktop app too: into Applications on a Mac; on Linux
#                                         # as a .deb or .rpm (asks for sudo), else as an AppImage
#   bash install.sh --no-deps             # skip trail and ego lite; --deps-only does just those
#
# Afterwards it installs trail (`npm install -g @trailhq/trail-code`, when npm is there; on macOS
# Node.js comes from Homebrew when it is missing) and, on macOS, the ego lite browser with ego
# lite's own install script (https://github.com/citrolabs/ego-lite). ego lite has no Linux build.
set -euo pipefail

repo="suyashkrishangarg/ramharness"
version=""
dir="${HOME}/.local/bin"
deps=1
app=0
only_deps=0
while [ $# -gt 0 ]; do
  case "$1" in
    --version) version="$2"; shift 2 ;;
    --dir) dir="$2"; shift 2 ;;
    --repo) repo="$2"; shift 2 ;;
    --app) app=1; shift ;;
    --no-deps) deps=0; shift ;;
    --deps-only) only_deps=1; shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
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
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Downloads the release's file whose name ends in $1, with its .sha256, checks it, and sets $got.
fetch() {
  local pattern="$1" sum expected actual url name
  if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
    echo "Downloading through the GitHub CLI..."
    # shellcheck disable=SC2086
    gh release download $version --repo "$repo" --pattern "*$pattern" --pattern "*$pattern.sha256" --dir "$work"
  else
    local api="https://api.github.com/repos/$repo/releases/" release urls
    if [ -n "$version" ]; then api="${api}tags/$version"; else api="${api}latest"; fi
    local auth=()
    if [ -n "${GITHUB_TOKEN:-}" ]; then auth=(-H "Authorization: Bearer $GITHUB_TOKEN"); fi
    # ${auth[@]+...}: the bash 3.2 of macOS takes an empty array for an unset variable.
    if ! release="$(curl -fsSL -H 'Accept: application/vnd.github+json' ${auth[@]+"${auth[@]}"} "$api")"; then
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
    [ -n "$urls" ] || { echo "This release has no $pattern download." >&2; exit 1; }
    while read -r url name; do
      echo "Downloading $name..."
      curl -fsSL -H 'Accept: application/octet-stream' ${auth[@]+"${auth[@]}"} -o "$work/$name" "$url"
    done <<< "$urls"
  fi

  got="$(ls "$work"/*"$pattern" 2>/dev/null | head -n 1)"
  sum="$(ls "$work"/*"$pattern.sha256" 2>/dev/null | head -n 1)"
  [ -n "$got" ] || { echo "The release has no $pattern." >&2; exit 1; }
  [ -n "$sum" ] || { echo "The download has no checksum; refusing to install an unchecked file." >&2; exit 1; }
  expected="$(cut -d' ' -f1 < "$sum" | tr 'A-F' 'a-f')"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$got" | cut -d' ' -f1)"
  else
    actual="$(shasum -a 256 "$got" | cut -d' ' -f1)"
  fi
  [ "$expected" = "$actual" ] || { echo "Checksum mismatch: expected $expected, got $actual." >&2; exit 1; }
  echo "Checksum OK."
}

install_cli() {
  fetch "$os-$arch.tar.gz"

  mkdir -p "$work/unpacked" "$dir"
  tar -xzf "$got" -C "$work/unpacked"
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
}

install_mac_app() {
  fetch "macos-$arch.app.tar.gz"
  apps=/Applications
  [ -w "$apps" ] || { apps="$HOME/Applications"; mkdir -p "$apps"; }
  mkdir -p "$work/app"
  tar -xzf "$got" -C "$work/app"
  rm -rf "$apps/ramharness.app"
  mv "$work/app/ramharness.app" "$apps/"
  echo "The app is in $apps: open ramharness from Launchpad or with 'open $apps/ramharness.app'."
}

# The packages bring the command and Bubblewrap with them; the AppImage is the app alone.
install_linux_app() {
  local root=""
  [ "$(id -u)" = 0 ] || root=sudo
  if command -v apt-get >/dev/null 2>&1; then
    fetch "linux-$arch.deb"
    chmod 755 "$work" && chmod 644 "$got" # apt reads it as another user
    $root apt-get update -qq || true # an old package list names files that are gone
    $root apt-get install -y "$got"
  elif command -v dnf >/dev/null 2>&1; then
    fetch "linux-$arch.rpm"
    $root dnf install -y "$got"
  else
    install_cli
    fetch "linux-$arch.AppImage"
    local home="$HOME/.local/share/ramharness"
    mkdir -p "$home" "$HOME/.local/share/applications"
    install -m 0755 "$got" "$home/ramharness.AppImage"
    printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=ramharness' "Exec=\"$home/ramharness.AppImage\"" \
      'Categories=Development;' 'Terminal=false' > "$HOME/.local/share/applications/ramharness.desktop"
    echo "The app is $home/ramharness.AppImage, and in your applications menu."
    return
  fi
  echo "ramharness is in your applications menu, and the ramharness command is installed."
}

if [ "$only_deps" = 0 ]; then
  if [ "$app" = 1 ] && [ "$os" = linux ]; then
    install_linux_app
  else
    install_cli
    [ "$app" = 0 ] || install_mac_app
  fi
fi

[ "$deps" = 1 ] || exit 0

# Each step is skipped when its tool is there; a failed step does not undo the install.
if [ "$os" = macos ] && ! command -v npm >/dev/null 2>&1 && command -v brew >/dev/null 2>&1; then
  echo "Node.js: installing with Homebrew..."
  brew install node || echo "Node.js: Homebrew could not install it; trail is skipped."
fi
if command -v trail >/dev/null 2>&1; then
  echo "trail: found."
elif command -v npm >/dev/null 2>&1; then
  echo "trail: installing @trailhq/trail-code with npm..."
  npm install -g @trailhq/trail-code --no-fund --no-audit ||
    echo "trail: npm could not install it (a root-owned npm prefix needs 'npm config set prefix ~/.local'); install it later."
else
  echo "trail: skipped, npm is not installed. Install Node.js, then: npm install -g @trailhq/trail-code"
fi
if [ "$os" = macos ]; then
  if command -v ego-browser >/dev/null 2>&1 || [ -d "/Applications/ego lite.app" ] || [ -d "$HOME/Applications/ego lite.app" ]; then
    echo "ego lite: found."
  else
    echo "ego lite: installing with its own install script..."
    ego="$work/ego-install.sh"
    if curl -fsSL -o "$ego" https://raw.githubusercontent.com/citrolabs/ego-lite/main/skills/ego-browser/scripts/install.sh; then
      sh "$ego" || echo "ego lite: its installer failed; see https://lite.ego.app to install it by hand."
    else
      echo "ego lite: could not download its install script; see https://lite.ego.app."
    fi
  fi
fi
