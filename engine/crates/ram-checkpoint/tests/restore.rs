//! End-to-end checkpoint and rewind tests.
//!
//! The centrepiece is a deterministic 100-case matrix: each case builds a
//! workspace, checkpoints it, mutates it in several ways, rewinds, and then
//! compares every byte and every directory with the checkpointed state.
//!
//! The other tests prove the safety properties: the user's git index, HEAD and
//! refs are untouched, ignored files are warned about and left in place, a
//! stale plan is refused, and a symlink target is restored rather than
//! followed.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use pretty_assertions::assert_eq;
use ram_checkpoint::CheckpointStore;
use ram_checkpoint::Manifest;
use ram_checkpoint::RewindWarning;
use ram_checkpoint::SideEffect;

fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        panic!("create {}: {error}", parent.display());
    }
    if let Err(error) = fs::write(&path, bytes) {
        panic!("write {}: {error}", path.display());
    }
}

fn read(root: &Path, relative: &str) -> Vec<u8> {
    match fs::read(root.join(relative)) {
        Ok(bytes) => bytes,
        Err(error) => panic!("read {relative}: {error}"),
    }
}

fn collect(
    root: &Path,
    current: &Path,
    files: &mut BTreeMap<String, Vec<u8>>,
    dirs: &mut BTreeSet<String>,
) {
    let entries = match fs::read_dir(current) {
        Ok(entries) => entries,
        Err(error) => panic!("read_dir {}: {error}", current.display()),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => panic!("entry in {}: {error}", current.display()),
        };
        let path = entry.path();
        if entry.file_name() == ".git" {
            continue;
        }
        let relative = match path.strip_prefix(root) {
            Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
            Err(_) => continue,
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => panic!("file type {}: {error}", path.display()),
        };
        if file_type.is_dir() {
            dirs.insert(relative);
            collect(root, &path, files, dirs);
        } else if file_type.is_file() {
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) => panic!("read {}: {error}", path.display()),
            };
            files.insert(relative, bytes);
        }
    }
}

fn snapshot(root: &Path) -> (BTreeMap<String, Vec<u8>>, BTreeSet<String>) {
    let mut files = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    collect(root, root, &mut files, &mut dirs);
    (files, dirs)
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

fn git(root: &Path, args: &[&str]) -> String {
    let output = match Command::new("git").current_dir(root).args(args).output() {
        Ok(output) => output,
        Err(error) => panic!("git {args:?}: {error}"),
    };
    if !output.status.success() {
        panic!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    String::from_utf8(output.stdout).unwrap_or_default()
}

/// A small deterministic generator, so a failing case can be reproduced from
/// its seed without a dependency on `rand`.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x9e37_79b9_7f4a_7c15)
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() >> 33) as usize % limit
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn contents() -> Vec<Vec<u8>> {
    vec![
        Vec::new(),
        b"a".to_vec(),
        b"hello\n".to_vec(),
        b"line one\r\nline two\r\n".to_vec(),
        b"no trailing newline".to_vec(),
        vec![0, 1, 2, 255, 254, 0, 127, 128],
        "\u{feff}bom\n".as_bytes().to_vec(),
        "emoji: \u{1f680}\n".as_bytes().to_vec(),
        (0..3000).map(|index| (index % 251) as u8).collect(),
    ]
}

const NAMES: &[&str] = &[
    "a.txt",
    "dir/b.rs",
    "dir/nested/c.md",
    "sp ace.txt",
    "unicode/\u{6587}\u{4ef6}.txt",
    "deep/a/b/c/d/e.txt",
    "#hash.txt",
    "100%.txt",
    ".hidden",
    "UPPER.TXT",
    "name[1].txt",
];

fn random_live_key(rng: &mut Rng, live: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    let keys: Vec<&String> = live.keys().filter(|key| *key != ".gitignore").collect();
    if keys.is_empty() {
        return None;
    }
    Some(keys[rng.below(keys.len())].clone())
}

/// Runs one restore case and returns nothing; panics with the seed on any
/// mismatch.
fn run_case(seed: u64) {
    let workspace = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(error) => panic!("seed {seed}: workspace: {error}"),
    };
    let store_dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(error) => panic!("seed {seed}: store dir: {error}"),
    };
    let store = match CheckpointStore::open(workspace.path(), store_dir.path()) {
        Ok(store) => store,
        Err(error) => panic!("seed {seed}: open store: {error}"),
    };
    let mut rng = Rng::new(seed);

    write(workspace.path(), ".gitignore", b"ignored/\n");
    let mut live: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    live.insert(".gitignore".to_string(), b"ignored/\n".to_vec());

    let pool = contents();
    let count = 1 + rng.below(5);
    let mut used = BTreeSet::new();
    used.insert(".gitignore".to_string());
    for _ in 0..count {
        let name = loop {
            let candidate = (*rng.pick(NAMES)).to_string();
            if used.insert(candidate.clone()) {
                break candidate;
            }
        };
        let content = rng.pick(&pool).clone();
        write(workspace.path(), &name, &content);
        live.insert(name, content);
    }
    if rng.chance(40) {
        let name = format!("empty-{}", rng.below(3));
        if let Err(error) = fs::create_dir_all(workspace.path().join(&name)) {
            panic!("seed {seed}: create {name}: {error}");
        }
    }

    let (expected_files, expected_dirs) = snapshot(workspace.path());
    let checkpoint = match store.create("case") {
        Ok(checkpoint) => checkpoint,
        Err(error) => panic!("seed {seed}: create: {error}"),
    };

    let mut ignored = BTreeSet::new();
    let operations = 1 + rng.below(4);
    for operation in 0..operations {
        match rng.below(7) {
            0 => {
                if let Some(key) = random_live_key(&mut rng, &live) {
                    let content = rng.pick(&pool).clone();
                    write(workspace.path(), &key, &content);
                    live.insert(key, content);
                }
            }
            1 => {
                if let Some(key) = random_live_key(&mut rng, &live) {
                    if let Err(error) = fs::remove_file(workspace.path().join(&key)) {
                        panic!("seed {seed}: remove {key}: {error}");
                    }
                    live.remove(&key);
                }
            }
            2 => {
                let name = format!("added/file-{operation}.txt");
                let content = rng.pick(&pool).clone();
                write(workspace.path(), &name, &content);
                live.insert(name, content);
            }
            3 => {
                if let Some(key) = random_live_key(&mut rng, &live) {
                    let name = format!("renamed/file-{operation}.txt");
                    if let Err(error) = fs::remove_file(workspace.path().join(&key)) {
                        panic!("seed {seed}: rename remove {key}: {error}");
                    }
                    let content = live.remove(&key).unwrap_or_default();
                    write(workspace.path(), &name, &content);
                    live.insert(name, content);
                }
            }
            4 => {
                if let Some(key) = random_live_key(&mut rng, &live) {
                    write(workspace.path(), &key, b"");
                    live.insert(key, Vec::new());
                }
            }
            5 => {
                let name = format!("ignored/out-{operation}.bin");
                let content = rng.pick(&pool).clone();
                write(workspace.path(), &name, &content);
                ignored.insert(name);
            }
            _ => {
                let name = format!("scratch-{operation}");
                if let Err(error) = fs::create_dir_all(workspace.path().join(&name)) {
                    panic!("seed {seed}: create {name}: {error}");
                }
            }
        }
    }

    let plan = match store.plan_rewind(checkpoint.id, &[]) {
        Ok(plan) => plan,
        Err(error) => panic!("seed {seed}: plan: {error}"),
    };
    if ignored.is_empty() {
        assert!(
            plan.warnings.is_empty(),
            "seed {seed}: unexpected warnings {:?}",
            plan.warnings
        );
    } else {
        assert!(
            plan.warnings
                .iter()
                .any(|warning| matches!(warning, RewindWarning::UncheckpointedFile { .. })),
            "seed {seed}: no uncheckpointed warning for {ignored:?}"
        );
    }

    if let Err(error) = store.apply(&plan.acknowledge()) {
        panic!("seed {seed}: apply: {error}");
    }

    let (actual_files, actual_dirs) = snapshot(workspace.path());
    let restored: BTreeMap<String, Vec<u8>> = actual_files
        .into_iter()
        .filter(|(path, _)| !ignored.contains(path))
        .collect();
    assert_eq!(restored, expected_files, "seed {seed}: file bytes differ");

    for path in &ignored {
        assert!(
            workspace.path().join(path).exists(),
            "seed {seed}: ignored file {path} was removed"
        );
    }

    let mut expected_dirs = expected_dirs;
    for path in &ignored {
        for parent in ancestors(path) {
            expected_dirs.insert(parent);
        }
    }
    assert_eq!(
        actual_dirs, expected_dirs,
        "seed {seed}: directories differ"
    );
}

#[test]
fn one_hundred_restore_cases_are_byte_identical() {
    // Each case is its own folder and store, and mostly waits for git.
    std::thread::scope(|scope| {
        for worker in 0..8 {
            scope.spawn(move || (worker..100).step_by(8).for_each(run_case));
        }
    });
}

#[test]
fn a_rewind_never_mutates_the_user_index() {
    let workspace = tempfile::tempdir().expect("workspace");
    let store_dir = tempfile::tempdir().expect("store");
    git(workspace.path(), &["init", "--quiet"]);
    write(workspace.path(), "a.txt", b"one\n");
    write(workspace.path(), "b.txt", b"two\n");
    git(workspace.path(), &["add", "-A"]);

    let index_path = workspace.path().join(".git/index");
    let index_before = fs::read(&index_path).expect("index");
    let head_before = fs::read(workspace.path().join(".git/HEAD")).expect("head");
    let staged_before = git(workspace.path(), &["ls-files", "-s"]);
    let refs_before = git(workspace.path(), &["for-each-ref"]);
    let git_files_before = tree_paths(&workspace.path().join(".git"));

    let store = CheckpointStore::open(workspace.path(), store_dir.path()).expect("store");
    let checkpoint = store.create("before edit").expect("create");
    write(workspace.path(), "a.txt", b"changed\n");
    write(workspace.path(), "new.txt", b"new\n");
    let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
    store.apply(&plan).expect("apply");

    assert_eq!(fs::read(&index_path).expect("index"), index_before);
    assert_eq!(
        fs::read(workspace.path().join(".git/HEAD")).expect("head"),
        head_before
    );
    assert_eq!(git(workspace.path(), &["ls-files", "-s"]), staged_before);
    assert_eq!(git(workspace.path(), &["for-each-ref"]), refs_before);
    assert_eq!(
        tree_paths(&workspace.path().join(".git")),
        git_files_before,
        "the shadow store wrote inside .git"
    );
    assert_eq!(read(workspace.path(), "a.txt"), b"one\n");
    assert!(!workspace.path().join("new.txt").exists());
}

fn tree_paths(root: &Path) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = match fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(relative) = path.strip_prefix(root) {
                paths.insert(relative.to_string_lossy().replace('\\', "/"));
            }
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                stack.push(path);
            }
        }
    }
    paths
}

#[test]
fn side_effects_are_warned_before_rewind() {
    let workspace = tempfile::tempdir().expect("workspace");
    let store_dir = tempfile::tempdir().expect("store");
    let store = CheckpointStore::open(workspace.path(), store_dir.path()).expect("store");
    write(workspace.path(), "a.txt", b"a");
    let checkpoint = store.create("base").expect("create");
    write(workspace.path(), "a.txt", b"changed");

    let effects = [SideEffect::Shell {
        command: "npm install".to_string(),
    }];
    let plan = store.plan_rewind(checkpoint.id, &effects).expect("plan");
    assert!(plan.requires_acknowledgement());
    assert!(
        plan.warnings
            .iter()
            .any(|warning| warning.describe().contains("npm install"))
    );

    let error = store.apply(&plan).expect_err("must refuse");
    assert_eq!(
        error,
        ram_checkpoint::CheckpointError::UnacknowledgedWarnings { count: 1 }
    );

    store.apply(&plan.acknowledge()).expect("apply");
    assert_eq!(read(workspace.path(), "a.txt"), b"a");
}

#[test]
fn filters_and_eol_attributes_never_rewrite_bytes() {
    let workspace = tempfile::tempdir().expect("workspace");
    let store_dir = tempfile::tempdir().expect("store");
    let store = CheckpointStore::open(workspace.path(), store_dir.path()).expect("store");
    write(
        workspace.path(),
        ".gitattributes",
        b"* text eol=crlf\n*.bin filter=retype\n",
    );
    let original = b"line one\nline two\n\x00\xff";
    write(workspace.path(), "a.txt", original);
    write(workspace.path(), "b.bin", original);

    let checkpoint = store.create("filters").expect("create");
    let (_, manifest) = store.load(checkpoint.id).expect("load");

    for name in ["a.txt", "b.bin"] {
        let entry = manifest.file(name).expect("entry");
        let copy = store_dir.path().join("copy");
        store.copy_out(entry, &copy).expect("copy");
        assert_eq!(fs::read(&copy).expect("read"), original, "{name}");
    }

    write(workspace.path(), "a.txt", b"changed");
    let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
    store.apply(&plan).expect("apply");
    assert_eq!(read(workspace.path(), "a.txt"), original);
}

/// A checkpoint as versions up to 0.8.0 made it.
#[test]
fn a_checkpoint_kept_in_git_is_brought_over() {
    let workspace = tempfile::tempdir().expect("workspace");
    let store_dir = tempfile::tempdir().expect("store");
    let old = store_dir.path().join("repo.git");
    let blob = |bytes: &[u8]| {
        let path = store_dir.path().join("blob");
        fs::write(&path, bytes).expect("blob");
        let path = path.display().to_string();
        git(&old, &["hash-object", "-w", "--no-filters", &path])
            .trim()
            .to_string()
    };
    fs::create_dir_all(&old).expect("old");
    git(&old, &["init", "--quiet", "--bare"]);
    let content = b"one\r\ntwo\0".to_vec();
    let entry = ram_checkpoint::FileEntry {
        path: "docs/a.txt".to_string(),
        mode: ram_checkpoint::FileMode::File,
        blob: blob(&content),
        size: content.len() as u64,
    };
    let manifest = Manifest::new(vec![entry], vec!["empty".to_string()]).expect("manifest");
    let manifest = blob(&manifest.encode());
    let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid"];
    git(
        &old,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{manifest},manifest"),
        ],
    );
    let tree = git(&old, &["write-tree"]).trim().to_string();
    let commit = [&who[..], &["commit-tree", "-m", "from before", &tree]].concat();
    let commit = git(&old, &commit).trim().to_string();
    git(&old, &["update-ref", "refs/checkpoints/7", &commit]);

    write(workspace.path(), "docs/a.txt", b"changed");
    let store = CheckpointStore::open(workspace.path(), store_dir.path()).expect("store");
    let newer = store.create("newer").expect("create");
    assert_eq!(newer.id.get(), 8);
    let all = store.list().expect("list");
    let shown: Vec<(u64, &str)> = all.iter().map(|c| (c.id.get(), c.label.as_str())).collect();
    assert_eq!(shown, [(7, "from before"), (8, "newer")]);
    store.rewind(all[0].id, &[], false).expect("rewind");
    assert_eq!(read(workspace.path(), "docs/a.txt"), content);
    assert!(workspace.path().join("empty").is_dir());
    // From now on without git.
    fs::remove_dir_all(&old).expect("remove");
    let store = CheckpointStore::open(workspace.path(), store_dir.path()).expect("store");
    assert_eq!(store.load(all[0].id).expect("load").0.label, "from before");
}

#[test]
fn an_older_checkpoint_survives_a_newer_one() {
    let workspace = tempfile::tempdir().expect("workspace");
    let store_dir = tempfile::tempdir().expect("store");
    let store = CheckpointStore::open(workspace.path(), store_dir.path()).expect("store");
    write(workspace.path(), "a.txt", b"one");
    let first = store.create("first").expect("first");

    write(workspace.path(), "a.txt", b"two");
    let second = store.create("second").expect("second");

    write(workspace.path(), "a.txt", b"three");
    store.rewind(first.id, &[], false).expect("rewind to first");
    assert_eq!(read(workspace.path(), "a.txt"), b"one");

    store
        .rewind(second.id, &[], false)
        .expect("rewind to second");
    assert_eq!(read(workspace.path(), "a.txt"), b"two");

    let ids: Vec<u64> = store
        .list()
        .expect("list")
        .into_iter()
        .map(|checkpoint| checkpoint.id.get())
        .collect();
    assert_eq!(ids, vec![1, 2]);
}

#[test]
fn a_symlink_target_is_restored() {
    let workspace = tempfile::tempdir().expect("workspace");
    let store_dir = tempfile::tempdir().expect("store");
    let store = CheckpointStore::open(workspace.path(), store_dir.path()).expect("store");
    write(workspace.path(), "a.txt", b"a");
    write(workspace.path(), "b.txt", b"b");

    let link = workspace.path().join("link");
    if create_symlink(Path::new("a.txt"), &link).is_err() {
        // Windows without Developer Mode or elevation cannot create
        // symlinks; the manifest and restore path are covered on Unix.
        return;
    }

    let checkpoint = store.create("with link").expect("create");
    fs::remove_file(&link).expect("remove link");
    create_symlink(Path::new("b.txt"), &link).expect("recreate link");

    let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
    assert_eq!(plan.restore.len(), 1);
    store.apply(&plan).expect("apply");

    let target = fs::read_link(&link).expect("read link");
    assert_eq!(target, PathBuf::from("a.txt"));

    // A symlink standing where the checkpoint had a regular file is replaced
    // by the file, not followed.
    fs::remove_file(workspace.path().join("a.txt")).expect("remove a");
    create_symlink(Path::new("b.txt"), &workspace.path().join("a.txt")).expect("link a");

    let plan = store.plan_rewind(checkpoint.id, &[]).expect("plan");
    store.apply(&plan).expect("apply");

    let metadata = fs::symlink_metadata(workspace.path().join("a.txt")).expect("metadata");
    assert!(!metadata.file_type().is_symlink());
    assert_eq!(read(workspace.path(), "a.txt"), b"a");
}

#[cfg(unix)]
fn create_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn create_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}
