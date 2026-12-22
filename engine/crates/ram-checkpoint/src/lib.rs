//! Checkpoints and rewind.
//!
//! A checkpoint is a snapshot of the workspace taken before a mutating tool
//! call. Rewind restores that snapshot byte for byte.
//!
//! The snapshot lives in a **shadow git repository** owned by the engine, not
//! in the user's `.git`. The shadow repository has its own object database,
//! its own ref namespace (`refs/checkpoints/*`) and its own index file. Every
//! git invocation points `GIT_DIR`, `GIT_INDEX_FILE` and `GIT_CONFIG_GLOBAL`
//! at the shadow store, so no code path can read or write the user's index.
//!
//! ```text
//! workspace --walk(.gitignore)--> manifest --hash-object--> shadow objects
//!                                   |                          |
//!                                   +------- commit-tree ------+
//!
//! rewind: plan(manifest vs worktree, side effects) -> acknowledge -> apply
//! ```
//!
//! Two invariants matter:
//!
//! 1. **The user's index is never touched.** The shadow repository never runs
//!    `add`, `commit`, `checkout` or `reset` against the user's repository, and
//!    every command runs with an index path inside the shadow store.
//! 2. **A rewind cannot silently lose work.** `plan_rewind` reports files that
//!    are outside the checkpoint (ignored files, caller-reported side effects)
//!    and `apply` refuses a plan with unacknowledged warnings.
//!
//! Snapshot content reaches git as plain bytes, without a path, so
//! clean/smudge filters, `.gitattributes` and line-ending conversion never
//! rewrite the bytes. Restore writes exactly those bytes back.

mod error;
mod import;
mod known;
pub mod manifest;
mod repo;
mod store;
mod walk;

pub use error::CheckpointError;
pub use manifest::FileEntry;
pub use manifest::FileMode;
pub use manifest::Manifest;
pub use store::Checkpoint;
pub use store::CheckpointId;
pub use store::CheckpointStore;
pub use store::RewindOutcome;
pub use store::RewindPlan;
pub use store::RewindWarning;
pub use store::SideEffect;
