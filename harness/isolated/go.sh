#!/usr/bin/env bash
# go.sh <swe|everyday> <out> <ramharness folder in /opt/agents> <key number> <harnesses,comma> [run.py options]
# The keys come on standard input, one per line; only root ever holds them. Key 4 is for another provider: give its
# --upstream and --model with the run.py options, the last ones count.
read -r K1; read -r K2; read -r K3; read -r K4
export NVIDIA_API_KEY=$K1 NVIDIA_API_KEY_2=$K2 NVIDIA_API_KEY_3=$K3 BENCH_API_KEY_4=$K4
export RAMHARNESS_BENCH_ISOLATED=1 UV_PYTHON_INSTALL_DIR=/opt/uv ATLAS_STORE=/srv/bench/atlas XDG_CACHE_HOME=/home/bench/.cache PYTHONUTF8=1
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
kind=$1 out=$2 ours=$3 key=NVIDIA_API_KEY; [ "$4" = 1 ] || key=NVIDIA_API_KEY_$4; [ "$4" != 4 ] || key=BENCH_API_KEY_4; h=${5//,/ }; shift 5
cd /srv/bench/runner/harness; mkdir -p "/srv/bench/out/$out"; chmod 700 /srv/bench/out
# Tasks with Word, Excel and PDF files need their packages; questions about code get the plain Python.
python=python3; [ "$kind" = everyday ] && [[ " $* " != *" atlas "* ]] && python=/srv/bench/office/bin/python
"$python" "$kind/run.py" run --cache /srv/bench --harness $h --exe ramharness=/opt/agents/$ours/ramharness claude=/opt/agents/claude/claude opencode=/opt/agents/opencode/bin/opencode \
  --model nvidia/nemotron-3.5-super-vl-120b-a12b --key-env $key --out "/srv/bench/out/$out" "$@" 2>&1 | sed -u 's/nvapi[^ "]*/KEY/g; s/hub_[0-9a-f]*/KEY/g' | tee -a "/srv/bench/out/$out/run.txt"
