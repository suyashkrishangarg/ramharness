#!/usr/bin/env bash
# Installs the built .deb the way a person does, opens the app and the AppImage on a screen of
# their own, and saves pictures in dist/smoke. The .rpm is installed in a Fedora container. It
# installs packages, so it is for a throwaway machine (CI).
set -euo pipefail
[ -n "${CI:-}" ] || { echo "This installs packages; it runs in CI only." >&2; exit 1; }
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/dist/smoke"
mkdir -p "$out"
cd "$root/dist"
deb="$(ls ramharness-linux-*.deb)"; rpm="$(ls ramharness-linux-*.rpm)"; image="$(ls ramharness-linux-*.AppImage)"

# $1: the picture's name; the rest: how to start the app.
open_app() {
  local picture="$1" pid; shift
  env -u CI "$@" > "$out/$picture.log" 2>&1 &
  pid=$!
  sleep 20
  import -window root "$out/$picture.png"
  if ! kill -0 "$pid" 2>/dev/null; then cat "$out/$picture.log"; echo "$picture ended." >&2; return 1; fi
  # The app runs the engine as a child; a window without it cannot chat.
  pgrep -af 'ramharness' || true
  kill "$pid"; sleep 2; pkill -f ramharness-desktop || true
}
# The part that needs a screen: this script again, inside one.
if [ "${1:-}" = "--open" ]; then
  open_app deb ramharness-desktop
  chmod +x "$image"
  open_app appimage env APPIMAGE_EXTRACT_AND_RUN=1 "./$image"
  exit 0
fi

dpkg-deb --info "$deb"
sudo apt-get update -qq
sudo apt-get install -y -qq "./$deb" xvfb imagemagick dbus-x11
command -v ramharness ramharness-desktop bwrap
ramharness version
xvfb-run -a -s '-screen 0 1400x900x24' dbus-run-session -- bash "$root/scripts/smoke-desktop-linux.sh" --open

docker run --rm -v "$PWD:/dist:ro" fedora:latest bash -c "dnf install -y -q /dist/$rpm && ! ldd /usr/bin/ramharness /usr/bin/ramharness-desktop | grep 'not found' && ramharness version && ramharness update --check && rpm -q bubblewrap"
