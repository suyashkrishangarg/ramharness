#!/usr/bin/env bash
# Builds the desktop app on Linux, for the machine it runs on, into dist/:
#   ramharness-linux-<arch>.deb, .rpm and .AppImage   each with .sha256;
#   with the updater key set, ... .sig and updater-linux-<arch>.json, the entries the release
#   workflow adds to latest.json.
# <arch> is x64 or arm64. The .deb and .rpm carry the `ramharness` command too, in /usr/bin.
#
#   scripts/package-desktop-linux.sh                    # the engine must be built (package-release.sh)
#   scripts/package-desktop-linux.sh --require-updater  # fail without TAURI_SIGNING_PRIVATE_KEY
#   scripts/package-desktop-linux.sh --deps             # only install what the build needs (Ubuntu)
set -euo pipefail

if [ "${1:-}" = "--deps" ]; then
  sudo apt-get update -qq
  exec sudo apt-get install -y -qq libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
    libdbus-1-dev patchelf xdg-utils file
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
desktop="$root/desktop"
dist="$root/dist"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/engine/Cargo.toml" | head -n 1)"

[ "$(uname -s)" = Linux ] || { echo "The Linux app is built on Linux." >&2; exit 1; }
case "$(uname -m)" in
  aarch64) arch=arm64; updater_arch=aarch64 ;;
  x86_64) arch=x64; updater_arch=x86_64 ;;
  *) echo "Unsupported machine $(uname -m)" >&2; exit 1 ;;
esac

[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ] || unset TAURI_SIGNING_PRIVATE_KEY
args=()
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  if [ "${1:-}" = "--require-updater" ]; then
    echo "TAURI_SIGNING_PRIVATE_KEY is not set: the app could not update itself (docs/release.md)." >&2
    exit 1
  fi
  args=(-- --config '{"bundle":{"createUpdaterArtifacts":false}}')
fi

cd "$desktop"
npm ci --no-audit --no-fund
npm test
npm run installer ${args[@]+"${args[@]}"}

mkdir -p "$dist"
bundle="$desktop/src-tauri/target/release/bundle"
repo="${GITHUB_REPOSITORY:-suyashkrishangarg/ramharness}"
entries=""
for kind in deb rpm AppImage; do
  folder="$(printf '%s' "$kind" | tr 'A-Z' 'a-z')"
  # An older build may have left its files here too.
  built="$(ls "$bundle/$folder"/*"$version"*."$kind")"
  name="ramharness-linux-$arch.$kind"
  cp "$built" "$dist/$name"
  (cd "$dist" && sha256sum "$name" > "$name.sha256")
  if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
    cp "$built.sig" "$dist/$name.sig"
    entries="$entries${entries:+,}$(printf '"linux-%s-%s":{"signature":"%s","url":"https://github.com/%s/releases/download/v%s/%s"}' \
      "$updater_arch" "$folder" "$(tr -d '\r\n' < "$dist/$name.sig")" "$repo" "$version" "$name")"
  fi
done
[ -z "$entries" ] || printf '{%s}\n' "$entries" > "$dist/updater-linux-$arch.json"
ls -la "$dist"
