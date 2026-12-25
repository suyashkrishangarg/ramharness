#!/bin/sh
# wait.sh <name>: returns when that benchmark has ended.
while systemctl is-active -q "bench-$1"; do sleep 5; done
