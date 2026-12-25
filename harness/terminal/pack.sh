#!/usr/bin/env bash
# pack.sh <folder with ramharness> <new folder>: a copy that runs in any container. It brings the C library of this machine
# along, because task images can be older than the machine that built it. The released builds need glibc 2.35 or newer.
set -e; mkdir -p "$2/lib"; cp "$1/ramharness" "$2/ramharness"
for lib in ld-linux-x86-64.so.2 libc.so.6 libm.so.6 libgcc_s.so.1 libdl.so.2 libpthread.so.0 librt.so.1 libresolv.so.2 libnss_dns.so.2 libnss_files.so.2; do
  found=$(ldconfig -p | grep -m1 "x86-64.*$lib\|$lib.*x86-64" | sed 's/.*=> //'); [ -n "$found" ] && cp -L "$found" "$2/lib/$lib"
done
patchelf --set-interpreter /agent/lib/ld-linux-x86-64.so.2 --set-rpath /agent/lib "$2/ramharness"; chmod -R a+rX "$2"
