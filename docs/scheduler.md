# Parallel tool scheduler — C2.2

- **Status:** done
- **Date:** 28 October 2026
- **Checkpoint:** C2.2 — parallel scheduler
- **Implementation:** `engine/crates/ram-tools/src/scheduler.rs`
- **Conflict matrix:** `scheduler::conflicts`
- **Tests:** `engine/crates/ram-tools/src/scheduler.rs` (unit),
  `engine/crates/ram-tools/tests/scheduler.rs` (integration)

## 1. What the scheduler guarantees

The scheduler takes prepared `ToolPlan`s, starts every call that does not
conflict with one already in flight, and returns one `ToolResult` per plan in
call order. It never launches more than `ScheduleOptions::max_parallel` calls
at once (default 8).

The guarantees are:

1. **Conflicts serialize.** A call starts only when `conflicts` returns `None`
   against every running call.
2. **Reads run eagerly.** A read starts immediately when it does not overlap a
   running write; it does not wait for unrelated calls.
3. **Results are ordered.** `ScheduleOutcome::results[i]` belongs to
   `plans[i]`, whatever order the calls finish in.
4. **Parallelism is bounded.** The peak is at most `max_parallel`, and never
   more than the number of plans.
5. **Cancellation is cooperative.** A call that has not started is never
   launched; an in-flight call receives the same `CancelToken` so its backend
   can stop it.
6. **No deadlock from a panicking executor.** Each worker runs the executor
   inside `catch_unwind` and always sends a result. The scheduler also has a
   no-progress guard: if nothing is running and nothing can launch, every
   remaining slot gets a result instead of spinning.

## 2. Conflict matrix

Resources are typed. The scheduler checks every resource of one call against
every resource of the other and reports the first conflict.

| Left resource | Right resource | Conflict when |
| --- | --- | --- |
| `Path` | `Path` | Paths overlap (one is the other, or one is a parent of the other) and at least one side is not a read |
| `Path` | `Path` | Never when both sides are reads, even for the same path |
| `Path` | `Port` | Never |
| `Port` | `Port` | Same port, unless both sides are reads |
| `Shell` | Anything | Always; a shell session is exclusive |
| `GitIndex` | Anything | Always; the index is exclusive |
| `Other` | Anything | Always; an untyped plugin resource is exclusive |
| No resources | Anything | Always; the scheduler cannot prove safety |

Path overlap is component-wise, so `/work/src` conflicts with
`/work/src/main.rs` but not with `/work/src2/main.rs`. Case is normalized on
Windows, where `A.txt` and `a.txt` are one file, and left exact on Unix.
Symlinks are resolved by `ToolDispatcher::prepare`, so a link and its target
arrive as the same canonical path before the scheduler sees them.

The conservative choices are deliberate. A shell command can touch any path,
so pretending a shell is path-scoped would be unsound. An untyped resource is
exactly the case where the engine does not know what the plugin touches, and
`Rules.md` says unknown conflicts serialize.

## 3. Algorithm

1. Build a conflict graph over the plans: an edge means the two calls may not
   run together.
2. Keep `pending`, `running` and a result slot per plan.
3. On each pass, scan plans in call order and launch every pending plan that
   has no edge to a running plan or to an earlier pending one, until
   `max_parallel` is reached. Calls that conflict therefore run in call order:
   an edit, the command that tests it, the next edit.
4. Receive one completed result, free its slot, and repeat. A freed slot can
   unblock a waiting call immediately, which is what makes reads eager.
5. If the token is cancelled, stop launching. Wait for in-flight calls, then
   mark every never-started plan with `cancelled`.
6. Fill the result vector by index and return it.

Workers are scoped threads. The executor is shared by reference, so no plan or
result needs a `'static` bound and the caller keeps ownership of the
dispatcher.

## 4. Cancellation

`ram_sandbox::CancelToken` is an `Arc<AtomicBool>` shared by the scheduler and
every worker.

| Backend | Behaviour |
| --- | --- |
| `LocalBackend` | Polls the token every 5 ms while the child runs; on cancel kills the process tree, waits for the child and returns `ExitOutcome::Killed` |
| `MxcBackend` | Checks the token before launch only; the MXC SDK blocks until the container exits and exposes no cancel handle, so an in-flight call runs to its own timeout |
| File tools | Check the token before touching the filesystem; a read or edit already in progress is short and finishes |

The dispatcher maps `ExitOutcome::Killed` plus a cancelled token to
`ToolErrorCode::Cancelled`. A backend that cannot interrupt a blocking call
records the real outcome; the scheduler does not rewrite a completed result as
cancelled, because that would hide a side effect the model must know about.

## 5. Test evidence

| Criterion | Result | Tests |
| --- | --- | --- |
| Conflict tests pass | **Met.** 12 conflict-matrix unit tests plus the integration cases | read/read, read/write, write/write, parent/child, shared prefix, shell, git index, untyped, port, empty resources, case |
| Results return in call order | **Met.** Staggered mock delays make later calls finish first; `results[i].call_id == "call-i"` | `results_return_in_call_order_when_later_calls_finish_first` |
| No deadlock under load | **Met.** 32 plans, 8 workers, 20 s watchdog, all 32 results present and ordered | `thirty_two_plans_finish_without_deadlock` |
| Cancel stops every in-flight call | **Met.** 8 in-flight calls stop in under 3 s despite a 5 s mock delay; every result is `cancelled`. The dispatcher maps a killed shell with a cancelled token to `cancelled`, and a pre-cancelled plan never runs | `cancel_stops_every_in_flight_call`, `a_killed_shell_with_a_cancelled_token_is_reported_as_cancelled`, `a_pre_cancelled_plan_returns_cancelled_without_running`; `ram-sandbox` local cancellation tests |
| Eight parallel calls | **Met.** Peak parallelism is exactly 8 for 8 independent reads | `eight_parallel_reads_run_concurrently_and_keep_call_order` |
| Path tests | **Met.** Parent/child conflict, sibling paths do not, shared prefix is not an overlap | scheduler unit tests |
| Case tests | **Met.** Case aliases conflict on Windows and not on Unix | `path_case_is_an_alias_only_where_the_filesystem_is`, `case_aliases_serialize_where_the_filesystem_does` |
| Symlink test | **Skipped on this host.** Needs Developer Mode or elevation to create a link; the test asserts the link and target share one resource when it can run | `a_symlink_and_its_target_share_one_resource` |

Additional tests cover the parallel ceiling (`the_parallel_limit_is_respected`),
pre-cancelled batches (`a_pre_cancelled_batch_never_calls_the_executor`), empty
resource sets (`a_plan_with_no_resources_serializes`) and eager reads
(`an_overlapping_read_waits_but_an_independent_read_runs_eagerly`). The
end-to-end shell cancellation test (`cancelling_a_real_shell_call_maps_to_cancelled`)
skips on hosts without `pwsh`; the deterministic backend test covers the same
mapping everywhere.

## 6. Limits

- **MXC cannot cancel an in-flight call.** The SDK call blocks and exposes no
  handle. A cancelled batch stops launching new containers, but one already
  running finishes or times out. This is recorded here and in `PROGRESS.md`.
- **Cancellation is advisory for file tools.** A read or edit that has already
  started completes; these operations are short and atomic, so the window is
  small.
- **A hung executor still blocks its batch.** `catch_unwind` handles a panic,
  not an infinite loop. The 32-plan test uses a watchdog to catch a scheduler
  deadlock, not an executor that never returns.
- **Case normalization is platform-based, not volume-based.** Windows
  comparisons are case-insensitive even on a case-sensitive volume. That is
  conservative: it may serialize two calls that could have run together, never
  the reverse.
- **Symlink aliasing relies on canonicalization in `prepare`.** A caller that
  builds `ToolPlan`s by hand can bypass it; the scheduler compares the paths it
  is given.

## 7. Reproduction

```powershell
cd engine
$env:RUST_MIN_STACK = '33554432'
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p ram-tools --offline --lib scheduler
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p ram-tools --offline --test scheduler
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p ram-sandbox --offline
```
