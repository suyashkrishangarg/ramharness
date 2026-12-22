#!/usr/bin/env bash
# Builds the release binary on Linux or macOS and packages it for download, the Unix
# counterpart of scripts/package-release.ps1. Writes to dist/:
#   ramharness-<version>-<os>-<arch>.tar.gz, holding the binary, the README, LICENSE and NOTICE;
#   ramharness-<version>-<os>-<arch>.tar.gz.sha256.
# <os> is linux or macos, <arch> is x64 or arm64.
#
#   scripts/package-release.sh            # build, then package
#   scripts/package-release.sh --no-build # package the binary already in engine/target/release
#   RAM_TARGET=x86_64-apple-darwin scripts/package-release.sh  # for Intel Macs, on Apple silicon
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
engine="$root/engine"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$engine/Cargo.toml" | head -n 1)"
[ -n "$version" ] || { echo "No workspace version in engine/Cargo.toml" >&2; exit 1; }

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=macos ;;
  *) echo "package-release.sh runs on Linux or macOS; use package-release.ps1 on Windows" >&2; exit 1 ;;
esac
machine="${RAM_TARGET:-$(uname -m)}"
case "${machine%%-*}" in
  x86_64|amd64) arch=x64 ;;
  arm64|aarch64) arch=arm64 ;;
  *) echo "Unsupported machine $machine" >&2; exit 1 ;;
esac

if [ "${1:-}" != "--no-build" ]; then
  (cd "$engine" && CARGO_INCREMENTAL=0 cargo build --release --locked -p ramharness-cli ${RAM_TARGET:+--target "$RAM_TARGET"})
fi

bin="$engine/target/${RAM_TARGET:+$RAM_TARGET/}release/ramharness"
[ -x "$bin" ] || { echo "No binary at $bin" >&2; exit 1; }

# The binary must start and report the version it was built as.
reported="$("$bin" version --json | sed -n 's/.*"version" *: *"\([^"]*\)".*/\1/p')"
if [ "$reported" != "$version" ]; then
  echo "The binary reports '$reported', engine/Cargo.toml says $version: rebuild it." >&2
  exit 1
fi

name="ramharness-$version-$os-$arch"
dist="$root/dist"
stage="$dist/$name"
rm -rf "$stage"
mkdir -p "$stage"
cp "$bin" "$root/README.md" "$engine/LICENSE" "$engine/NOTICE" "$stage/"
tarball="$dist/$name.tar.gz"
rm -f "$tarball"
tar -czf "$tarball" -C "$stage" .
rm -rf "$stage"

if command -v sha256sum >/dev/null 2>&1; then
  hash="$(sha256sum "$tarball" | cut -d' ' -f1)"
else
  hash="$(shasum -a 256 "$tarball" | cut -d' ' -f1)"
fi
printf '%s  %s' "$hash" "$name.tar.gz" > "$tarball.sha256"

echo "ramharness $reported packaged:"
echo "  $tarball"
echo "  sha256 $hash"
