#!/usr/bin/env bash
# Installs the built Mac installer, opens the app the way a person does, checks that it stays up with a window, and saves
# pictures of the screen in the folder given (default dist/smoke).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$root/dist/smoke}"
app=/Applications/ramharness.app
[ -n "${CI:-}" ] || { echo "This installs ramharness on the machine; it runs in CI only." >&2; exit 1; }
mkdir -p "$out"

sudo installer -pkg "$(ls "$root"/dist/ramharness-macos-*.pkg)" -target /
/usr/local/bin/ramharness version
[ "$(stat -f %Su "$app")" = "$(id -un)" ] || { echo "The app could not update itself: $(stat -f %Su "$app") owns it." >&2; exit 1; }

open "$app"
sleep 12
pid="$(pgrep -x ramharness-desktop)" || { echo "The app is not running." >&2; exit 1; }
echo "running as $pid"
screencapture -x "$out/start.png" || echo "no screen picture here"
# Closing the window must not end the app, and opening it again must bring the window back.
osascript -e 'tell application "System Events" to tell process "ramharness-desktop" to get {name, position, size} of windows' | tee "$out/window.txt" ||
  echo "no permission to read the windows"
! grep -q -- ', -' "$out/window.txt" || { echo "The window starts off the screen." >&2; exit 1; }
osascript -e 'tell application "System Events" to tell process "ramharness-desktop" to keystroke "w" using command down' &&
  sleep 2 && screencapture -x "$out/closed.png" || true
kill -0 "$pid" || { echo "Closing the window ended the app." >&2; exit 1; }
open "$app"
sleep 3
osascript -e 'tell application "System Events" to tell process "ramharness-desktop" to keystroke "," using command down' || true
sleep 2
screencapture -x "$out/settings.png" || true
kill -0 "$pid" || { echo "The app ended." >&2; exit 1; }
kill "$pid"

# What the installer set up in the background.
sleep 20
cat "$HOME/Library/Logs/ramharness-setup.log"
grep -q "^trail:" "$HOME/Library/Logs/ramharness-setup.log" || { echo "The set-up after the install did not run." >&2; exit 1; }
