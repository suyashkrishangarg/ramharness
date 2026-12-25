# Terminal-Bench 2 with the same model for everyone

[Terminal-Bench 2](https://github.com/harbor-framework/terminal-bench-2) has 89 tasks in containers: build old software, run a server,
recover a database, crack a hash. Each task's own tests decide. `run.py` starts every harness in the task's published image, mounted
read-only, with the task's words as the prompt, through the gateway of [../swe](../swe/README.md), so the model, its settings and the pace are
the same. It is not the official runner, and the numbers are not entries for its leaderboard.

- Every harness has full permissions and the internet, but no web search or page tool: the answers are on the web.
- The time limit is the task's own, twice (`--patience 2`): the free model answers slowly. Waiting for a turn at the provider does not count.
- What an agent leaves running stays until the tests are done, as in the official runner.
- `sample` picks tasks by a seed before anything runs, from those that need at most 2 GB of memory and 30 minutes.

Run it only in the isolated machine ([../isolated](../isolated/README.md)) with Docker, the tasks in a folder, `socat` and `patchelf`.
Keep containers (172.17.0.0/16) off the home network in `nftables`, as the rooms are. `pack.sh` makes a copy of ramharness that runs in images
older than the machine that built it.
