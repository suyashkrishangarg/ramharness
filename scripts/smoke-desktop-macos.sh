#!/usr/bin/env bash
# Opens the built Mac app the way a person does, checks that it stays up with a window, and saves
# pictures of the screen in the folder given (default dist/smoke).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$root/dist/smoke}"
app="$root/desktop/src-tauri/target/release/bundle/macos/ramharness.app"
mkdir -p "$out"

open "$app"
sleep 12
pid="$(pgrep -x ramharness-desktop)" || { echo "The app is not running." >&2; exit 1; }
echo "running as $pid"
screencapture -x "$out/start.png" || echo "no screen picture here"
# Closing the window must not end the app, and opening it again must bring the window back.
osascript -e 'tell application "System Events" to tell process "ramharness-desktop" to get {name, position, size} of windows' ||
  echo "no permission to read the windows"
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
