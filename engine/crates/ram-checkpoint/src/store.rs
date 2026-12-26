//! The checkpoint store: create, plan a rewind, apply it.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use sha2::Digest;
use sha2::Sha256;

use crate::error::CheckpointError;
use crate::known::Known;
use crate::manifest::FileEntry;
use crate::manifest::FileMode;
use crate::manifest::Manifest;
use crate::manifest::validate_relative;
use crate::objects::Objects;
use crate::objects::Record;
use crate::objects::Source;
use crate::older::Older;
use crate::walk;

/// How many ignored files a plan lists before it summarizes the rest.
const WARNING_CAP: usize = 200;
/// How much of an old checkpoint is held in memory while it is brought over.
const BROUGHT_BYTES: u64 = 64 << 20;
/// The largest workspace that is stored before anything changes.
const WARM_MAX_FILES: usize = 30_000;
const WARM_MAX_BYTES: u64 = 512 << 20;

/// The identity of one checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CheckpointId(u64);

impl CheckpointId {
    /// The id a `checkpoint.created` event recorded.
    pub fn from_u64(id: u64) -> Self {
        Self(id)
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for CheckpointId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// One recorded checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub id: CheckpointId,
    pub label: String,
    /// The shadow repository commit.
    pub commit: String,
    pub created_at_ms: i64,
    pub files: usize,
    pub bytes: u64,
    pub empty_dirs: usize,
}

/// A side effect the caller knows about but the filesystem snapshot cannot
/// see, such as a shell command, a network call or a write outside the
/// workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideEffect {
    Shell { command: String },
    Path { path: String, reason: String },
    GitIndex,
    Other { description: String },
}

impl SideEffect {
    pub fn describe(&self) -> String {
        match self {
            Self::Shell { command } => {
                format!("a shell command ran since the checkpoint: `{command}`")
            }
            Self::Path { path, reason } => {
                format!("{path} changed outside the checkpoint: {reason}")
            }
            Self::GitIndex => "the user's git index changed since the checkpoint".to_string(),
            Self::Other { description } => description.clone(),
        }
    }
}

/// Something a rewind cannot restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RewindWarning {
    /// An ignored file changed since the checkpoint. It is left in place.
    UncheckpointedFile { path: PathBuf },
    /// There were more ignored changes than the plan lists.
    UncheckpointedFilesTruncated { scanned: usize },
    /// The caller reported a side effect.
    ExternalSideEffect { description: String },
}

impl RewindWarning {
    pub fn describe(&self) -> String {
        match self {
            Self::UncheckpointedFile { path } => format!(
                "{} is ignored by git and was not checkpointed; it will be left in place",
                path.display()
            ),
            Self::UncheckpointedFilesTruncated { scanned } => format!(
                "more than {scanned} ignored files changed since the checkpoint; the list is truncated"
            ),
            Self::ExternalSideEffect { description } => description.clone(),
        }
    }
}

/// What a rewind would do.
///
/// The plan is the only way to call [`CheckpointStore::apply`]. It carries the
/// warnings and a fingerprint of the workspace it was computed from, so a plan
/// cannot be applied to a workspace that changed in the meantime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindPlan {
    pub checkpoint: CheckpointId,
    /// Files whose bytes or mode differ from the checkpoint.
    pub restore: Vec<FileEntry>,
    /// Files that did not exist at the checkpoint, relative to the workspace.
    pub delete: Vec<String>,
    /// Empty directories that did not exist at the checkpoint.
    pub remove_dirs: Vec<String>,
    /// Empty directories the checkpoint recorded that are now missing.
    pub create_dirs: Vec<String>,
    pub warnings: Vec<RewindWarning>,
    acknowledged: bool,
    fingerprint: String,
}

impl RewindPlan {
    /// Marks the warnings as seen. Without this, `apply` refuses a plan that
    /// carries warnings.
    pub fn acknowledge(mut self) -> Self {
        self.acknowledged = true;
        self
    }

    pub fn requires_acknowledgement(&self) -> bool {
        !self.acknowledged && !self.warnings.is_empty()
    }

    pub fn is_noop(&self) -> bool {
        self.restore.is_empty()
            && self.delete.is_empty()
            && self.remove_dirs.is_empty()
            && self.create_dirs.is_empty()
    }

    pub fn summary(&self) -> String {
        format!(
            "restore {}, delete {}, remove {} empty director{}, recreate {}",
            self.restore.len(),
            self.delete.len(),
            self.remove_dirs.len(),
            if self.remove_dirs.len() == 1 {
                "y"
            } else {
                "ies"
            },
            self.create_dirs.len()
        )
    }
}

/// What a rewind did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindOutcome {
    pub checkpoint: CheckpointId,
    pub restored: usize,
    pub deleted: usize,
    pub created_dirs: usize,
    pub warnings: Vec<RewindWarning>,
}

/// The checkpoints of one workspace.
#[derive(Debug)]
pub struct CheckpointStore {
    workspace: PathBuf,
    root: PathBuf,
    /// Folders inside the workspace that a checkpoint neither records nor
    /// restores: the store itself, and whatever `excluding` adds.
    excluded: Vec<PathBuf>,
    objects: Objects,
    /// Checkpoints from before the store of today.
    older: Option<Older>,
    mutation: Mutex<()>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CurrentFile {
    mode: FileMode,
    blob: String,
    size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CurrentState {
    files: BTreeMap<String, CurrentFile>,
    empty_dirs: Vec<String>,
}

impl CheckpointStore {
    /// Opens the store, creating it on first use.
    pub fn open(
        workspace: impl AsRef<Path>,
        root: impl AsRef<Path>,
    ) -> Result<Self, CheckpointError> {
        let workspace_raw = workspace.as_ref();
        let workspace =
            dunce::canonicalize(workspace_raw).map_err(|error| CheckpointError::Workspace {
                path: workspace_raw.to_path_buf(),
                message: error.to_string(),
            })?;
        if !workspace.is_dir() {
            return Err(CheckpointError::Workspace {
                path: workspace,
                message: "not a directory".to_string(),
            });
        }
        std::fs::create_dir_all(root.as_ref())
            .map_err(|error| CheckpointError::io(root.as_ref(), error))?;
        let root = dunce::canonicalize(root.as_ref())
            .map_err(|error| CheckpointError::io(root.as_ref(), error))?;
        let objects = Objects::open(root.join("store"))?;
        Ok(Self {
            excluded: vec![root.clone()],
            workspace,
            older: Older::find(&root),
            objects,
            root,
            mutation: Mutex::new(()),
        })
    }

    /// Leaves `path` out of every checkpoint and rewind, for a folder the
    /// engine keeps open while the session runs, such as a session root set
    /// inside the workspace: restoring its live database would fail.
    #[must_use]
    pub fn excluding(mut self, path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if !self.excluded.contains(&path) {
            self.excluded.push(path);
        }
        self
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Takes a snapshot of the workspace.
    pub fn create(&self, label: &str) -> Result<Checkpoint, CheckpointError> {
        Ok(self.create_listed(label)?.0)
    }

    /// Takes a snapshot of the workspace and says what is in it.
    pub fn create_listed(&self, label: &str) -> Result<(Checkpoint, Manifest), CheckpointError> {
        let label = sanitize_label(label)?;
        let _guard = self.lock()?;
        let (walked, walked_at, hashes) =
            self.walk_and(|walked, walked_at| self.store_files(walked, walked_at))?;
        let mut entries = Vec::with_capacity(walked.files.len());
        for (file, blob) in walked.files.iter().zip(hashes) {
            entries.push(FileEntry {
                path: file.path.clone(),
                mode: file.mode,
                blob,
                size: file.size,
            });
        }
        let manifest = Manifest::new(entries, walked.empty_dirs)?;
        let last = self.objects.ids()?.pop().unwrap_or(0);
        let last = last.max(self.older.as_ref().map_or(0, Older::last_id));
        let id = last
            .checked_add(1)
            .ok_or_else(|| CheckpointError::Corrupt("checkpoint id overflow".to_string()))?;
        let seconds = walked_at
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_secs()).ok())
            .unwrap_or(0);
        let record = self.objects.record(id, seconds, &label, &manifest)?;
        Ok((described(record, &manifest), manifest))
    }

    /// Writes one file of a snapshot, as it was, to `to`.
    pub fn copy_out(&self, file: &FileEntry, to: &Path) -> Result<(), CheckpointError> {
        let mut out = std::fs::File::create(to).map_err(|error| CheckpointError::io(to, error))?;
        self.objects.reader().copy(&file.blob, &mut out)
    }

    /// Which of these files, gone from their place, are somewhere else in the
    /// workspace now with the same content.
    pub fn moved(&self, files: &[&FileEntry]) -> Result<Vec<bool>, CheckpointError> {
        let sizes: BTreeSet<u64> = files.iter().map(|file| file.size).collect();
        let walked = walk::snapshot_set(&self.workspace, &self.excluded)?;
        let alike: Vec<&walk::WalkedFile> = walked
            .files
            .iter()
            .filter(|file| sizes.contains(&file.size))
            .collect();
        let there = self.objects.hash(&sources(&alike)?)?;
        Ok(files
            .iter()
            .map(|file| there.contains(&file.blob))
            .collect())
    }

    /// Every checkpoint, oldest first.
    pub fn list(&self) -> Result<Vec<Checkpoint>, CheckpointError> {
        let mut all = BTreeMap::new();
        if let Some(older) = &self.older {
            // Without git, or with a damaged store, they cannot be used.
            for record in older.list().unwrap_or_default() {
                if let Ok(manifest) = older.manifest(&record.commit) {
                    all.insert(record.id, described(record, &manifest));
                }
            }
        }
        for id in self.objects.ids()? {
            if let Some((record, manifest)) = self.objects.load(id)? {
                all.insert(id, described(record, &manifest));
            }
        }
        Ok(all.into_values().collect())
    }

    /// Loads one checkpoint and its manifest.
    pub fn load(&self, id: CheckpointId) -> Result<(Checkpoint, Manifest), CheckpointError> {
        let (record, manifest) = match self.objects.load(id.0)? {
            Some(found) => found,
            None => self.bring_over(id)?,
        };
        Ok((described(record, &manifest), manifest))
    }

    /// Copies a checkpoint out of the old store.
    fn bring_over(&self, id: CheckpointId) -> Result<(Record, Manifest), CheckpointError> {
        let unknown = || CheckpointError::Unknown(id);
        let older = self.older.as_ref().ok_or_else(unknown)?;
        let record = older.list()?.into_iter().find(|record| record.id == id.0);
        let record = record.ok_or_else(unknown)?;
        let mut files = older.manifest(&record.commit)?;
        let empty_dirs = files.empty_dirs().to_vec();
        let mut contents = older.contents()?;
        let mut brought = Vec::with_capacity(files.len());
        let mut held: (Vec<FileEntry>, Vec<Source>, u64) = Default::default();
        let mut keep = |held: &mut (Vec<FileEntry>, Vec<Source>, u64)| {
            let (entries, sources, _) = std::mem::take(held);
            for (entry, blob) in entries.into_iter().zip(self.objects.put(&sources)?) {
                brought.push(FileEntry { blob, ..entry });
            }
            Ok::<(), CheckpointError>(())
        };
        for file in files.files() {
            held.1.push(Source::Bytes(contents.read_blob(&file.blob)?));
            held.0.push(file.clone());
            held.2 += file.size;
            if held.2 > BROUGHT_BYTES {
                keep(&mut held)?;
            }
        }
        keep(&mut held)?;
        files = Manifest::new(brought, empty_dirs)?;
        let seconds = record.created_at_ms / 1000;
        let record = self.objects.record(id.0, seconds, &record.label, &files)?;
        Ok((record, files))
    }

    /// Computes what a rewind would change and which side effects it cannot
    /// undo.
    pub fn plan_rewind(
        &self,
        id: CheckpointId,
        side_effects: &[SideEffect],
    ) -> Result<RewindPlan, CheckpointError> {
        let (checkpoint, manifest) = self.load(id)?;
        let current = self.current_state()?;

        let mut restore = Vec::new();
        for entry in manifest.files() {
            let unchanged = current
                .files
                .get(&entry.path)
                .is_some_and(|file| file.mode == entry.mode && file.blob == entry.blob);
            if !unchanged {
                restore.push(entry.clone());
            }
        }
        let delete: Vec<String> = current
            .files
            .keys()
            .filter(|path| manifest.file(path).is_none())
            .cloned()
            .collect();
        let keep = kept_dirs(&manifest);
        let remove_dirs: Vec<String> = current
            .empty_dirs
            .iter()
            .filter(|dir| !keep.contains(*dir))
            .cloned()
            .collect();
        let create_dirs: Vec<String> = manifest
            .empty_dirs()
            .iter()
            .filter(|dir| !self.workspace.join(dir.as_str()).is_dir())
            .cloned()
            .collect();

        let known: BTreeSet<String> = current.files.keys().cloned().collect();
        let (extras, truncated) =
            walk::extra_files(&self.workspace, &self.excluded, &known, WARNING_CAP)?;
        let mut warnings = Vec::new();
        for extra in extras {
            let changed = extra
                .modified_ms
                .is_none_or(|modified| modified >= checkpoint.created_at_ms);
            if changed {
                warnings.push(RewindWarning::UncheckpointedFile {
                    path: PathBuf::from(extra.path),
                });
            }
        }
        if truncated {
            warnings.push(RewindWarning::UncheckpointedFilesTruncated {
                scanned: WARNING_CAP,
            });
        }
        for effect in side_effects {
            warnings.push(RewindWarning::ExternalSideEffect {
                description: effect.describe(),
            });
        }

        Ok(RewindPlan {
            checkpoint: id,
            restore,
            delete,
            remove_dirs,
            create_dirs,
            warnings,
            acknowledged: false,
            fingerprint: fingerprint(&current.files),
        })
    }

    /// Restores a plan. A plan with unacknowledged warnings is refused, and a
    /// plan computed against a different workspace state is refused.
    pub fn apply(&self, plan: &RewindPlan) -> Result<RewindOutcome, CheckpointError> {
        if plan.requires_acknowledgement() {
            return Err(CheckpointError::UnacknowledgedWarnings {
                count: plan.warnings.len(),
            });
        }
        let _guard = self.lock()?;
        let (_, manifest) = self.load(plan.checkpoint)?;
        validate_plan(plan, &manifest)?;

        let current = self.current_state()?;
        if fingerprint(&current.files) != plan.fingerprint {
            return Err(CheckpointError::StalePlan);
        }

        let mut deleted = 0;
        let mut prune_from = Vec::new();
        for path in &plan.delete {
            let absolute = self.absolute(path)?;
            match std::fs::remove_file(&absolute) {
                Ok(()) => {
                    deleted += 1;
                    if let Some(parent) = absolute.parent() {
                        prune_from.push(parent.to_path_buf());
                    }
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(CheckpointError::io(&absolute, error)),
            }
        }

        let mut restored = 0;
        let mut reader = self.objects.reader();
        for entry in &plan.restore {
            let absolute = self.absolute(&entry.path)?;
            // `is_dir()` follows a symlink, so a link pointing at a directory
            // would look like a directory. Only a real directory blocks the
            // restore; a link is replaced by the rename below.
            let real_directory = std::fs::symlink_metadata(&absolute)
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false);
            if real_directory {
                std::fs::remove_dir(&absolute).map_err(|_| {
                    CheckpointError::BlockedByDirectory {
                        path: absolute.clone(),
                    }
                })?;
            }
            let parent = absolute.parent().ok_or_else(|| {
                CheckpointError::Corrupt(format!("{} has no parent", absolute.display()))
            })?;
            std::fs::create_dir_all(parent).map_err(|error| CheckpointError::io(parent, error))?;
            let temp = parent.join(format!(
                ".ramharness-restore-{}-{restored}",
                std::process::id()
            ));
            if entry.mode.is_symlink() {
                let mut target = Vec::new();
                reader.copy(&entry.blob, &mut target)?;
                let target = String::from_utf8(target).map_err(|_| {
                    CheckpointError::Corrupt(format!(
                        "symlink target for {} is not UTF-8",
                        entry.path
                    ))
                })?;
                create_symlink(Path::new(&target), &temp)?;
            } else {
                let mut file = std::fs::File::create(&temp)
                    .map_err(|error| CheckpointError::io(&temp, error))?;
                reader.copy(&entry.blob, &mut file)?;
                file.sync_all()
                    .map_err(|error| CheckpointError::io(&temp, error))?;
                drop(file);
                set_mode(&temp, entry.mode)?;
            }
            std::fs::rename(&temp, &absolute).map_err(|error| {
                let _ = std::fs::remove_file(&temp);
                CheckpointError::io(&absolute, error)
            })?;
            restored += 1;
        }

        let mut created_dirs = 0;
        for dir in &plan.create_dirs {
            let absolute = self.absolute(dir)?;
            if !absolute.is_dir() {
                std::fs::create_dir_all(&absolute)
                    .map_err(|error| CheckpointError::io(&absolute, error))?;
                created_dirs += 1;
            }
        }

        for dir in &plan.remove_dirs {
            let absolute = self.absolute(dir)?;
            // Best effort: a directory that gained contents since the plan was
            // made is left alone.
            let _ = std::fs::remove_dir(&absolute);
        }

        prune_empty_dirs(&self.workspace, &self.root, &manifest, prune_from);

        Ok(RewindOutcome {
            checkpoint: plan.checkpoint,
            restored,
            deleted,
            created_dirs,
            warnings: plan.warnings.clone(),
        })
    }

    /// Plans and applies in one call. `acknowledge` accepts the side-effect
    /// warnings; without it a warned plan is refused.
    pub fn rewind(
        &self,
        id: CheckpointId,
        side_effects: &[SideEffect],
        acknowledge: bool,
    ) -> Result<RewindOutcome, CheckpointError> {
        let plan = self.plan_rewind(id, side_effects)?;
        let plan = if acknowledge {
            plan.acknowledge()
        } else {
            plan
        };
        self.apply(&plan)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, ()>, CheckpointError> {
        self.mutation
            .lock()
            .map_err(|_| CheckpointError::Corrupt("checkpoint lock is poisoned".to_string()))
    }

    /// Stores the workspace's files ahead of [`Self::create`], which is then
    /// quick. For a caller that expects a change and has time now. Leaves
    /// very large folders alone: there may never be a change to pay for.
    pub fn warm(&self) -> Result<(), CheckpointError> {
        let _guard = self.lock()?;
        self.walk_and(|walked, walked_at| {
            let bytes: u64 = walked.files.iter().map(|file| file.size).sum();
            if walked.files.len() <= WARM_MAX_FILES && bytes <= WARM_MAX_BYTES {
                self.store_files(walked, walked_at)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Walks the workspace and reads what it found with `read`. Programs make
    /// and remove temporary files at any time: when one of the walked files is
    /// gone by the time it is read, it all starts over, a few times.
    fn walk_and<T>(
        &self,
        read: impl Fn(&walk::Walked, SystemTime) -> Result<T, CheckpointError>,
    ) -> Result<(walk::Walked, SystemTime, T), CheckpointError> {
        let mut again = 3;
        loop {
            let walked_at = SystemTime::now();
            let walked = walk::snapshot_set(&self.workspace, &self.excluded)?;
            match read(&walked, walked_at) {
                Ok(value) => return Ok((walked, walked_at, value)),
                Err(error) => {
                    let gone = |file: &walk::WalkedFile| file.absolute.symlink_metadata().is_err();
                    if again == 0 || !walked.files.iter().any(gone) {
                        return Err(error);
                    }
                    again -= 1;
                }
            }
        }
    }

    /// The blob of every walked file, and a note of them for the next time.
    fn store_files(
        &self,
        walked: &walk::Walked,
        walked_at: SystemTime,
    ) -> Result<Vec<String>, CheckpointError> {
        let known = Known::load(self.objects.dir());
        self.objects.look_for_new();
        let mut blobs: Vec<Option<String>> = walked
            .files
            .iter()
            .map(|file| known.blob(&file.path, &file.stamp))
            .map(|blob| blob.filter(|blob| self.objects.has(blob)))
            .map(|blob| blob.map(str::to_string))
            .collect();
        let missing: Vec<&walk::WalkedFile> = walked
            .files
            .iter()
            .zip(&blobs)
            .filter_map(|(file, blob)| blob.is_none().then_some(file))
            .collect();
        let mut stored = self.objects.put(&sources(&missing)?)?.into_iter();
        let blobs: Vec<String> = blobs
            .iter_mut()
            .filter_map(|blob| blob.take().or_else(|| stored.next()))
            .collect();
        Known::save(
            self.objects.dir(),
            walked_at,
            walked
                .files
                .iter()
                .zip(&blobs)
                .filter(|(file, _)| !by_itself(file))
                .map(|(file, blob)| (file.path.as_str(), file.stamp, blob.as_str())),
        );
        Ok(blobs)
    }

    fn current_state(&self) -> Result<CurrentState, CheckpointError> {
        // A rewind overwrites files, so it reads every one again.
        let (walked, _, hashes) = self.walk_and(|walked, _| {
            let files: Vec<&walk::WalkedFile> = walked.files.iter().collect();
            self.objects.hash(&sources(&files)?)
        })?;
        let mut state = CurrentState {
            files: BTreeMap::new(),
            empty_dirs: walked.empty_dirs,
        };
        for (file, blob) in walked.files.into_iter().zip(hashes) {
            state.files.insert(
                file.path,
                CurrentFile {
                    mode: file.mode,
                    blob,
                    size: file.size,
                },
            );
        }
        Ok(state)
    }

    fn absolute(&self, relative: &str) -> Result<PathBuf, CheckpointError> {
        validate_relative(relative)?;
        let mut path = self.workspace.clone();
        for part in relative.split('/') {
            path.push(part);
        }
        if !path.starts_with(&self.workspace) {
            return Err(CheckpointError::UnsafePath {
                path: relative.to_string(),
            });
        }
        Ok(path)
    }
}

fn validate_plan(plan: &RewindPlan, manifest: &Manifest) -> Result<(), CheckpointError> {
    for entry in &plan.restore {
        let known = manifest.file(&entry.path).ok_or_else(|| {
            CheckpointError::Corrupt(format!(
                "restore path {} is not in the checkpoint",
                entry.path
            ))
        })?;
        if known.mode != entry.mode || known.blob != entry.blob {
            return Err(CheckpointError::Corrupt(format!(
                "restore entry {} does not match the checkpoint",
                entry.path
            )));
        }
    }
    for path in &plan.delete {
        if manifest.file(path).is_some() {
            return Err(CheckpointError::Corrupt(format!(
                "delete path {path} is part of the checkpoint"
            )));
        }
    }
    let keep = kept_dirs(manifest);
    for dir in &plan.remove_dirs {
        if keep.contains(dir) {
            return Err(CheckpointError::Corrupt(format!(
                "directory {dir} belongs to the checkpoint"
            )));
        }
    }
    for dir in &plan.create_dirs {
        if !manifest
            .empty_dirs()
            .iter()
            .any(|candidate| candidate == dir)
        {
            return Err(CheckpointError::Corrupt(format!(
                "directory {dir} is not an empty directory of the checkpoint"
            )));
        }
    }
    Ok(())
}

/// Removes directories that the rewind emptied, stopping at the workspace
/// root, the shadow store, a directory the checkpoint kept, or any directory
/// that still has contents.
fn prune_empty_dirs(workspace: &Path, root: &Path, manifest: &Manifest, candidates: Vec<PathBuf>) {
    let keep = kept_dirs(manifest);
    for candidate in candidates {
        let mut current = candidate;
        while current.as_path() != workspace
            && current.starts_with(workspace)
            && !current.starts_with(root)
        {
            let Ok(relative) = current.strip_prefix(workspace) else {
                break;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if keep.contains(&relative) {
                break;
            }
            let empty = std::fs::read_dir(&current)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if !empty {
                break;
            }
            if std::fs::remove_dir(&current).is_err() {
                break;
            }
            let Some(parent) = current.parent() else {
                break;
            };
            current = parent.to_path_buf();
        }
    }
}

fn kept_dirs(manifest: &Manifest) -> BTreeSet<String> {
    let mut keep = BTreeSet::new();
    for entry in manifest.files() {
        for parent in ancestors(&entry.path) {
            keep.insert(parent);
        }
    }
    for dir in manifest.empty_dirs() {
        keep.insert(dir.clone());
    }
    keep
}

fn ancestors(path: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            break;
        }
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(part);
        result.push(current.clone());
    }
    result
}

fn fingerprint(current: &BTreeMap<String, CurrentFile>) -> String {
    let mut hasher = Sha256::new();
    for (path, file) in current {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(file.mode.octal().as_bytes());
        hasher.update(b"\0");
        hasher.update(file.blob.as_bytes());
        hasher.update(b"\n");
    }
    hex(hasher.finalize().as_slice())
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(DIGITS[(byte >> 4) as usize] as char);
        text.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    text
}

fn sanitize_label(label: &str) -> Result<String, CheckpointError> {
    let label = label.trim();
    if label.is_empty() {
        return Err(CheckpointError::InvalidLabel(
            "the label is empty".to_string(),
        ));
    }
    if label.chars().any(char::is_control) {
        return Err(CheckpointError::InvalidLabel(
            "the label contains a control character".to_string(),
        ));
    }
    if label.len() > 200 {
        return Err(CheckpointError::InvalidLabel(
            "the label is longer than 200 bytes".to_string(),
        ));
    }
    Ok(label.to_string())
}

fn described(record: Record, manifest: &Manifest) -> Checkpoint {
    Checkpoint {
        id: CheckpointId(record.id),
        label: record.label,
        commit: record.commit,
        created_at_ms: record.created_at_ms,
        files: manifest.len(),
        bytes: manifest.total_bytes(),
        empty_dirs: manifest.empty_dirs().len(),
    }
}

/// What to read for each file: a symlink stands for its target.
fn sources(files: &[&walk::WalkedFile]) -> Result<Vec<Source>, CheckpointError> {
    files
        .iter()
        .map(|file| {
            if !file.mode.is_symlink() {
                return Ok(Source::File {
                    path: file.absolute.clone(),
                    size: file.size,
                });
            }
            let target = std::fs::read_link(&file.absolute)
                .map_err(|error| CheckpointError::io(&file.absolute, error))?;
            let target = target
                .to_str()
                .ok_or_else(|| CheckpointError::UnsupportedPath {
                    path: file.absolute.clone(),
                })?;
            Ok(Source::Bytes(target.as_bytes().to_vec()))
        })
        .collect()
}

/// Not in the list of known files, which has a line for each: symlinks, and
/// names with a newline.
fn by_itself(file: &walk::WalkedFile) -> bool {
    file.mode.is_symlink() || has_newline(&file.path)
}

fn has_newline(path: &str) -> bool {
    path.contains(['\n', '\r'])
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: FileMode) -> Result<(), CheckpointError> {
    use std::os::unix::fs::PermissionsExt;

    let bits = if mode == FileMode::Executable {
        0o755
    } else {
        0o644
    };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits))
        .map_err(|error| CheckpointError::io(path, error))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: FileMode) -> Result<(), CheckpointError> {
    Ok(())
}

#[cfg(unix)]
fn create_symlink(target: &Path, link: &Path) -> Result<(), CheckpointError> {
    std::os::unix::fs::symlink(target, link)
        .map_err(|error| CheckpointError::SymlinkUnsupported(error.to_string()))
}

#[cfg(windows)]
fn create_symlink(target: &Path, link: &Path) -> Result<(), CheckpointError> {
    std::os::windows::fs::symlink_file(target, link)
        .map_err(|error| CheckpointError::SymlinkUnsupported(error.to_string()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use pretty_assertions::assert_eq;

    use super::*;

    fn store() -> (tempfile::TempDir, tempfile::TempDir, CheckpointStore) {
        let workspace = tempfile::tempdir().expect("workspace");
        let root = tempfile::tempdir().expect("root");
        let store = CheckpointStore::open(workspace.path(), root.path()).expect("store");
        (workspace, root, store)
    }

    fn write(workspace: &Path, relative: &str, contents: &[u8]) {
        let path = workspace.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, contents).expect("write");
    }

    #[test]
    fn a_file_that_goes_away_meanwhile_does_not_cost_the_checkpoint() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "keep.txt", b"keep");
        write(workspace.path(), "passing.tmp", b"gone soon");
        let (walked, _, hashes) = store
            .walk_and(|walked, at| {
                let _ = fs::remove_file(workspace.path().join("passing.tmp"));
                store.store_files(walked, at)
            })
            .expect("a second look");
        assert_eq!(walked.files.len(), 1);
        assert_eq!(hashes.len(), 1);
    }

    #[test]
    fn create_and_list_round_trip() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "a.txt", b"hello\n");
        write(workspace.path(), "dir/b.rs", b"fn main() {}\n");

        let checkpoint = store.create("before edit").expect("create");
        assert_eq!(checkpoint.id.get(), 1);
        assert_eq!(checkpoint.files, 2);
        assert!(checkpoint.bytes > 0);

        let list = store.list().expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].label, "before edit");
        assert_eq!(list[0].id, checkpoint.id);

        let (loaded, manifest) = store.load(checkpoint.id).expect("load");
        assert_eq!(loaded, checkpoint);
        assert_eq!(manifest.len(), 2);
    }

    #[test]
    fn a_clean_workspace_plans_a_noop() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "a.txt", b"hello\n");
        let checkpoint = store.create("base").expect("create");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");

        assert!(plan.is_noop());
        assert!(plan.warnings.is_empty());
        let outcome = store.apply(&plan).expect("apply");
        assert_eq!(outcome.restored, 0);
        assert_eq!(outcome.deleted, 0);
    }

    #[test]
    fn a_modified_file_is_restored_byte_for_byte() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "a.txt", b"original\r\nbytes\x00\xff");
        let checkpoint = store.create("base").expect("create");
        write(workspace.path(), "a.txt", b"changed");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        assert_eq!(plan.restore.len(), 1);
        assert_eq!(plan.delete.len(), 0);

        store.apply(&plan).expect("apply");
        assert_eq!(
            fs::read(workspace.path().join("a.txt")).expect("read"),
            b"original\r\nbytes\x00\xff"
        );
    }

    #[test]
    fn a_new_file_is_deleted_and_its_empty_directory_pruned() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "keep.txt", b"keep");
        let checkpoint = store.create("base").expect("create");
        write(workspace.path(), "new/deep/file.txt", b"new");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        assert_eq!(plan.delete, vec!["new/deep/file.txt".to_string()]);

        store.apply(&plan).expect("apply");
        assert!(!workspace.path().join("new").exists());
        assert!(workspace.path().join("keep.txt").exists());
    }

    #[test]
    fn a_deleted_file_is_recreated() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "gone.txt", b"restore me");
        let checkpoint = store.create("base").expect("create");
        fs::remove_file(workspace.path().join("gone.txt")).expect("remove");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        assert_eq!(plan.restore.len(), 1);
        store.apply(&plan).expect("apply");

        assert_eq!(
            fs::read(workspace.path().join("gone.txt")).expect("read"),
            b"restore me"
        );
    }

    #[test]
    fn an_empty_directory_is_recreated() {
        let (workspace, _root, store) = store();
        fs::create_dir_all(workspace.path().join("empty/nested")).expect("dirs");
        let checkpoint = store.create("base").expect("create");
        fs::remove_dir_all(workspace.path().join("empty")).expect("remove");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        assert_eq!(plan.create_dirs, vec!["empty/nested".to_string()]);
        store.apply(&plan).expect("apply");

        assert!(workspace.path().join("empty/nested").is_dir());
    }

    #[test]
    fn an_ignored_file_is_warned_about_and_left_in_place() {
        let (workspace, _root, store) = store();
        write(workspace.path(), ".gitignore", b"build/\n");
        write(workspace.path(), "a.txt", b"a");
        let checkpoint = store.create("base").expect("create");
        write(workspace.path(), "build/out.bin", b"generated");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        assert!(plan.requires_acknowledgement());
        assert!(plan
            .warnings
            .iter()
            .any(|warning| matches!(warning, RewindWarning::UncheckpointedFile { path } if path == Path::new("build/out.bin"))));

        let error = store.apply(&plan).expect_err("unacknowledged");
        assert_eq!(error, CheckpointError::UnacknowledgedWarnings { count: 1 });

        store.apply(&plan.acknowledge()).expect("apply");
        assert_eq!(
            fs::read(workspace.path().join("build/out.bin")).expect("read"),
            b"generated"
        );
    }

    #[test]
    fn a_reported_side_effect_is_warned_about() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "a.txt", b"a");
        let checkpoint = store.create("base").expect("create");

        let plan = store
            .plan_rewind(
                checkpoint.id,
                &[SideEffect::Shell {
                    command: "npm install".to_string(),
                }],
            )
            .expect("plan");

        assert_eq!(plan.warnings.len(), 1);
        assert!(plan.warnings[0].describe().contains("npm install"));
        assert!(store.apply(&plan).is_err());
        assert!(store.apply(&plan.acknowledge()).is_ok());
    }

    #[test]
    fn a_plan_is_stale_after_the_workspace_changes() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "a.txt", b"a");
        let checkpoint = store.create("base").expect("create");
        write(workspace.path(), "a.txt", b"changed");
        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        write(workspace.path(), "a.txt", b"changed again");

        assert_eq!(store.apply(&plan), Err(CheckpointError::StalePlan));
    }

    #[test]
    fn a_non_empty_directory_blocks_a_restore() {
        let (workspace, _root, store) = store();
        write(workspace.path(), ".gitignore", b"ignored/\n");
        write(workspace.path(), "x", b"file");
        let checkpoint = store.create("base").expect("create");
        fs::remove_file(workspace.path().join("x")).expect("remove");
        write(workspace.path(), "x/ignored/keep.bin", b"keep");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        let error = store.apply(&plan.acknowledge()).expect_err("blocked");
        assert!(matches!(error, CheckpointError::BlockedByDirectory { .. }));
    }

    #[test]
    fn an_empty_directory_created_after_the_checkpoint_is_removed() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "a.txt", b"a");
        let checkpoint = store.create("base").expect("create");
        fs::create_dir_all(workspace.path().join("scratch")).expect("dir");

        let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
        assert_eq!(plan.remove_dirs, vec!["scratch".to_string()]);
        store.apply(&plan).expect("apply");

        assert!(!workspace.path().join("scratch").exists());
    }

    #[test]
    fn a_store_inside_the_workspace_is_not_snapshotted() {
        let workspace = tempfile::tempdir().expect("workspace");
        let store = CheckpointStore::open(workspace.path(), workspace.path().join(".store"))
            .expect("store");
        write(workspace.path(), "a.txt", b"a");

        let checkpoint = store.create("base").expect("create");
        let (_, manifest) = store.load(checkpoint.id).expect("load");

        assert_eq!(manifest.len(), 1);
        assert_eq!(manifest.files()[0].path, "a.txt");
    }

    #[test]
    fn many_files_are_packed_and_restored_byte_for_byte() {
        let (workspace, _root, store) = store();
        let bytes = |index: usize| {
            let mut bytes = format!("file {index}\r\nblob\ndone\n\0").into_bytes();
            bytes.extend(vec![(index % 251) as u8; index * 37]);
            bytes
        };
        write(workspace.path(), ".gitattributes", b"* text=auto eol=lf\n");
        write(workspace.path(), "empty", b"");
        for index in 0..120 {
            write(
                workspace.path(),
                &format!("d{}/f{index}", index % 7),
                &bytes(index),
            );
        }
        store.warm().expect("warm");
        let first = store.create("many").expect("create");
        let second = store.create("again").expect("create");
        assert_eq!((first.files, second.files), (122, 122));
        assert_eq!(
            store.load(first.id).expect("load").1,
            store.load(second.id).expect("load").1
        );
        for index in 0..120 {
            write(
                workspace.path(),
                &format!("d{}/f{index}", index % 7),
                b"gone",
            );
        }
        store.rewind(second.id, &[], true).expect("rewind");
        for index in 0..120 {
            let path = workspace.path().join(format!("d{}/f{index}", index % 7));
            assert_eq!(std::fs::read(path).expect("read"), bytes(index));
        }
    }

    #[test]
    fn a_known_file_is_read_again_once_it_changes() {
        let (workspace, _root, store) = store();
        write(workspace.path(), "a", b"one");
        write(workspace.path(), "b", b"same");
        let old = SystemTime::now() - std::time::Duration::from_secs(600);
        let date = |name: &str, time| {
            std::fs::File::options()
                .write(true)
                .open(workspace.path().join(name))
                .expect("open")
                .set_modified(time)
                .expect("time");
        };
        date("a", old);
        date("b", old);
        let blob = |checkpoint: &Checkpoint, name: &str| {
            let (_, manifest) = store.load(checkpoint.id).expect("load");
            let entry = manifest.files().iter().find(|file| file.path == name);
            entry.expect("entry").blob.clone()
        };
        let first = store.create("first").expect("create");
        // Same length: only the time tells.
        write(workspace.path(), "a", b"two");
        let second = store.create("second").expect("create");
        // Changed twice within the settling time, back to the same stamp or not.
        write(workspace.path(), "a", b"six");
        let third = store.create("third").expect("create");
        let ids: BTreeSet<_> = [&first, &second, &third].map(|c| blob(c, "a")).into();
        assert_eq!(ids.len(), 3);
        assert_eq!(blob(&first, "b"), blob(&third, "b"));
    }

    #[test]
    fn labels_are_validated() {
        let (_workspace, _root, store) = store();
        assert!(matches!(
            store.create(""),
            Err(CheckpointError::InvalidLabel(_))
        ));
        assert!(matches!(
            store.create("bad\nlabel"),
            Err(CheckpointError::InvalidLabel(_))
        ));
        assert!(store.create("  padded  ").is_ok());
    }

    #[test]
    fn an_unknown_checkpoint_is_rejected() {
        let (_workspace, _root, store) = store();
        let error = store.load(CheckpointId(7)).expect_err("unknown");
        assert_eq!(error, CheckpointError::Unknown(CheckpointId(7)));
    }

    #[test]
    fn ancestors_are_the_parent_directories() {
        assert_eq!(
            ancestors("a/b/c.txt"),
            vec!["a".to_string(), "a/b".to_string()]
        );
        assert!(ancestors("a.txt").is_empty());
    }
}
