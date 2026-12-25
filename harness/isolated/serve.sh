#!/usr/bin/env bash
# serve.sh <go.sh arguments>: go.sh as a service; the keys come on standard input.
umask 077; u=bench-$2; cat > "/run/$u.in"; mkdir -p /srv/bench/out
systemd-run --quiet --collect --unit="$u" -p StandardInput="file:/run/$u.in" -p StandardOutput="file:/srv/bench/out/$2.log" -p StandardError="file:/srv/bench/out/$2.log" /srv/bench/runner/go.sh "$@"
sleep 2; rm -f "/run/$u.in"; systemctl is-active "$u"
