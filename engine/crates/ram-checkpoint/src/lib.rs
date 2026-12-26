//! Checkpoints and rewind.
//!
//! A checkpoint is a snapshot of the workspace taken before a mutating tool
//! call. Rewind restores that snapshot byte for byte.
//!
//! The snapshot lives in a store of its own (`objects.rs`), outside the
//! user's repository. No other program is needed, git least of all.
//!
//! ```text
//! workspace --walk(.gitignore)--> contents (once each) --> packs
//!                                   |
//!                                   +--> manifest ------> records/<id>
//!
//! rewind: plan(manifest vs worktree, side effects) -> acknowledge -> apply
//! ```
//!
//! Two invariants matter:
//!
//! 1. **The user's repository is never touched.** `.git` is neither read nor
//!    written. Checkpoints from before this store are read from the git store
//!    they were made in (`older.rs`), never from the user's.
//! 2. **A rewind cannot silently lose work.** `plan_rewind` reports files that
//!    are outside the checkpoint (ignored files, caller-reported side effects)
//!    and `apply` refuses a plan with unacknowledged warnings.
//!
//! Contents are kept as plain bytes: no filter, `.gitattributes` rule or
//! line-ending conversion rewrites them. Restore writes exactly those back.

mod error;
mod known;
pub mod manifest;
mod objects;
mod older;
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
