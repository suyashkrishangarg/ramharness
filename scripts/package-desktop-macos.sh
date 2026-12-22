#!/usr/bin/env bash
# Builds the desktop app on a Mac, for the Mac it runs on (or RAM_TARGET), into dist/:
#   ramharness-macos-<arch>.pkg               the installer: the app and the `ramharness` command;
#   ramharness-macos-<arch>.dmg               the app by itself, to drag into Applications;
#   ramharness_<version>_macos-<arch>.app.tar.gz  the same app, for the updater and install.sh --app;
#   ... .sha256 and, with the updater key set, ... .sig and updater-darwin-<arch>.json, the entry
#   the release workflow adds to latest.json.
# <arch> is arm64 or x64.
#
#   scripts/package-desktop-macos.sh                  # the engine must be built (package-release.sh)
#   scripts/package-desktop-macos.sh --require-updater  # fail without TAURI_SIGNING_PRIVATE_KEY
#   RAM_TARGET=x86_64-apple-darwin scripts/package-desktop-macos.sh  # for Intel Macs, on Apple silicon
#
# Signing: with APPLE_CERTIFICATE (a base64 .p12), APPLE_CERTIFICATE_PASSWORD, APPLE_ID,
# APPLE_PASSWORD and APPLE_TEAM_ID set, Tauri signs with that Developer ID and Apple notarizes the
# app. Without them it is signed for this build only ("ad hoc"), and macOS asks before the first
# start (docs/release.md).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
desktop="$root/desktop"
dist="$root/dist"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/engine/Cargo.toml" | head -n 1)"

[ "$(uname -s)" = Darwin ] || { echo "The Mac app is built on a Mac." >&2; exit 1; }
machine="${RAM_TARGET:-$(uname -m)}"
case "${machine%%-*}" in
  arm64|aarch64) arch=arm64; updater_arch=aarch64; mac_arch=arm64 ;;
  x86_64) arch=x64; updater_arch=x86_64; mac_arch=x86_64 ;;
  *) echo "Unsupported machine $machine" >&2; exit 1 ;;
esac

# A missing repository secret arrives as an empty variable, which Tauri takes for a real one.
for name in APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY APPLE_ID \
  APPLE_PASSWORD APPLE_TEAM_ID TAURI_SIGNING_PRIVATE_KEY; do
  [ -n "${!name:-}" ] || unset "$name"
done

args=()
[ -z "${RAM_TARGET:-}" ] || args=(--target "$RAM_TARGET")
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  if [ "${1:-}" = "--require-updater" ]; then
    echo "TAURI_SIGNING_PRIVATE_KEY is not set: the app could not update itself (docs/release.md)." >&2
    exit 1
  fi
  args+=(--config '{"bundle":{"createUpdaterArtifacts":false}}')
fi

cd "$desktop"
npm ci --no-audit --no-fund
npm test
# `hdiutil` sometimes finds its disk image busy, most often on Intel. A second go only packages.
for try in 1 2 3; do
  npm run installer -- ${args[@]+"${args[@]}"} && break
  [ "$try" -lt 3 ] || exit 1
  echo "Packaging failed; trying again." >&2
  sleep 20
done

bundle="$desktop/src-tauri/target/${RAM_TARGET:+$RAM_TARGET/}release/bundle"
app="$bundle/macos/ramharness.app"
codesign --verify --deep --strict "$app"
# The engine must be inside, and start.
"$app/Contents/MacOS/ramharness" version

mkdir -p "$dist"
cp "$bundle"/dmg/*.dmg "$dist/ramharness-macos-$arch.dmg"

# The installer (scripts/macos-pkg). The app must land in /Applications, not over a copy elsewhere.
pkg="$(mktemp -d)"
mkdir -p "$pkg/root/Applications" "$pkg/scripts" "$pkg/resources"
ditto "$app" "$pkg/root/Applications/ramharness.app"
cp "$root/scripts/macos-pkg/scripts/postinstall" "$root/scripts/install.sh" "$pkg/scripts/"
chmod 755 "$pkg/scripts/"*
cp "$root/scripts/macos-pkg/resources/welcome.html" "$root/LICENSE" "$pkg/resources/"
pkgbuild --analyze --root "$pkg/root" "$pkg/parts.plist"
/usr/libexec/PlistBuddy -c 'Set :0:BundleIsRelocatable false' "$pkg/parts.plist"
pkgbuild --root "$pkg/root" --component-plist "$pkg/parts.plist" --scripts "$pkg/scripts" \
  --identifier dev.ramharness.desktop.pkg --version "$version" "$pkg/app.pkg"
sed -e "s/{VERSION}/$version/" -e "s/{ARCH}/$mac_arch/" "$root/scripts/macos-pkg/distribution.xml" > "$pkg/distribution.xml"
# With a "Developer ID Installer" certificate in the keychain, name it here to sign the installer.
sign=()
[ -z "${APPLE_INSTALLER_IDENTITY:-}" ] || sign=(--sign "$APPLE_INSTALLER_IDENTITY")
productbuild --distribution "$pkg/distribution.xml" --package-path "$pkg" --resources "$pkg/resources" \
  ${sign[@]+"${sign[@]}"} "$dist/ramharness-macos-$arch.pkg"
rm -rf "$pkg"

name="ramharness_${version}_macos-$arch.app.tar.gz"
if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  cp "$bundle/macos/ramharness.app.tar.gz" "$dist/$name"
  cp "$bundle/macos/ramharness.app.tar.gz.sig" "$dist/$name.sig"
  repo="${GITHUB_REPOSITORY:-suyashkrishangarg/ramharness}"
  printf '{"darwin-%s":{"signature":"%s","url":"https://github.com/%s/releases/download/v%s/%s"}}\n' \
    "$updater_arch" "$(tr -d '\r\n' < "$dist/$name.sig")" "$repo" "$version" "$name" \
    > "$dist/updater-darwin-$arch.json"
else
  COPYFILE_DISABLE=1 tar -czf "$dist/$name" -C "$bundle/macos" ramharness.app
fi
(cd "$dist" && shasum -a 256 "$name" > "$name.sha256")
ls -la "$dist"
