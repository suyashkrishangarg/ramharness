//! Files of the user's that a command removed or emptied without saying so.
//!
//! A program can take a file along that nobody asked it to: opening a
//! database folds its journal in and deletes it, `sort f > f` empties `f`, a
//! clean-up script goes too far. The snapshot from before the turn's first
//! change still has them, so the model is told, once a file, and handed a
//! copy. A file the command names itself is gone on purpose, and one that is
//! elsewhere in the workspace now was moved.

use std::collections::BTreeSet;
use std::path::Path;

use ram_checkpoint::FileEntry;
use ram_checkpoint::Manifest;

/// Larger folders are not looked through after every command.
const MAX_FILES: usize = 2_000;
/// How many files are named and copied; the rest are counted.
const NAMED: usize = 5;

/// The files that were there before the turn changed anything.
#[derive(Debug)]
pub struct Before {
    files: Vec<FileEntry>,
    told: BTreeSet<String>,
}

/// One file that is not what it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    pub file: FileEntry,
    /// Still there, with nothing in it.
    pub emptied: bool,
}

impl Before {
    /// `None` when the workspace is too large to be watched.
    pub fn new(manifest: &Manifest) -> Option<Self> {
        (manifest.len() <= MAX_FILES).then(|| Self {
            files: manifest.files().to_vec(),
            told: BTreeSet::new(),
        })
    }

    /// An edit tool changed `path`: if it is gone now, that was meant.
    pub fn edited(&mut self, root: &Path, path: &str) {
        let path = path.replace('\\', "/");
        let path = path.trim_start_matches("./");
        if root.join(path).symlink_metadata().is_err() {
            let inside = under(path, root);
            self.told.insert(inside);
        }
    }

    /// Before a command runs: what is gone by now was the user, a subagent
    /// or a job, and is not the command's doing.
    pub fn settle(&mut self, root: &Path) {
        self.lost(root, "");
    }

    /// The files `command` took along, each reported once a turn.
    pub fn lost(&mut self, root: &Path, command: &str) -> Vec<Lost> {
        let mut lost = Vec::new();
        let named = named(command, root);
        for file in &self.files {
            if self.told.contains(&file.path) {
                continue;
            }
            let emptied = match root.join(&file.path).symlink_metadata() {
                Ok(now) if file.size > 0 && now.is_file() && now.len() == 0 => true,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                _ => continue,
            };
            self.told.insert(file.path.clone());
            let meant = || {
                mentions(command, &file.path) || named.iter().any(|name| covers(name, &file.path))
            };
            if emptied || !meant() {
                lost.push(Lost {
                    file: file.clone(),
                    emptied,
                });
            }
        }
        lost
    }
}

/// Whether the file's name stands in the command as it is, spaces and all.
fn mentions(command: &str, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || "-_.~".contains(c));
    command.match_indices(name).any(|(at, _)| {
        !part(command[..at].chars().next_back()) && !part(command[at + name.len()..].chars().next())
    })
}

/// `path` as the snapshot writes it.
fn under(path: &str, root: &Path) -> String {
    let root = root.to_string_lossy().replace('\\', "/");
    path.strip_prefix(root.as_str())
        .unwrap_or(path)
        .trim_start_matches('/')
        .to_string()
}

/// The words of a command that may name files, as paths. What `cd` goes to
/// is where it works, not what it removes.
fn named(command: &str, root: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let mut before = "";
    for word in command.split(|c: char| c.is_whitespace() || "\"'`;|&<>(){}=,".contains(c)) {
        if word.is_empty() {
            continue;
        }
        if !["cd", "pushd", "Set-Location", "-C"].contains(&before) {
            let word = word.replace('\\', "/");
            let word = under(word.trim_start_matches("./"), root);
            let word = word.trim_end_matches('/');
            if !["", ".", "*", ".*", "*.*", "**"].contains(&word) {
                names.push(word.to_string());
            }
        }
        before = word;
    }
    names
}

/// Whether `name` stands for `path` or a folder it is in.
fn covers(name: &str, path: &str) -> bool {
    if path == name
        || path
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        return true;
    }
    // From another folder, only the last part can be compared.
    let last = name.rsplit('/').next().unwrap_or(name);
    path.split('/').any(|part| match last.split_once('*') {
        _ if last.is_empty() => false,
        None => part == last,
        // `*` alone in some folder: that folder was named above.
        Some(("", "")) => false,
        Some((start, rest)) => {
            let end = rest.rsplit('*').next().unwrap_or(rest);
            part.len() >= start.len() + end.len() && part.starts_with(start) && part.ends_with(end)
        }
    }) || name
        .strip_suffix("/*")
        .is_some_and(|folder| covers(folder, path))
}

/// The note for the model: which files, and where their copies are.
pub fn note(lost: &[Lost], copy: impl Fn(&FileEntry) -> Option<String>) -> String {
    if lost.is_empty() {
        return String::new();
    }
    let mut text = format!(
        "[harness] {} from before you started {} by this command:",
        if lost.len() == 1 { "A file" } else { "Files" },
        if lost.len() == 1 {
            "was lost"
        } else {
            "were lost"
        },
    );
    for one in lost.iter().take(NAMED) {
        let what = if one.emptied { "now empty" } else { "gone" };
        text.push_str(&format!("\n- {} ({what})", one.file.path));
        if let Some(path) = copy(&one.file) {
            text.push_str(&format!(", copy from before: {path}"));
        }
    }
    if lost.len() > NAMED {
        text.push_str(&format!("\n- and {} more", lost.len() - NAMED));
    }
    text.push_str("\nIf that was not meant, copy it back before you go on.");
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use ram_checkpoint::FileMode;

    fn before(paths: &[&str]) -> Before {
        let files = paths
            .iter()
            .map(|path| FileEntry {
                path: (*path).to_string(),
                mode: FileMode::File,
                blob: "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".to_string(),
                size: 3,
            })
            .collect();
        let manifest = Manifest::new(files, Vec::new()).expect("manifest");
        Before::new(&manifest).expect("small")
    }

    fn paths(lost: &[Lost]) -> Vec<&str> {
        lost.iter().map(|one| one.file.path.as_str()).collect()
    }

    #[test]
    fn a_file_taken_along_is_told_once_and_one_named_is_not() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        std::fs::create_dir(root.join("data")).expect("data");
        std::fs::write(root.join("data/main.db"), "abc").expect("db");
        std::fs::write(root.join("list.txt"), "").expect("list");
        let all = ["data/main.db", "data/main.db-wal", "list.txt", "old.log"];
        let mut seen = before(&all);
        let lost = seen.lost(root, "cd data && sqlite3 main.db '.tables'; rm ../old.log");
        assert_eq!(paths(&lost), ["data/main.db-wal", "list.txt"]);
        assert_eq!([lost[0].emptied, lost[1].emptied], [false, true]);
        assert!(seen.lost(root, "ls").is_empty());
        let mut seen = before(&["cat (1).jpg", "cat (1).jpg.bak"]);
        let lost = seen.lost(root, "mv 'cat (1).jpg' pictures/");
        assert_eq!(paths(&lost), ["cat (1).jpg.bak"]);
    }

    #[test]
    fn what_a_command_names_is_meant() {
        let root = Path::new("/work/shop");
        let meant =
            |command: &str, path: &str| named(command, root).iter().any(|name| covers(name, path));
        for command in [
            "rm -rf build/",
            "rm -rf ./build",
            "rm -r /work/shop/build",
            "mv build out",
            "rm build/*",
            "rm build/a.o",
            "cd build && rm *.o",
            "Remove-Item -Recurse 'build\\'",
        ] {
            assert!(meant(command, "build/a.o"), "{command}");
        }
        for command in [
            "rm -rf *",
            "rm -rf .",
            "cd build && make",
            "python tidy.py",
            "rm build/*.log",
            "rm build/a.oo",
        ] {
            assert!(!meant(command, "build/a.o"), "{command}");
        }
    }

    #[test]
    fn a_file_an_edit_deleted_is_no_loss() {
        let dir = tempfile::tempdir().expect("dir");
        let mut seen = before(&["a.txt"]);
        seen.edited(dir.path(), "./a.txt");
        assert!(seen.lost(dir.path(), "ls").is_empty());
    }

    #[test]
    fn what_was_gone_before_is_not_the_commands_doing() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("b.txt"), "abc").expect("b");
        let mut seen = before(&["a.txt", "b.txt"]);
        seen.settle(dir.path());
        std::fs::remove_file(dir.path().join("b.txt")).expect("remove");
        assert_eq!(paths(&seen.lost(dir.path(), "sh tidy.sh")), ["b.txt"]);
    }

    #[test]
    fn the_note_names_a_few_and_counts_the_rest() {
        let dir = tempfile::tempdir().expect("dir");
        let names: Vec<String> = (0..7).map(|n| format!("f{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let lost = before(&names).lost(dir.path(), "sh tidy.sh");
        let note = note(&lost, |file| Some(format!("/kept/{}", file.path)));
        assert!(
            note.contains("- f4 (gone), copy from before: /kept/f4"),
            "{note}"
        );
        assert!(
            note.contains("and 2 more") && !note.contains("f5"),
            "{note}"
        );
    }
}
