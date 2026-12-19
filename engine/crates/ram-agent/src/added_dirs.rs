//! Folders added to a running session (`/add-dir`, `session/add_dir`),
//! handed from the server to the session's loop. They apply from the next
//! turn: the loop uses a copy of its dispatcher with them added, tells the
//! model in a logged note and runs DirectoryAdded hooks.
//!
//! The list is kept in the session's folder, so a resumed session has the
//! same folders; the model already read the note, in the replayed history.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

use ram_tools::ToolDispatcher;
use ram_tools::ToolFailure;

/// One session's added folders.
#[derive(Debug, Default)]
pub struct AddedDirs {
    file: Option<PathBuf>,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    dirs: Vec<PathBuf>,
    /// How many of `dirs` the model has been told about.
    announced: usize,
    /// The dispatcher built for the first `n` folders.
    built: Option<(usize, Arc<ToolDispatcher>)>,
}

impl AddedDirs {
    /// Keeps the list in `file`; folders already in it count as announced.
    pub fn persisted(file: PathBuf) -> Self {
        let dirs: Vec<PathBuf> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<PathBuf>>(&text).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|dir| dir.is_dir())
            .collect();
        let announced = dirs.len();
        Self {
            file: Some(file),
            state: Mutex::new(State {
                dirs,
                announced,
                built: None,
            }),
        }
    }

    /// Adds an existing folder (canonical); `Ok(false)` when it was there.
    pub fn add(&self, dir: &Path) -> Result<(PathBuf, bool), String> {
        let canonical =
            dunce::canonicalize(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        if !canonical.is_dir() {
            return Err(format!("{} is not a folder", canonical.display()));
        }
        let mut state = self.lock();
        if state.dirs.contains(&canonical) {
            return Ok((canonical, false));
        }
        state.dirs.push(canonical.clone());
        if let Some(file) = &self.file {
            let text = serde_json::to_string_pretty(&state.dirs).unwrap_or_default();
            if let Some(parent) = file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(file, text).map_err(|err| format!("{}: {err}", file.display()))?;
        }
        Ok((canonical, true))
    }

    pub fn dirs(&self) -> Vec<PathBuf> {
        self.lock().dirs.clone()
    }

    /// `base` with the added folders, built once per change; `None` when
    /// there are none.
    pub fn dispatcher(
        &self,
        base: &ToolDispatcher,
    ) -> Result<Option<Arc<ToolDispatcher>>, ToolFailure> {
        let mut state = self.lock();
        if state.dirs.is_empty() {
            return Ok(None);
        }
        if let Some((count, built)) = &state.built
            && *count == state.dirs.len()
        {
            return Ok(Some(built.clone()));
        }
        let built = Arc::new(base.with_more_dirs(&state.dirs)?);
        state.built = Some((state.dirs.len(), built.clone()));
        Ok(Some(built))
    }

    /// The folders the model has not been told about yet; they count as
    /// told from now on.
    pub fn take_new(&self) -> Vec<PathBuf> {
        let mut state = self.lock();
        let new = state.dirs[state.announced..].to_vec();
        state.announced = state.dirs.len();
        new
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn folders_are_kept_announced_once_and_reloaded() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("s").join("added_dirs.json");
        let extra = temp.path().join("extra");
        std::fs::create_dir_all(&extra).unwrap();
        let dirs = AddedDirs::persisted(file.clone());
        assert!(dirs.add(&temp.path().join("missing")).is_err());
        let (canonical, new) = dirs.add(&extra).unwrap();
        assert!(new);
        assert!(!dirs.add(&extra).unwrap().1);
        assert_eq!(dirs.take_new(), vec![canonical.clone()]);
        assert!(dirs.take_new().is_empty());
        let resumed = AddedDirs::persisted(file);
        assert_eq!(resumed.dirs(), vec![canonical]);
        assert!(resumed.take_new().is_empty(), "already announced");
    }
}
