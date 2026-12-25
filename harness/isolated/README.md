# The isolated machine for benchmarks

Benchmarks that run other agents never run on a person's computer. Those agents have no sandbox in a benchmark, and a question about a
codebase is enough for one to install programs, start servers and leave searches running for hours. That happened on 24 December 2026.
The runners now refuse such a run unless `RAMHARNESS_BENCH_ISOLATED=1` says that the machine may be thrown away.

Any disposable Linux machine will do. This is the one used here, a WSL distribution of its own:

1. Import a fresh Ubuntu 24.04 with `wsl --import`, in a folder of its own. Add a user `bench` without `sudo`.
2. Copy `wsl.conf` and `nftables.conf` to `/etc`, and `close-doors` to `/usr/local/sbin`. The distribution then sees no Windows drive and
   cannot start Windows programs, and `bench` reaches the internet but not the home or office network.
   Copy `oom.conf` to `/etc/systemd/system.conf.d`: without it, one script that ran out of memory made the machine end itself 90 seconds
   after every later start, because the kernel's count of such events outlives a restart of the distribution.
3. Install git, a compiler, Python, Node.js, uv, ripgrep and bubblewrap. Put each agent in a folder below `/opt/agents`.
4. Copy `harness/swe`, `harness/everyday` and `harness/isolated` to `/srv/bench/runner/harness`, `go.sh` beside them, and the tasks to `/srv/bench`.
   Only root may read the tasks and the results: they hold the answers.
5. Check as `bench`: no Windows files under `/mnt`, no `sudo`, `/srv/bench/*.json` cannot be read, the router does not answer.

Each agent runs in a room of its own (`room.sh`): its own network, `/tmp`, home and processes. It gets at most 3 GB of memory and
four processors. Before that, one agent found the Go
download of another in `/tmp`, and two needed the same port.

Other agents run with every permission. For tasks that build or start a project, run ramharness with `--full-access` too: its sandbox
keeps commands off the internet, so the others could install a compiler and it could not. Results from before that say little.

The runner is root and holds the API keys, which arrive on standard input. Agents, and tests of code they changed, run as `bench` without
any key. After each run everything that was started for it is ended, and the result says how many processes had been left (`left_running`).

WSL switches a distribution off when no window is attached to it, so keep a session open during a run, and start the run with
`systemd-run` so that it does not end with that session.
WSL distributions share one kernel. This stops accidents, which is what agents cause; it is not a wall against an attacker.
