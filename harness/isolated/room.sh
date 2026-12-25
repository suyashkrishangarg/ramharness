#!/usr/bin/env bash
# room.sh <work folder> <gateway port> <command…>: runs one agent as `bench` in a room of its own.
# It has its own network (with internet), /tmp, home and list of processes, and sees no other run's
# folder. So no agent finds what another one downloaded, or a port another one took. When the agent
# ends, or this script is told to stop, everything started in the room ends too.
work=$1 port=$2 here=$PWD; shift 2
mkdir -p /run/rooms "$work.room/tmp" "$work.room/home"
chown bench:bench "$work.room/home"; chmod 1777 "$work.room/tmp"
for n in $(seq 1 250); do mkdir "/run/rooms/$n" 2>/dev/null && break; done
ns=room$n sock=$work.room/gateway.sock
finish() {
  trap - EXIT TERM INT
  [ -n "$agent" ] && kill -KILL "$agent" 2>/dev/null
  kill $doors 2>/dev/null; ip netns del "$ns"; ip link del "h$n" 2>/dev/null
  rm -f "$sock"; rmdir "/run/rooms/$n"
}
trap finish EXIT; trap 'finish; exit 143' TERM INT
ip netns add "$ns"
ip link add "h$n" type veth peer name eth0 netns "$ns"
ip addr add "10.200.$n.1/24" dev "h$n"; ip link set "h$n" up
ip -n "$ns" link set lo up; ip -n "$ns" addr add "10.200.$n.2/24" dev eth0
ip -n "$ns" link set eth0 up; ip -n "$ns" route add default via "10.200.$n.1"
socat -t 60 "UNIX-LISTEN:$sock,fork,mode=600" "TCP:127.0.0.1:$port" & doors=$!
ip netns exec "$ns" socat -t 60 "TCP-LISTEN:$port,bind=127.0.0.1,fork,reuseaddr" "UNIX-CONNECT:$sock" & doors="$doors $!"
for _ in $(seq 50); do [ -S "$sock" ] && ip netns exec "$ns" ss -ltn | grep -q ":$port " && break; sleep 0.1; done
export USER=bench LOGNAME=bench WORK=$work HERE=$here
# One script of an agent once took all the memory and ended every run on the machine.
systemd-run --quiet --scope --unit="room-$n-$$" -p MemoryMax=3G -p MemorySwapMax=512M -p CPUQuota=400% -p TasksMax=2000 -p OOMPolicy=continue \
  ip netns exec "$ns" unshare --mount --propagation private --pid --fork --kill-child --mount-proc bash -c '
  set -e
  mount --bind "$WORK.room/tmp" /tmp; mount --bind "$WORK.room/home" /home/bench
  own=$(mktemp -d /run/own.XXXX); mount --bind "$WORK" "$own"
  mount -t tmpfs -o mode=755 tmpfs "$(dirname "$WORK")"; mkdir "$WORK"; mount --bind "$own" "$WORK"
  umount "$own"; rmdir "$own"; cd "$HERE"; unset WORK HERE
  exec setpriv --reuid bench --regid bench --clear-groups --no-new-privs -- "$@"' room "$@" & agent=$!
wait "$agent"; code=$?; agent=; exit $code
