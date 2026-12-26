//! Parallel tool scheduling with typed resource conflicts.
//!
//! The scheduler is deliberately conservative: a call starts only when it
//! conflicts with nothing that is already running. Paths conflict when they
//! overlap and at least one side writes; shell sessions, the git index and
//! untyped plugin resources are exclusive; two reads of the same path are
//! allowed. A call that declares no resources serializes, because the
//! scheduler cannot prove that it is safe.
//!
//! Results are stored by call index, so the caller always sees call order no
//! matter which call finished first. Cancellation is cooperative: a call that
//! has not started is never launched, and an in-flight call receives the same
//! token so its backend can stop it. A backend that cannot interrupt a
//! blocking call records the real outcome rather than a fabricated one.

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::mpsc;

use ram_sandbox::CancelToken;

use crate::dispatch::Resource;
use crate::dispatch::ResourceAccess;
use crate::dispatch::ToolDispatcher;
use crate::dispatch::ToolPlan;
use crate::error::ToolErrorCode;
use crate::error::ToolFailure;
use crate::error::ToolMetadata;
use crate::error::ToolResult;

/// The default ceiling on calls that may run at the same time.
pub const DEFAULT_MAX_PARALLEL: usize = 8;

/// One prepared plan's executor.
///
/// The trait exists so the scheduler can be tested with a deterministic mock,
/// and so a future remote or sandboxed executor can replace the dispatcher
/// without changing the conflict logic.
pub trait PlanExecutor: Send + Sync {
    fn execute(&self, plan: ToolPlan, cancel: &CancelToken) -> ToolResult;
}

impl PlanExecutor for ToolDispatcher {
    fn execute(&self, plan: ToolPlan, cancel: &CancelToken) -> ToolResult {
        self.execute_cancellable(plan, cancel)
    }
}

/// Limits for one batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScheduleOptions {
    /// Maximum number of calls in flight at once. Zero is treated as one.
    pub max_parallel: usize,
}

impl Default for ScheduleOptions {
    fn default() -> Self {
        Self {
            max_parallel: DEFAULT_MAX_PARALLEL,
        }
    }
}

/// Everything one batch produced.
#[derive(Debug, Clone)]
pub struct ScheduleOutcome {
    /// One result per input plan, in input order.
    pub results: Vec<ToolResult>,
    /// The largest number of calls that ran at the same time.
    pub peak_parallelism: usize,
    /// How many results carry [`ToolErrorCode::Cancelled`].
    pub cancelled: usize,
}

/// The first resource pair that makes two calls unsafe to run together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub left: String,
    pub right: String,
    pub reason: &'static str,
}

impl Conflict {
    fn new(left: impl Into<String>, right: impl Into<String>, reason: &'static str) -> Self {
        Self {
            left: left.into(),
            right: right.into(),
            reason,
        }
    }
}

/// Returns why two resource sets cannot run concurrently, or `None`.
///
/// The pair is checked in declaration order, so the reported conflict is
/// deterministic. This is the conflict matrix the scheduler uses.
pub fn conflicts(left: &[Resource], right: &[Resource]) -> Option<Conflict> {
    if left.is_empty() || right.is_empty() {
        return Some(Conflict::new(
            describe_many(left),
            describe_many(right),
            "a call with no declared resources serializes",
        ));
    }
    for left_resource in left {
        for right_resource in right {
            if let Some(conflict) = pair_conflict(left_resource, right_resource) {
                return Some(conflict);
            }
        }
    }
    None
}

fn pair_conflict(left: &Resource, right: &Resource) -> Option<Conflict> {
    match (left, right) {
        (
            Resource::Path {
                path: left_path,
                access: left_access,
            },
            Resource::Path {
                path: right_path,
                access: right_access,
            },
        ) => {
            if *left_access == ResourceAccess::Read && *right_access == ResourceAccess::Read {
                return None;
            }
            paths_overlap(left_path, right_path)
                .then(|| Conflict::new(describe(left), describe(right), "overlapping paths"))
        }
        (
            Resource::Port {
                port: left_port,
                access: left_access,
            },
            Resource::Port {
                port: right_port,
                access: right_access,
            },
        ) => {
            if left_port == right_port
                && !(*left_access == ResourceAccess::Read && *right_access == ResourceAccess::Read)
            {
                Some(Conflict::new(
                    describe(left),
                    describe(right),
                    "the same port",
                ))
            } else {
                None
            }
        }
        (Resource::Shell { .. }, _) | (_, Resource::Shell { .. }) => Some(Conflict::new(
            describe(left),
            describe(right),
            "a shell session is exclusive",
        )),
        (Resource::GitIndex { .. }, _) | (_, Resource::GitIndex { .. }) => Some(Conflict::new(
            describe(left),
            describe(right),
            "the git index is exclusive",
        )),
        (Resource::Other { .. }, _) | (_, Resource::Other { .. }) => Some(Conflict::new(
            describe(left),
            describe(right),
            "an untyped resource is exclusive",
        )),
        (Resource::Path { .. }, Resource::Port { .. })
        | (Resource::Port { .. }, Resource::Path { .. }) => None,
    }
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    let left = path_key(left);
    let right = path_key(right);
    let left = Path::new(&left);
    let right = Path::new(&right);
    left.starts_with(right) || right.starts_with(left)
}

/// Normalizes case where the filesystem does.
///
/// The dispatcher canonicalizes paths before scheduling, so a symlink and its
/// target arrive as the same path. Case is the remaining alias: Windows treats
/// `A.txt` and `a.txt` as one file, Unix does not.
fn path_key(path: &Path) -> String {
    let key = path.to_string_lossy();
    if cfg!(windows) {
        key.to_lowercase()
    } else {
        key.into_owned()
    }
}

fn describe_many(resources: &[Resource]) -> String {
    if resources.is_empty() {
        return "(no resources)".to_string();
    }
    resources
        .iter()
        .map(describe)
        .collect::<Vec<_>>()
        .join(", ")
}

fn describe(resource: &Resource) -> String {
    match resource {
        Resource::Path { path, access } => {
            format!("{} ({})", path.display(), access.as_str())
        }
        Resource::Shell {
            session,
            root,
            access,
        } => format!(
            "shell `{session}` at {} ({})",
            root.display(),
            access.as_str()
        ),
        Resource::Port { port, access } => format!("port {port} ({})", access.as_str()),
        Resource::GitIndex { access } => format!("git index ({})", access.as_str()),
        Resource::Other { name, access } => format!("`{name}` ({})", access.as_str()),
    }
}

/// Runs a batch of prepared plans, starting every call that does not conflict
/// with one already in flight or an earlier one still waiting: calls that
/// conflict run in call order.
///
/// The function blocks until every call has a result or the batch is
/// cancelled. It never launches more than `options.max_parallel` calls, and a
/// panic inside an executor becomes a failed result instead of a deadlock.
pub fn run<X: PlanExecutor + ?Sized>(
    executor: &X,
    plans: Vec<ToolPlan>,
    options: ScheduleOptions,
    cancel: &CancelToken,
) -> ScheduleOutcome {
    let count = plans.len();
    if count == 0 {
        return ScheduleOutcome {
            results: Vec::new(),
            peak_parallelism: 0,
            cancelled: 0,
        };
    }

    let limit = options.max_parallel.max(1).min(count);
    let graph = conflict_graph(&plans);
    let mut results: Vec<Option<ToolResult>> = (0..count).map(|_| None).collect();
    let mut pending = vec![true; count];
    let mut running: BTreeSet<usize> = BTreeSet::new();
    let mut peak_parallelism = 0usize;
    let mut cancelled = 0usize;
    let mut completed = 0usize;

    std::thread::scope(|scope| {
        let (sender, receiver) = mpsc::channel::<(usize, ToolResult)>();
        while completed < count {
            if !cancel.is_cancelled() {
                for index in 0..count {
                    if running.len() >= limit {
                        break;
                    }
                    if cancel.is_cancelled() {
                        break;
                    }
                    if !pending[index] {
                        continue;
                    }
                    // An earlier call still waiting counts too: otherwise the
                    // read after a command could overtake the command.
                    let waits = |other: &usize| {
                        running.contains(other) || (*other < index && pending[*other])
                    };
                    if graph[index].iter().any(waits) {
                        continue;
                    }
                    let plan = plans[index].clone();
                    let call_id = plan.call_id.clone();
                    let tool = plan.tool.clone();
                    pending[index] = false;
                    running.insert(index);
                    let sender = sender.clone();
                    scope.spawn(move || {
                        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                            executor.execute(plan, cancel)
                        }));
                        let result = match result {
                            Ok(result) => result,
                            Err(_) => ToolResult::failed(
                                call_id,
                                tool,
                                ToolFailure::new(
                                    ToolErrorCode::Backend,
                                    "the tool panicked while running",
                                    "Retry the call; if it repeats, report the tool name and arguments.",
                                ),
                                ToolMetadata::default(),
                            ),
                        };
                        let _ = sender.send((index, result));
                    });
                }
                peak_parallelism = peak_parallelism.max(running.len());
            }

            if running.is_empty() {
                // Either the batch is cancelled before the remaining calls
                // could start, or no call can make progress. Neither may spin.
                for index in 0..count {
                    if !pending[index] {
                        continue;
                    }
                    pending[index] = false;
                    completed += 1;
                    if cancel.is_cancelled() {
                        cancelled += 1;
                        results[index] = Some(ToolResult::cancelled(
                            plans[index].call_id.clone(),
                            plans[index].tool.clone(),
                        ));
                    } else {
                        results[index] = Some(internal_failure(&plans[index]));
                    }
                }
                break;
            }

            match receiver.recv() {
                Ok((index, result)) => {
                    running.remove(&index);
                    completed += 1;
                    if result
                        .failure
                        .as_ref()
                        .is_some_and(|failure| failure.code == ToolErrorCode::Cancelled)
                    {
                        cancelled += 1;
                    }
                    results[index] = Some(result);
                }
                Err(_) => {
                    // A worker vanished without sending. Finish every slot so
                    // the caller is never left waiting on a result.
                    for index in 0..count {
                        if results[index].is_none() {
                            if pending[index] {
                                pending[index] = false;
                                completed += 1;
                            }
                            results[index] = Some(internal_failure(&plans[index]));
                        }
                    }
                    running.clear();
                    break;
                }
            }
        }
    });

    let results = results
        .into_iter()
        .enumerate()
        .map(|(index, result)| match result {
            Some(result) => result,
            None => internal_failure(&plans[index]),
        })
        .collect();

    ScheduleOutcome {
        results,
        peak_parallelism,
        cancelled,
    }
}

fn conflict_graph(plans: &[ToolPlan]) -> Vec<BTreeSet<usize>> {
    let mut graph = vec![BTreeSet::new(); plans.len()];
    for left in 0..plans.len() {
        for right in (left + 1)..plans.len() {
            if conflicts(&plans[left].resources, &plans[right].resources).is_some() {
                graph[left].insert(right);
                graph[right].insert(left);
            }
        }
    }
    graph
}

fn internal_failure(plan: &ToolPlan) -> ToolResult {
    ToolResult::failed(
        plan.call_id.clone(),
        plan.tool.clone(),
        ToolFailure::new(
            ToolErrorCode::Backend,
            "the scheduler could not run this call",
            "Retry the call; if it repeats, run `ramharness doctor`.",
        ),
        ToolMetadata::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn path(value: &str, access: ResourceAccess) -> Resource {
        Resource::path(PathBuf::from(value), access)
    }

    #[test]
    fn two_reads_of_one_path_do_not_conflict() {
        let left = [path("/work/a.txt", ResourceAccess::Read)];
        let right = [path("/work/a.txt", ResourceAccess::Read)];
        assert_eq!(conflicts(&left, &right), None);
    }

    #[test]
    fn a_read_conflicts_with_a_write_of_the_same_path() {
        let left = [path("/work/a.txt", ResourceAccess::Read)];
        let right = [path("/work/a.txt", ResourceAccess::Write)];
        let conflict = conflicts(&left, &right).expect("conflict");
        assert_eq!(conflict.reason, "overlapping paths");
    }

    #[test]
    fn writes_to_sibling_paths_do_not_conflict() {
        let left = [path("/work/one/a.txt", ResourceAccess::Write)];
        let right = [path("/work/two/b.txt", ResourceAccess::Write)];
        assert_eq!(conflicts(&left, &right), None);
    }

    #[test]
    fn a_write_in_a_parent_directory_conflicts_with_a_child_read() {
        let left = [path("/work/src", ResourceAccess::Write)];
        let right = [path("/work/src/main.rs", ResourceAccess::Read)];
        assert!(conflicts(&left, &right).is_some());
    }

    #[test]
    fn a_shared_prefix_is_not_a_path_overlap() {
        let left = [path("/work/src", ResourceAccess::Write)];
        let right = [path("/work/src2/main.rs", ResourceAccess::Write)];
        assert_eq!(conflicts(&left, &right), None);
    }

    #[test]
    fn a_shell_session_is_exclusive() {
        let shell = [Resource::shell(
            "workspace",
            PathBuf::from("/work"),
            ResourceAccess::Execute,
        )];
        let read = [path("/work/a.txt", ResourceAccess::Read)];
        let conflict = conflicts(&shell, &read).expect("conflict");
        assert_eq!(conflict.reason, "a shell session is exclusive");
        assert!(conflicts(&shell, &shell).is_some());
    }

    #[test]
    fn the_git_index_is_exclusive() {
        let index = [Resource::git_index(ResourceAccess::Write)];
        let read = [path("/work/a.txt", ResourceAccess::Read)];
        assert!(conflicts(&index, &read).is_some());
        assert!(conflicts(&index, &index).is_some());
    }

    #[test]
    fn an_untyped_resource_is_exclusive() {
        let other = [Resource::other("browser:tab-1", ResourceAccess::Write)];
        let read = [path("/work/a.txt", ResourceAccess::Read)];
        let conflict = conflicts(&other, &read).expect("conflict");
        assert_eq!(conflict.reason, "an untyped resource is exclusive");
    }

    #[test]
    fn ports_conflict_only_on_the_same_port() {
        let left = [Resource::port(8080, ResourceAccess::Write)];
        let same = [Resource::port(8080, ResourceAccess::Read)];
        let other = [Resource::port(8081, ResourceAccess::Write)];
        assert!(conflicts(&left, &same).is_some());
        assert_eq!(conflicts(&left, &other), None);
        let read = [Resource::port(8080, ResourceAccess::Read)];
        assert_eq!(conflicts(&read, &same), None);
    }

    #[test]
    fn a_port_does_not_conflict_with_a_path() {
        let port = [Resource::port(8080, ResourceAccess::Write)];
        let path = [path("/work/a.txt", ResourceAccess::Write)];
        assert_eq!(conflicts(&port, &path), None);
    }

    #[test]
    fn a_call_with_no_resources_serializes() {
        let empty: [Resource; 0] = [];
        let read = [path("/work/a.txt", ResourceAccess::Read)];
        let conflict = conflicts(&empty, &read).expect("conflict");
        assert_eq!(
            conflict.reason,
            "a call with no declared resources serializes"
        );
        assert!(conflicts(&empty, &empty).is_some());
    }

    #[test]
    fn path_case_is_an_alias_only_where_the_filesystem_is() {
        let upper = [path("/work/A.txt", ResourceAccess::Write)];
        let lower = [path("/work/a.txt", ResourceAccess::Write)];
        if cfg!(windows) {
            assert!(conflicts(&upper, &lower).is_some());
        } else {
            assert_eq!(conflicts(&upper, &lower), None);
        }
    }
}
