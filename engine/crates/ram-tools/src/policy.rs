//! Building the sandbox policy the tools run under.
//!
//! The policy is data and the dispatcher never mutates it after construction.
//! This module is the one place that knows which extra read-only roots and
//! environment entries a shell needs; everything else copies the policy
//! verbatim.

use std::path::Path;
use std::path::PathBuf;

use ram_sandbox::SandboxPolicy;

use crate::path::ProtectedPaths;
use crate::shell::ShellInventory;

/// The standard policy for a workspace session.
///
/// Windows uses MXC's ProcessContainer requirements: the system root is
/// read-only, the workspace is writable, and the environment is a verbatim
/// block with the user profile redirected into the workspace.
/// Makes `dir` writable as the workspace is: its `.git/config` and
/// `.git/hooks` read-only, and its `.env` files and startup files denied
/// (`--add-dir`).
pub fn with_added_root(mut policy: SandboxPolicy, dir: &Path) -> SandboxPolicy {
    let canonical = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !policy.writable_roots.contains(&canonical) {
        policy.writable_roots.push(canonical.clone());
    }
    let (git_rules, denied): (Vec<PathBuf>, Vec<PathBuf>) =
        ProtectedPaths::with_home(&canonical, None)
            .all_denied_paths()
            .into_iter()
            .partition(|path| is_git_config_or_hooks(path) && path.exists());
    let denied: Vec<PathBuf> = denied
        .into_iter()
        .filter(|path| !policy.denied_paths.contains(path))
        .collect();
    policy = policy.with_denied_paths(denied);
    for path in git_rules {
        if !policy.readonly_roots.contains(&path) {
            policy = policy.with_readonly_root(path);
        }
    }
    policy
}

pub fn workspace_policy(workspace: &Path, shells: &ShellInventory) -> SandboxPolicy {
    let canonical = dunce::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let mut policy = base_policy(&canonical);
    // `.git/config` and `.git/hooks` are read-only, not hidden: git cannot
    // run without reading its config, and a write there could run code
    // outside the sandbox later (ADR 0023).
    let (git_rules, denied): (Vec<PathBuf>, Vec<PathBuf>) = ProtectedPaths::new(&canonical)
        .all_denied_paths()
        .into_iter()
        // A missing one stays denied, so the agent cannot create it.
        .partition(|path| is_git_config_or_hooks(path) && path.exists());
    policy = policy.with_denied_paths(denied);
    let mut read_only = git_rules;

    // A linked git worktree keeps its repository data in the main
    // repository's `.git`. Grant it as a normal repository's `.git` is
    // granted: writable, except `config` and `hooks`.
    if let Some(common) = linked_worktree_git_dir(&canonical)
        && !policy.writable_roots.contains(&common)
    {
        policy.writable_roots.push(common.clone());
        read_only.push(common.join("config"));
        read_only.push(common.join("hooks"));
    }
    for path in read_only {
        if path.exists() && !policy.readonly_roots.contains(&path) {
            policy = policy.with_readonly_root(path);
        }
    }

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    for shell in shells.all() {
        for directory in shell.search_dirs() {
            if directory.is_dir() {
                search_dirs.push(directory);
            }
        }
    }
    for directory in &search_dirs {
        if !policy.readonly_roots.contains(directory) {
            policy = policy.with_readonly_root(directory);
        }
    }

    // Developer toolchains on the host PATH (python, node, git, cargo...)
    // are exposed read-only so the agent can build and test its work.
    // RAMHARNESS_SANDBOX_TOOLCHAINS=0 turns this off.
    if std::env::var("RAMHARNESS_SANDBOX_TOOLCHAINS").map_or(true, |value| value != "0") {
        let on_path = toolchain_dirs(&canonical, std::env::var_os("PATH").as_deref());
        let venvs = on_path
            .iter()
            .filter_map(|directory| directory.parent().map(Path::to_path_buf))
            .chain([".venv", "venv"].map(|name| canonical.join(name)));
        for directory in venvs.flat_map(|venv| python_venv_dirs(&canonical, &venv)) {
            if !policy.readonly_roots.contains(&directory) {
                policy = policy.with_readonly_root(directory);
            }
        }
        // The programs in `.cargo/bin` only start the toolchain rustup keeps here.
        if let Some(rustup) = rustup_home(&on_path) {
            policy.environment.insert(
                "RUSTUP_HOME".to_string(),
                rustup.to_string_lossy().into_owned(),
            );
            policy = policy.with_readonly_root(rustup);
        }
        let installed = winget_packages()
            .map(|packages| winget_dirs(&packages, std::env::var_os("PATH").as_deref()))
            .unwrap_or_default();
        for directory in on_path.into_iter().chain(installed) {
            if !policy.readonly_roots.contains(&directory) {
                policy = policy.with_readonly_root(&directory);
            }
            for library in library_dirs(&directory) {
                if !policy.readonly_roots.contains(&library) {
                    policy = policy.with_readonly_root(library);
                }
            }
            // Homebrew's git reads `<prefix>/etc/gitconfig` and stops if it
            // cannot (a missing one is fine). Only that file, not the rest
            // of `<prefix>/etc`, and not on PATH.
            if let Some(config) = homebrew_git_config(&directory)
                && !policy.readonly_roots.contains(&config)
            {
                policy = policy.with_readonly_root(config);
            }
            search_dirs.push(directory);
        }
    }

    let path_value = build_path(&policy, &search_dirs);
    policy.environment.insert("PATH".to_string(), path_value);
    policy
        .environment
        .insert("HOME".to_string(), workspace.to_string_lossy().into_owned());
    policy.environment.insert(
        "USERPROFILE".to_string(),
        workspace.to_string_lossy().into_owned(),
    );
    policy.environment.insert(
        "APPDATA".to_string(),
        workspace.join("appdata").to_string_lossy().into_owned(),
    );
    policy.environment.insert(
        "TMPDIR".to_string(),
        workspace.to_string_lossy().into_owned(),
    );
    // Windows PowerShell 5.1 places its module analysis cache under the
    // LocalApplicationData known folder, which is empty inside the sandbox:
    // the relative path left the cache file in the workspace. `nul` turns
    // the file off; `with_profile` moves it into the profile instead.
    policy.environment.insert(
        PS_CACHE_ENV.to_string(),
        if cfg!(windows) { "nul" } else { "/dev/null" }.to_string(),
    );
    for (name, value) in shared_environment(|name| std::env::var(name).ok()) {
        // The sandbox's own PATH, HOME and folders stay.
        let taken = |own: &String| own.eq_ignore_ascii_case(&name);
        if !policy.environment.keys().any(taken) {
            policy.environment.insert(name, value);
        }
    }
    policy.environment.insert("CI".to_string(), "1".to_string());
    policy
        .environment
        .insert("TERM".to_string(), "dumb".to_string());
    policy
        .environment
        .insert("LANG".to_string(), "C.UTF-8".to_string());
    // Python writes the console's code page when its output is not a console,
    // so on Windows printing "β" ended in an error. Only the standard
    // streams: the encoding `open` uses stays the project's own business.
    policy
        .environment
        .insert("PYTHONIOENCODING".to_string(), "utf-8".to_string());
    policy
        .environment
        .insert("GIT_PAGER".to_string(), "cat".to_string());
    policy
        .environment
        .insert("PAGER".to_string(), "cat".to_string());
    policy
}

/// PowerShell's setting for where its module analysis cache file goes.
pub const PS_CACHE_ENV: &str = "PSModuleAnalysisCachePath";

/// How long a finished container's leftover folder, or a file in the
/// profile's temp folder, is kept before [`with_profile`] removes it.
const CONTAINER_LEFTOVER_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
const TEMP_FILE_AGE: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

/// Moves the sandboxed process's home, temp and app-data folders out of the
/// workspace into `profile`, a folder kept across calls.
///
/// Without it they are the workspace itself: every container left a
/// `localappdata/Packages/sandbox.{guid}` folder in the user's repository,
/// and package caches (`.npm`, pip, cargo) and temp files landed there too.
/// `profile` becomes a writable root; it should sit in harness-owned state,
/// one per workspace. Leftovers older than a day are removed here.
pub fn with_profile(mut policy: SandboxPolicy, profile: &Path) -> std::io::Result<SandboxPolicy> {
    let folder = |name: &str| -> std::io::Result<PathBuf> {
        let path = profile.join(name);
        std::fs::create_dir_all(&path)?;
        Ok(path)
    };
    let home = folder("home")?;
    let temp = folder("tmp")?;
    let local = folder("localappdata")?;
    let roaming = folder("appdata")?;
    let now = std::time::SystemTime::now();
    prune(
        &local.join("Packages"),
        CONTAINER_LEFTOVER_AGE,
        now,
        |name| name.starts_with("sandbox."),
    );
    prune(&temp, TEMP_FILE_AGE, now, |_| true);

    let profile = dunce::canonicalize(profile).unwrap_or_else(|_| profile.to_path_buf());
    if !policy.writable_roots.contains(&profile) {
        policy.writable_roots.push(profile);
    }
    let text = |path: &Path| path.to_string_lossy().into_owned();
    for (key, value) in [
        ("HOME", text(&home)),
        ("USERPROFILE", text(&home)),
        ("TEMP", text(&temp)),
        ("TMP", text(&temp)),
        ("TMPDIR", text(&temp)),
        ("LOCALAPPDATA", text(&local)),
        ("APPDATA", text(&roaming)),
        (
            PS_CACHE_ENV,
            text(&local.join("PowerShell").join("ModuleAnalysisCache")),
        ),
    ] {
        policy.environment.insert(key.to_string(), value);
    }
    Ok(policy)
}

/// The person's Git settings a commit needs, which `~/.gitconfig` holds and the sandbox does not
/// see: without them the agent signed commits with a name it made up. Never credentials, address
/// rewrites or anything that starts a program.
const GIT_SETTINGS: &str = r"^(user\.(name|email)|init\.defaultbranch|core\.(autocrlf|eol|longpaths)|push\.default|pull\.(rebase|ff))$";

/// Writes them where the sandboxed Git reads them before its own `~/.gitconfig`, so that what the
/// agent or the project sets still wins. Best effort: without Git there is nothing to do.
pub fn with_git_settings(policy: SandboxPolicy, workspace: &Path) -> SandboxPolicy {
    let Some(home) = policy.environment.get("HOME") else {
        return policy;
    };
    let mut git = std::process::Command::new("git");
    git.args([
        "config",
        "--global",
        "--includes",
        "-z",
        "--get-regexp",
        GIT_SETTINGS,
    ])
    .current_dir(workspace)
    .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW
        git.creation_flags(0x0800_0000);
    }
    let folder = Path::new(home).join(".config").join("git");
    if let Ok(found) = git.output()
        && std::fs::create_dir_all(&folder).is_ok()
    {
        let _ = std::fs::write(folder.join("config"), git_config_of(&found.stdout));
    }
    policy
}

/// `git config -z --get-regexp` output (`section.name`, a newline, the value, a zero byte) as a
/// config file.
fn git_config_of(found: &[u8]) -> String {
    let mut file = String::new();
    for entry in String::from_utf8_lossy(found).split('\0') {
        if let Some((key, value)) = entry.split_once('\n')
            && let Some((section, name)) = key.split_once('.')
        {
            let value = value
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n");
            file.push_str(&format!("[{section}]\n\t{name} = \"{value}\"\n"));
        }
    }
    file
}

/// Removes the entries of `dir` whose name `matches` and that were last
/// changed more than `age` before `now`. Best effort: an entry still in use
/// stays.
fn prune(
    dir: &Path,
    age: std::time::Duration,
    now: std::time::SystemTime,
    matches: impl Fn(&str) -> bool,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !matches(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|elapsed| elapsed > age);
        if !stale {
            continue;
        }
        let path = entry.path();
        let _ = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
    }
}

fn is_git_config_or_hooks(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == "config" || name == "hooks")
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == ".git")
}

/// The shared git folder of a linked worktree that holds `workspace`: the
/// nearest `.git` above it is a file `gitdir: <repo>/.git/worktrees/<name>`,
/// whose `commondir` names the shared folder. `None` for a normal
/// repository or no repository.
pub fn linked_worktree_git_dir(workspace: &Path) -> Option<PathBuf> {
    let dot_git = workspace
        .ancestors()
        .map(|dir| dir.join(".git"))
        .find(|candidate| candidate.exists())?;
    if !dot_git.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let gitdir = text
        .lines()
        .find_map(|line| line.strip_prefix("gitdir:"))?
        .trim();
    let gitdir = dot_git.parent()?.join(gitdir);
    let common = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    dunce::canonicalize(gitdir.join(common.trim())).ok()
}

#[cfg(windows)]
fn base_policy(workspace: &Path) -> SandboxPolicy {
    SandboxPolicy::windows_process_container(workspace)
}

#[cfg(not(windows))]
fn base_policy(workspace: &Path) -> SandboxPolicy {
    SandboxPolicy::unix_process(workspace)
}

/// Executables whose folders are worth exposing to the sandbox.
const TOOLCHAIN_EXECUTABLES: &[&str] = &[
    "python", "python3", "py", "node", "npm", "git", "cargo", "rustc", "go", "java", "dotnet",
    "uv", "pip", "deno", "bun",
];

/// Folders on `path` that hold a known toolchain executable, excluding the
/// home folder itself, anything that contains the workspace, and Windows
/// app-execution aliases (they cannot start inside a container).
pub fn toolchain_dirs(workspace: &Path, path: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let Some(path) = path else {
        return Vec::new();
    };
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let mut found: Vec<PathBuf> = Vec::new();
    for directory in std::env::split_paths(path) {
        if !directory.is_dir() || workspace.starts_with(&directory) {
            continue;
        }
        if home.as_ref().is_some_and(|home| &directory == home) {
            continue;
        }
        let lower = directory.to_string_lossy().to_ascii_lowercase();
        if lower.contains("windowsapps") {
            continue;
        }
        let has_tool = TOOLCHAIN_EXECUTABLES.iter().any(|name| {
            let plain = directory.join(name);
            plain.is_file()
                || directory.join(format!("{name}.exe")).is_file()
                || directory.join(format!("{name}.cmd")).is_file()
        });
        let directory = jdk_behind_launcher(&directory).unwrap_or(directory);
        let directory = dunce::canonicalize(&directory).unwrap_or(directory);
        if has_tool && !found.contains(&directory) {
            for library in homebrew_dirs(&directory) {
                if !found.contains(&library) {
                    found.push(library);
                }
            }
            found.push(directory);
        }
    }
    found
}

/// Where winget unpacks the portable programs of this person.
fn winget_packages() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let packages = Path::new(&local).join(r"Microsoft\WinGet\Packages");
    packages.is_dir().then_some(packages)
}

/// The folders of programs the person installed with winget that are on
/// `path`, directly or through winget's folder of links beside `packages`.
/// Read-only like every toolchain, and only what lies inside a package: a
/// link in that folder may lead anywhere. The owner allowed it on
/// 25 December 2026 (ADR 0078).
fn winget_dirs(packages: &Path, path: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let (Some(path), Ok(packages)) = (path, dunce::canonicalize(packages)) else {
        return Vec::new();
    };
    let links = packages.with_file_name("Links");
    let mut found: Vec<PathBuf> = Vec::new();
    for directory in std::env::split_paths(path) {
        let Ok(directory) = dunce::canonicalize(&directory) else {
            continue;
        };
        let programs: Vec<PathBuf> = if directory == links {
            let entries = std::fs::read_dir(&links).into_iter().flatten().flatten();
            entries
                .filter_map(|link| dunce::canonicalize(link.path()).ok())
                .filter_map(|program| program.parent().map(Path::to_path_buf))
                .collect()
        } else {
            vec![directory]
        };
        for program in programs {
            let inside = program != packages && program.starts_with(&packages);
            if inside && program.is_dir() && !found.contains(&program) {
                found.push(program);
            }
        }
    }
    found
}

/// The folders beside a `bin` on PATH that its programs cannot start without:
/// a JDK's `lib` and `conf`, and Go's `src`, `pkg` and `lib`. Only these, not
/// the folder that holds them, and never through a link that leads elsewhere.
fn library_dirs(bin: &Path) -> Vec<PathBuf> {
    let Some(root) = bin
        .parent()
        .filter(|_| bin.file_name().is_some_and(|name| name == "bin"))
    else {
        return Vec::new();
    };
    let names: &[&str] = if root.join("lib").join("jvm.cfg").is_file() {
        &["lib", "conf"]
    } else if root.join("src").join("runtime").join("proc.go").is_file() {
        &["src", "pkg", "lib"]
    } else {
        &[]
    };
    names
        .iter()
        .filter_map(|name| dunce::canonicalize(root.join(name)).ok())
        .filter(|dir| dir.is_dir() && dir.starts_with(root))
        .collect()
}

/// The JDK's own `bin` for the folder of launchers Oracle's installer puts on
/// PATH (`Common Files/Oracle/Java/javapath`): those hang in a container, the
/// programs they start do not.
fn jdk_behind_launcher(directory: &Path) -> Option<PathBuf> {
    if !directory.ends_with("Oracle/Java/javapath") {
        return None;
    }
    let has_java = |bin: &PathBuf| bin.join("java.exe").is_file();
    let named = std::env::var_os("JAVA_HOME").map(|home| PathBuf::from(home).join("bin"));
    if let Some(bin) = named.filter(has_java) {
        return Some(bin);
    }
    let program_files = directory.ancestors().nth(4)?;
    std::fs::read_dir(program_files.join("Java"))
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("bin"))
        .filter(has_java)
        .max_by_key(|bin| bin.metadata().and_then(|meta| meta.modified()).ok())
}

/// What the Python of a virtual environment needs to start: the environment
/// itself, and the installation its `pyvenv.cfg` names. Empty when `venv` is
/// not one.
///
/// The agent can write that file when the environment is in the workspace, so
/// what it names must be a Python installation (its interpreter beside its
/// standard library), and never a folder that holds the workspace or the
/// user's home.
fn python_venv_dirs(workspace: &Path, venv: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(venv.join("pyvenv.cfg")) else {
        return Vec::new();
    };
    let base = text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "home").then(|| PathBuf::from(value.trim()))
    });
    let Some(named) = base else {
        return Vec::new();
    };
    let Ok(base) = dunce::canonicalize(&named) else {
        return Vec::new();
    };
    let install = if base.join("python.exe").is_file() && base.join("Lib").join("os.py").is_file() {
        Some(base)
    } else if base.join("python3").is_file() {
        // `<prefix>/bin`, with the library in `<prefix>/lib/python3.x`.
        base.parent()
            .filter(|prefix| has_python_library(prefix))
            .map(Path::to_path_buf)
    } else {
        None
    };
    let Some(install) = install else {
        return Vec::new();
    };
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if workspace.starts_with(&install) || home.is_some_and(|home| home.starts_with(&install)) {
        return Vec::new();
    }
    // uv names its Pythons by a link (`cpython-3.12` to `cpython-3.12.4`), and
    // the environment's `python` leads through it: without the link there is
    // no Python in the sandbox. It opens nothing but the same installation.
    let alias = named.parent().filter(|alias| {
        cfg!(unix)
            && alias.is_absolute()
            && *alias != install
            && !alias.starts_with(workspace)
            && !alias.components().any(|part| part.as_os_str() == "..")
            && dunce::canonicalize(alias).is_ok_and(|real| real == install)
    });
    let alias = alias.map(Path::to_path_buf);
    let mut dirs = vec![install];
    dirs.extend(alias);
    if !workspace.starts_with(venv) && !venv.starts_with(workspace) {
        dirs.push(dunce::canonicalize(venv).unwrap_or_else(|_| venv.to_path_buf()));
    }
    dirs
}

fn has_python_library(prefix: &Path) -> bool {
    std::fs::read_dir(prefix.join("lib"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry.file_name().to_string_lossy().starts_with("python3")
                && entry.path().join("os.py").is_file()
        })
}

/// Rustup's folder of toolchains, when its `cargo` is on PATH. It holds
/// compilers and settings, no credentials (those are in `.cargo`).
fn rustup_home(on_path: &[PathBuf]) -> Option<PathBuf> {
    let bin = on_path
        .iter()
        .find(|dir| dir.join("rustup").is_file() || dir.join("rustup.exe").is_file())?;
    let folder = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(bin.parent()?.parent()?.join(".rustup")))?;
    folder
        .join("toolchains")
        .is_dir()
        .then(|| dunce::canonicalize(&folder).unwrap_or(folder))
}

/// A Homebrew prefix's library folders, when `bin` is that prefix's `bin`
/// (`/opt/homebrew`, `/usr/local` or `/home/linuxbrew/.linuxbrew`). Its
/// programs load their libraries through `<prefix>/opt/<formula>`, links into
/// `<prefix>/Cellar`: without them Homebrew's git stops at its first dylib
/// (`libpcre2-8.0.dylib`) inside the sandbox.
pub fn homebrew_dirs(bin: &Path) -> Vec<PathBuf> {
    let Some(prefix) = bin.parent() else {
        return Vec::new();
    };
    if bin.file_name().is_none_or(|name| name != "bin") || !prefix.join("Cellar").is_dir() {
        return Vec::new();
    }
    ["Cellar", "opt", "lib"]
        .iter()
        .map(|name| prefix.join(name))
        .filter(|dir| dir.is_dir())
        .map(|dir| dunce::canonicalize(&dir).unwrap_or(dir))
        .collect()
}

/// Homebrew git's system config, `<prefix>/etc/gitconfig`, when `bin` is a
/// Homebrew prefix's `bin` and the file exists. Git refuses to run when that
/// file exists but cannot be read, as inside the sandbox on macOS CI.
pub fn homebrew_git_config(bin: &Path) -> Option<PathBuf> {
    let prefix = bin.parent()?;
    if bin.file_name().is_none_or(|name| name != "bin") || !prefix.join("Cellar").is_dir() {
        return None;
    }
    let config = prefix.join("etc").join("gitconfig");
    config
        .is_file()
        .then(|| dunce::canonicalize(&config).unwrap_or(config))
}

/// Puts `dirs` first on the sandbox's PATH and exposes them read-only: a
/// plugin's `bin/` folder, for example.
/// The environment of the person who runs ramharness, for commands outside
/// the sandbox. The keys of model and search services stay out: the desktop app hands
/// them to the engine from the credential store, and a command that prints
/// its environment would put them in the conversation.
pub fn host_environment() -> std::collections::BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| !name.is_empty() && !name.contains('=') && !is_provider_key(name))
        .collect()
}

/// Variables that say how a project is built and run and hold no secrets.
/// Without them a command that works in the user's terminal fails in the
/// sandbox: a project found through `PYTHONPATH` could not be imported. They
/// open nothing: a folder one of them names is readable only if it was.
const SHARED: &[&str] = &[
    "PYTHONPATH",
    "PYTHONUTF8",
    "PYTHONDONTWRITEBYTECODE",
    "PYTHONWARNINGS",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "DJANGO_SETTINGS_MODULE",
    "FLASK_APP",
    "NODE_ENV",
    "NODE_PATH",
    "RAILS_ENV",
    "RUBYLIB",
    "PERL5LIB",
    "JAVA_HOME",
    "CLASSPATH",
    "GOROOT",
    "GOFLAGS",
    "CGO_ENABLED",
    "RUSTFLAGS",
    "DOTNET_ROOT",
    "ANDROID_HOME",
    "CC",
    "CXX",
    "CFLAGS",
    "CXXFLAGS",
    "LDFLAGS",
    "PKG_CONFIG_PATH",
    "CMAKE_PREFIX_PATH",
    "INCLUDE",
    "LIB",
    "LIBPATH",
    "TZ",
];

/// The variables of the user's own environment that commands in the sandbox
/// get: [`SHARED`], and those `RAMHARNESS_SANDBOX_ENV` names (`NAME,NAME`).
fn shared_environment(get: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let named = get("RAMHARNESS_SANDBOX_ENV").unwrap_or_default();
    SHARED
        .iter()
        .copied()
        .chain(named.split([',', ';', ' ']).filter(|name| !name.is_empty()))
        .filter(|name| !is_provider_key(name))
        .filter_map(|name| Some((name.to_string(), get(name).filter(|v| !v.is_empty())?)))
        .collect()
}

fn is_provider_key(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    matches!(
        name.as_str(),
        "NVIDIA_API_KEY"
            | "NIM_API_KEY"
            | "OPENAI_API_KEY"
            | "OPENROUTER_API_KEY"
            | "GEMINI_API_KEY"
            | "EXA_API_KEY"
            | "TINYFISH_API_KEY"
            | "JINA_API_KEY"
            | "TAVILY_API_KEY"
            | "FIRECRAWL_API_KEY"
            | "BRAVE_SEARCH_API_KEY"
    ) || name.starts_with("RAMHARNESS_") && name.ends_with("_API_KEY")
}

pub fn with_path_dirs(mut policy: SandboxPolicy, dirs: &[PathBuf]) -> SandboxPolicy {
    let dirs: Vec<PathBuf> = dirs
        .iter()
        .filter(|dir| dir.is_dir())
        .map(|dir| dunce::canonicalize(dir).unwrap_or_else(|_| dir.clone()))
        .collect();
    if dirs.is_empty() {
        return policy;
    }
    for dir in &dirs {
        if !policy.readonly_roots.contains(dir) {
            policy = policy.with_readonly_root(dir);
        }
    }
    let existing = policy.environment.get("PATH").cloned().unwrap_or_default();
    let parts = dirs
        .iter()
        .cloned()
        .chain(std::env::split_paths(&existing).filter(|part| !dirs.contains(part)));
    if let Ok(path) = std::env::join_paths(parts) {
        policy
            .environment
            .insert("PATH".to_string(), path.to_string_lossy().into_owned());
    }
    policy
}

fn build_path(policy: &SandboxPolicy, search_dirs: &[PathBuf]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(existing) = policy.environment.get("PATH") {
        parts.extend(
            std::env::split_paths(existing.as_str())
                .map(|part| part.to_string_lossy().into_owned()),
        );
    }
    for directory in search_dirs {
        let text = directory.to_string_lossy().into_owned();
        if !parts.iter().any(|part| part.eq_ignore_ascii_case(&text)) {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        parts.push(".".to_string());
    }
    std::env::join_paths(parts.iter().map(String::as_str))
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_else(|_| parts.join(if cfg!(windows) { ";" } else { ":" }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn path_dirs_go_first_and_are_readable() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_else(|err| panic!("{err}"));
        let shells = ShellInventory::discover();
        let policy = workspace_policy(temp.path(), &shells);
        let policy = with_path_dirs(policy, &[bin.clone(), temp.path().join("missing")]);
        let bin = dunce::canonicalize(&bin).unwrap_or(bin);
        let path = policy.environment.get("PATH").cloned().unwrap_or_default();
        assert_eq!(std::env::split_paths(&path).next(), Some(bin.clone()));
        assert!(policy.readonly_roots.contains(&bin));
        assert_eq!(
            std::env::split_paths(&path).filter(|p| *p == bin).count(),
            1
        );
    }

    #[test]
    fn the_profile_moves_home_temp_and_app_data_out_of_the_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("work");
        let profile = temp.path().join("profile");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let base = workspace_policy(&workspace, &ShellInventory::default());
        let policy = with_profile(base, &profile).expect("profile");

        let canonical = dunce::canonicalize(&profile).expect("canonical");
        assert!(policy.writable_roots.contains(&canonical));
        for key in [
            "HOME",
            "USERPROFILE",
            "TEMP",
            "TMP",
            "TMPDIR",
            "LOCALAPPDATA",
            "APPDATA",
        ] {
            let value = policy.environment.get(key).expect(key);
            assert!(
                Path::new(value).starts_with(&profile),
                "{key}={value} is not in the profile"
            );
            assert!(Path::new(value).is_dir(), "{key} folder exists");
        }
        // PowerShell's module cache file: in the profile, never the workspace.
        let cache = policy.environment.get(PS_CACHE_ENV).expect("cache");
        assert!(Path::new(cache).starts_with(&profile), "{cache}");
        assert_eq!(
            base_cache(&workspace).as_deref(),
            Some(if cfg!(windows) { "nul" } else { "/dev/null" })
        );
    }

    fn base_cache(workspace: &Path) -> Option<String> {
        workspace_policy(workspace, &ShellInventory::default())
            .environment
            .get(PS_CACHE_ENV)
            .cloned()
    }

    #[test]
    fn pruning_removes_only_old_matching_entries() {
        let temp = tempfile::tempdir().expect("tempdir");
        let packages = temp.path();
        for name in ["sandbox.{a}", "keep-me"] {
            std::fs::create_dir_all(packages.join(name).join("AC")).expect("folder");
        }
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        let now = std::time::SystemTime::now();
        let is_container = |name: &str| name.starts_with("sandbox.");

        prune(packages, day, now, is_container);
        assert!(packages.join("sandbox.{a}").exists(), "a fresh one stays");

        prune(packages, day, now + 2 * day, is_container);
        assert!(!packages.join("sandbox.{a}").exists(), "an old one goes");
        assert!(
            packages.join("keep-me").exists(),
            "a non-matching one stays"
        );
    }

    use super::*;

    #[test]
    #[allow(clippy::expect_used)] // a test: a failed setup should panic
    fn a_homebrew_bin_brings_its_library_folders() {
        let prefix = tempfile::tempdir().expect("dir");
        for name in ["bin", "Cellar", "opt", "lib"] {
            std::fs::create_dir(prefix.path().join(name)).expect("dir");
        }
        let canonical = |name: &str| dunce::canonicalize(prefix.path().join(name)).expect("path");
        assert_eq!(
            homebrew_dirs(&canonical("bin")),
            vec![canonical("Cellar"), canonical("opt"), canonical("lib")]
        );
        assert!(
            homebrew_dirs(&canonical("lib")).is_empty(),
            "only a prefix's bin"
        );
        let plain = tempfile::tempdir().expect("dir");
        std::fs::create_dir(plain.path().join("bin")).expect("dir");
        assert!(
            homebrew_dirs(&plain.path().join("bin")).is_empty(),
            "no Cellar, no Homebrew"
        );
    }

    #[test]
    #[allow(clippy::expect_used)] // a test: a failed setup should panic
    fn a_homebrew_bin_brings_only_its_git_config_file_when_there_is_one() {
        let prefix = tempfile::tempdir().expect("dir");
        for name in ["bin", "Cellar", "etc"] {
            std::fs::create_dir(prefix.path().join(name)).expect("dir");
        }
        let bin = dunce::canonicalize(prefix.path().join("bin")).expect("path");
        assert_eq!(homebrew_git_config(&bin), None, "no file, nothing to read");

        let config = prefix.path().join("etc").join("gitconfig");
        std::fs::write(&config, "[core]\n").expect("write");
        assert_eq!(
            homebrew_git_config(&bin),
            Some(dunce::canonicalize(&config).expect("path"))
        );

        let plain = tempfile::tempdir().expect("dir");
        std::fs::create_dir_all(plain.path().join("etc")).expect("dir");
        std::fs::write(plain.path().join("etc").join("gitconfig"), "").expect("write");
        assert_eq!(
            homebrew_git_config(&plain.path().join("bin")),
            None,
            "no Cellar, no Homebrew"
        );
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    }

    #[test]
    fn a_linked_worktree_may_write_its_shared_git_folder_but_not_config_or_hooks() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(repo.join("app")).expect("repo");
        git(&repo, &["init", "-q"]);
        git(&repo, &["config", "user.email", "t@example.com"]);
        git(&repo, &["config", "user.name", "t"]);
        std::fs::write(repo.join("app/a.txt"), "a").expect("seed");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "seed"]);
        let tree = temp.path().join("tree");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "side",
                &tree.to_string_lossy(),
            ],
        );

        let common = dunce::canonicalize(repo.join(".git")).expect("common");
        // From the worktree root and from a folder inside it.
        for workspace in [tree.clone(), tree.join("app")] {
            assert_eq!(linked_worktree_git_dir(&workspace), Some(common.clone()));
            let policy = workspace_policy(&workspace, &ShellInventory::discover());
            assert!(policy.writable_roots.contains(&common));
            assert!(policy.readonly_roots.contains(&common.join("config")));
            assert!(policy.readonly_roots.contains(&common.join("hooks")));
            assert!(!policy.denied_paths.contains(&common.join("config")));
        }
        // A normal repository gets no extra writable root, and its own
        // config and hooks are read-only.
        assert_eq!(linked_worktree_git_dir(&repo), None);
        let policy = workspace_policy(&repo, &ShellInventory::discover());
        assert_eq!(policy.writable_roots.len(), 1);
        let own = dunce::canonicalize(repo.join(".git")).expect("git dir");
        assert!(policy.readonly_roots.contains(&own.join("config")));
        assert!(!policy.denied_paths.contains(&own.join("config")));
    }

    #[test]
    fn the_workspace_is_the_only_writable_root() {
        let temp = tempfile::tempdir().expect("tempdir");
        // The policy holds canonical paths, and the file tools check
        // resolved ones; on macOS the temp folder is behind `/var` -> `/private/var`.
        let root = dunce::canonicalize(temp.path()).expect("canonical");
        std::fs::write(root.join(".env"), "A=1").expect("write");
        let shells = ShellInventory::discover();
        let policy = workspace_policy(&root, &shells);
        assert_eq!(policy.writable_roots.len(), 1);
        assert!(policy.allows_write(&root.join("src").join("main.rs")));
        assert!(!policy.allows_write(&root.join(".git").join("config")));
        assert!(!policy.allows_read(&root.join(".env")));
        assert!(!policy.allow_unconfined);
    }

    #[test]
    fn toolchain_folders_are_found_and_unsafe_ones_skipped() {
        let tools = tempfile::tempdir().expect("tools");
        let empty = tempfile::tempdir().expect("empty");
        let exe = if cfg!(windows) {
            "python.exe"
        } else {
            "python"
        };
        std::fs::write(tools.path().join(exe), "").expect("write");
        let workspace = tools.path().join("ws");
        std::fs::create_dir(&workspace).expect("ws");
        let path = std::env::join_paths([tools.path(), empty.path()]).expect("join");

        let found = toolchain_dirs(Path::new("C:/elsewhere"), Some(&path));
        let canonical = dunce::canonicalize(tools.path()).expect("canonical");
        assert_eq!(found, vec![canonical]);
        // A folder that contains the workspace is never exposed.
        assert!(toolchain_dirs(&workspace, Some(&path)).is_empty());
    }

    #[test]
    fn programs_from_winget_are_found_and_nothing_beside_them() {
        let winget = tempfile::tempdir().expect("winget");
        let packages = winget.path().join("Packages");
        let bin = packages.join("Some.Tool_1").join("tool").join("bin");
        let other = winget.path().join("Other");
        for folder in [&bin, &other, &winget.path().join("Links")] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        let path = std::env::join_paths([&packages, &other, &bin, &bin]).expect("join");
        let found = winget_dirs(&packages, Some(&path));
        assert_eq!(found, vec![dunce::canonicalize(&bin).expect("bin")]);
        assert!(winget_dirs(&packages, None).is_empty());
        assert!(winget_dirs(&winget.path().join("none"), Some(&path)).is_empty());
    }

    #[test]
    fn oracles_java_launchers_give_way_to_the_jdk() {
        if std::env::var_os("JAVA_HOME").is_some() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let launchers = temp.path().join("Common Files/Oracle/Java/javapath");
        std::fs::create_dir_all(&launchers).expect("launchers");
        assert_eq!(jdk_behind_launcher(&launchers), None);
        let bin = temp.path().join("Java").join("jdk-26").join("bin");
        std::fs::create_dir_all(&bin).expect("jdk");
        std::fs::write(bin.join("java.exe"), "").expect("java");
        assert_eq!(jdk_behind_launcher(&launchers), Some(bin.clone()));
        assert_eq!(jdk_behind_launcher(&bin), None);
    }

    #[test]
    fn a_jdk_and_go_bring_the_folders_they_read_and_nothing_else() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = dunce::canonicalize(temp.path()).expect("canonical");
        for dir in ["jdk/bin", "jdk/lib", "jdk/conf", "jdk/private"] {
            std::fs::create_dir_all(root.join(dir)).expect("jdk");
        }
        std::fs::write(root.join("jdk/lib/jvm.cfg"), "").expect("cfg");
        for dir in [
            "go/bin",
            "go/src/runtime",
            "go/pkg",
            "other/bin",
            "other/lib",
        ] {
            std::fs::create_dir_all(root.join(dir)).expect("go");
        }
        std::fs::write(root.join("go/src/runtime/proc.go"), "").expect("source");

        let jdk = root.join("jdk");
        let go = root.join("go");
        assert_eq!(
            library_dirs(&jdk.join("bin")),
            vec![jdk.join("lib"), jdk.join("conf")]
        );
        assert_eq!(
            library_dirs(&go.join("bin")),
            vec![go.join("src"), go.join("pkg")]
        );
        assert!(library_dirs(&jdk.join("lib")).is_empty());
        assert!(library_dirs(&root.join("other").join("bin")).is_empty());
    }

    #[test]
    fn the_build_settings_of_the_user_are_shared_and_secrets_are_not() {
        let get = |name: &str| {
            let value = match name {
                "PYTHONPATH" => "C:/work",
                "RAMHARNESS_SANDBOX_ENV" => "MY_FLAG, OPENAI_API_KEY",
                "MY_FLAG" => "on",
                "OPENAI_API_KEY" | "AWS_SECRET_ACCESS_KEY" => "secret",
                "CC" => "",
                _ => return None,
            };
            Some(value.to_string())
        };
        let shared = shared_environment(get);
        let names: Vec<&str> = shared.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["PYTHONPATH", "MY_FLAG"]);
    }

    #[test]
    fn a_venv_exposes_its_python_and_nothing_else() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = dunce::canonicalize(temp.path()).expect("canonical");
        let workspace = root.join("work");
        let venv = workspace.join(".venv");
        std::fs::create_dir_all(&venv).expect("venv");
        let names = |home: &Path| {
            std::fs::write(
                venv.join("pyvenv.cfg"),
                format!("home = {}\nversion = 3\n", home.display()),
            )
            .expect("cfg");
            python_venv_dirs(&workspace, &venv)
        };

        let windows = root.join("py");
        std::fs::create_dir_all(windows.join("Lib")).expect("lib");
        std::fs::write(windows.join("python.exe"), "").expect("exe");
        assert_eq!(names(&windows), Vec::<PathBuf>::new());
        std::fs::write(windows.join("Lib").join("os.py"), "").expect("os.py");
        assert_eq!(names(&windows), vec![windows.clone()]);

        let unix = root.join("opt");
        std::fs::create_dir_all(unix.join("lib").join("python3.12")).expect("lib");
        std::fs::create_dir_all(unix.join("bin")).expect("bin");
        std::fs::write(unix.join("bin").join("python3"), "").expect("exe");
        std::fs::write(unix.join("lib").join("python3.12").join("os.py"), "").expect("os.py");
        assert_eq!(names(&unix.join("bin")), vec![unix.clone()]);

        // uv's short name for it comes along; one the agent could turn does not.
        #[cfg(unix)]
        {
            let alias = root.join("short");
            std::os::unix::fs::symlink(&unix, &alias).expect("link");
            assert_eq!(names(&alias.join("bin")), vec![unix.clone(), alias]);
            let own = workspace.join("short");
            std::os::unix::fs::symlink(&unix, &own).expect("link");
            assert_eq!(names(&own.join("bin")), vec![unix]);
        }

        // A folder of secrets is not a Python, whatever the file says.
        let secrets = root.join(".ssh");
        std::fs::create_dir_all(&secrets).expect("ssh");
        assert_eq!(names(&secrets), Vec::<PathBuf>::new());
        // Nor may it be a folder around the workspace.
        std::fs::create_dir_all(root.join("Lib")).expect("lib");
        std::fs::write(root.join("Lib").join("os.py"), "").expect("os.py");
        std::fs::write(root.join("python.exe"), "").expect("exe");
        assert_eq!(names(&root), Vec::<PathBuf>::new());

        // An environment outside the workspace comes along itself.
        let far = root.join("far");
        std::fs::create_dir_all(&far).expect("far");
        std::fs::write(
            far.join("pyvenv.cfg"),
            format!("home={}", windows.display()),
        )
        .expect("cfg");
        assert_eq!(python_venv_dirs(&workspace, &far), vec![windows, far]);
    }

    #[test]
    fn a_commit_carries_the_persons_own_name() {
        let found =
            b"user.name\nAsha \"A\" Rao\0user.email\nasha@example.org\0core.autocrlf\ntrue\0";
        let temp = tempfile::tempdir().expect("tempdir");
        let config = temp.path().join("config");
        std::fs::write(&config, git_config_of(found)).expect("write");
        let read = |key: &str| {
            let done = std::process::Command::new("git")
                .args(["config", "--file"])
                .arg(&config)
                .args(["--get", key])
                .output()
                .expect("git");
            String::from_utf8_lossy(&done.stdout).trim().to_string()
        };
        assert_eq!(read("user.name"), "Asha \"A\" Rao");
        assert_eq!(read("user.email"), "asha@example.org");
        assert_eq!(read("core.autocrlf"), "true");
        assert_eq!(git_config_of(b""), "");
    }

    #[test]
    fn shell_directories_are_read_only_and_on_path() {
        let temp = tempfile::tempdir().expect("tempdir");
        let shells = ShellInventory::discover();
        let policy = workspace_policy(temp.path(), &shells);
        if let Some(bash) = &shells.bash {
            let dir = bash.program.parent().expect("parent");
            assert!(policy.readonly_roots.iter().any(|root| root == dir));
        }
        assert!(policy.environment.contains_key("PATH"));
        assert_eq!(
            policy.environment.get("HOME").map(String::as_str),
            Some(temp.path().to_string_lossy().as_ref())
        );
    }
}
