#!/usr/bin/env bash
# Installs Ubuntu packages on a build machine. GitHub's machines use a nearby copy of Ubuntu's
# server, which is now and then so slow that a download takes most of an hour. This gives it
# three minutes, then changes to Ubuntu's own server.
#
#   scripts/apt-install.sh PACKAGE...   # SLOW_AFTER=1 tries the change of server
set -euo pipefail

fetch() {
  local limit="$1"; shift
  sudo timeout "$limit" apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=20 update -qq &&
    sudo timeout "$limit" apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=20 \
      install -y -qq --download-only "$@"
}

if ! fetch "${SLOW_AFTER:-180}" "$@"; then
  echo "The packages are slow to arrive; changing to Ubuntu's own server." >&2
  sudo find /etc/apt -type f \( -name '*.list' -o -name '*.sources' -o -name 'apt-mirrors.txt' \) \
    -exec sed -i 's/azure\.\(archive\|ports\)\.ubuntu\.com/\1.ubuntu.com/g' {} +
  fetch 900 "$@"
fi
exec sudo apt-get install -y -qq "$@"
