//! `ramharness plugins look|add|update|remove|on|off`: plugins and skills
//! from a folder or a Git repository, kept in `~/.ramharness/plugins`.
//!
//! A source is a folder, an https Git address, or `owner/repo` on GitHub,
//! with `/path/inside` and `#branch-or-commit` where needed. It may hold one
//! plugin, one skill (`SKILL.md`), or a marketplace that lists many
//! (`.claude-plugin/marketplace.json`, Claude Code's format).
//!
//! A plugin can bring hooks and servers that run programs, so `look` says
//! what is inside before `add` copies anything. Fetching runs nothing from
//! the repository: no submodules, no links, no install step. A marketplace
//! entry that wants a command run is refused.

use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use ram_agent::plugins::Plugin;
use serde_json::Value;
use serde_json::json;

const MARKETPLACE: &str = ".claude-plugin/marketplace.json";
const MANIFEST: &str = ".claude-plugin/plugin.json";
/// Beside the plugin's own files: where it came from, for `update`.
const RECEIPT: &str = ".ramharness-source.json";
/// What a marketplace entry can pick from a repository.
const PARTS: [&str; 3] = ["skills", "commands", "agents"];
const MAX_FILES: usize = 5_000;
const MAX_BYTES: u64 = 100 * 1024 * 1024;
/// How long a repository that was looked at is kept, so that looking inside
/// one of its plugins and adding it does not get all of it again.
const KEPT: Duration = Duration::from_secs(60 * 60);

/// Where plugins come from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Folder(PathBuf),
    Git {
        url: String,
        /// The folder inside the repository; empty for all of it.
        path: String,
        /// A branch, tag or commit.
        at: Option<String>,
    },
}

impl Source {
    fn parse(text: &str) -> anyhow::Result<Self> {
        let folder = Path::new(text);
        if folder.is_dir() {
            return Ok(Self::Folder(dunce::canonicalize(folder)?));
        }
        let (text, at) = match text.split_once('#') {
            Some((text, at)) => (text, Some(at.to_string())),
            None => (text, None),
        };
        let git = |url: String, path: &str, at: Option<String>| {
            if at
                .as_ref()
                .is_some_and(|at| at.is_empty() || at.starts_with('-'))
            {
                bail!("{at:?} is not a branch, tag or commit");
            }
            let path = path.trim_matches('/').to_string();
            Ok(Self::Git { url, path, at })
        };
        if let Some(rest) = text.strip_prefix("https://github.com/") {
            let mut parts = rest.trim_end_matches('/').splitn(5, '/');
            let (owner, repo) = (parts.next(), parts.next());
            if let (Some(owner), Some(repo)) = (owner, repo) {
                let repo = repo.trim_end_matches(".git");
                let url = format!("https://github.com/{owner}/{repo}.git");
                return match (parts.next(), parts.next()) {
                    (Some("tree"), Some(branch)) => git(
                        url,
                        parts.next().unwrap_or_default(),
                        at.or(Some(branch.to_string())),
                    ),
                    _ => git(url, "", at),
                };
            }
        }
        if text.starts_with("https://") {
            return git(text.to_string(), "", at);
        }
        let named = |part: &str| {
            !part.is_empty()
                && !part.starts_with(['-', '.'])
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        let mut parts = text.splitn(3, '/');
        match (parts.next(), parts.next()) {
            (Some(owner), Some(repo)) if named(owner) && named(repo) => git(
                format!("https://github.com/{owner}/{repo}.git"),
                parts.next().unwrap_or_default(),
                at,
            ),
            _ => bail!("{text} is not a folder here, an https address or owner/repo on GitHub"),
        }
    }

    /// Its files. With `kept`, a repository comes from that folder when it
    /// was put there less than [`KEPT`] ago, and stays there for the next look.
    fn fetch(&self, kept: Option<&Path>) -> anyhow::Result<Fetched> {
        match self {
            Self::Folder(dir) => Ok(Fetched {
                dir: dir.clone(),
                commit: None,
                _temp: None,
            }),
            Self::Git { url, path, at } => {
                let place = kept.map(|dir| dir.join(cache_key(url, at.as_deref())));
                if let Some(place) = &place
                    && is_fresh(place)
                    && let Ok(commit) = std::fs::read_to_string(place.join("commit"))
                {
                    return Ok(Fetched {
                        dir: inside(&place.join("repo"), path)?,
                        commit: Some(commit),
                        _temp: None,
                    });
                }
                let temp = match kept {
                    Some(dir) => {
                        std::fs::create_dir_all(dir)?;
                        forget_old(dir);
                        tempfile::tempdir_in(dir)?
                    }
                    None => tempfile::tempdir()?,
                };
                let repo = temp.path().join("repo");
                git(&[
                    "init",
                    "--quiet",
                    repo.to_str().context("temp folder name")?,
                ])?;
                let run = |args: &[&str]| {
                    let mut all = vec!["-C", repo.to_str().unwrap_or(".")];
                    all.extend(args);
                    git(&all)
                };
                let at = at.as_deref().unwrap_or("HEAD");
                run(&[
                    "fetch",
                    "--quiet",
                    "--depth=1",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--",
                    url,
                    at,
                ])
                .with_context(|| format!("could not get {url}"))?;
                run(&["checkout", "--quiet", "FETCH_HEAD"])?;
                let commit = run(&["rev-parse", "HEAD"])?.trim().to_string();
                if let Some(place) = place {
                    std::fs::write(temp.path().join("commit"), &commit)?;
                    // Another look may have put it there first; this one's files do then.
                    if std::fs::rename(temp.path(), &place).is_ok() {
                        return Ok(Fetched {
                            dir: inside(&place.join("repo"), path)?,
                            commit: Some(commit),
                            _temp: None,
                        });
                    }
                }
                Ok(Fetched {
                    dir: inside(&repo, path)?,
                    commit: Some(commit),
                    _temp: Some(temp),
                })
            }
        }
    }
}

struct Fetched {
    dir: PathBuf,
    commit: Option<String>,
    _temp: Option<tempfile::TempDir>,
}

/// The folder name a repository is kept under.
fn cache_key(url: &str, at: Option<&str>) -> String {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(format!("{url}#{}", at.unwrap_or_default()));
    hash.iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn is_fresh(place: &Path) -> bool {
    std::fs::metadata(place.join("commit"))
        .and_then(|meta| meta.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < KEPT))
}

/// Deletes kept repositories whose time is over, also what a stopped look left.
fn forget_old(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= KEPT));
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Runs Git without prompts, links or line-ending changes.
fn git(args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("git")
        .args(["-c", "core.symlinks=false", "-c", "core.autocrlf=false"])
        .args(["-c", "core.longpaths=true", "-c", "protocol.allow=never"])
        .args(["-c", "protocol.https.allow=always"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .stdin(Stdio::null())
        .output()
        .context("Git is needed to fetch plugins; install it from https://git-scm.com")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `path` under `root`, which it may not leave.
fn inside(root: &Path, path: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(path.trim_start_matches("./"));
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        bail!("{} leaves the source", path.display());
    }
    let full = root.join(path);
    if !full.exists() {
        bail!("there is no {} in the source", path.display());
    }
    Ok(full)
}

/// One plugin a source offers.
#[derive(Debug, Clone, PartialEq)]
struct Offer {
    name: String,
    description: String,
    /// Its marketplace entry; `None` when the source itself is the plugin.
    entry: Option<Value>,
}

fn read_json(path: &Path) -> anyhow::Result<Value> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not valid JSON", path.display()))
}

/// The plugins in `dir`. `fallback` names one without a manifest.
fn offers(dir: &Path, fallback: &str) -> anyhow::Result<Vec<Offer>> {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_string();
    if dir.join(MARKETPLACE).is_file() {
        let listed = read_json(&dir.join(MARKETPLACE))?;
        return Ok(listed["plugins"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| entry["name"].is_string())
            .map(|entry| Offer {
                name: text(entry, "name"),
                description: text(entry, "description"),
                entry: Some(entry.clone()),
            })
            .collect());
    }
    let holds = ["skills", "commands", "agents", "hooks", "output-styles"];
    let is_plugin = dir.join(MANIFEST).is_file()
        || dir.join("SKILL.md").is_file()
        || dir.join(".mcp.json").is_file()
        || holds.iter().any(|name| dir.join(name).is_dir());
    if !is_plugin {
        bail!(
            "there is no plugin, skill or marketplace here (looked for {MANIFEST}, {MARKETPLACE}, SKILL.md and folders such as skills/)"
        );
    }
    let manifest = if dir.join(MANIFEST).is_file() {
        read_json(&dir.join(MANIFEST))?
    } else {
        Value::Null
    };
    let name = text(&manifest, "name");
    Ok(vec![Offer {
        name: if name.is_empty() {
            plain_name(fallback)
        } else {
            name
        },
        description: text(&manifest, "description"),
        entry: None,
    }])
}

/// A folder or repository name as a plugin name.
fn plain_name(text: &str) -> String {
    let last = text.trim_end_matches('/').rsplit(['/', '\\']).next();
    let name: String = last
        .unwrap_or_default()
        .trim_end_matches(".git")
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c if c.is_ascii_alphanumeric() || c == '_' => c,
            _ => '-',
        })
        .collect();
    let name = name.trim_matches('-');
    if name.is_empty() { "plugin" } else { name }.to_string()
}

/// Where a marketplace says a plugin is, besides a path in itself.
fn remote(source: &Value) -> anyhow::Result<Source> {
    let field = |key: &str| source[key].as_str().map(str::to_string);
    let at = field("sha").or_else(|| field("ref"));
    let url = match source["source"].as_str() {
        Some("github") => format!(
            "https://github.com/{}.git",
            field("repo").context("the marketplace names no repository")?
        ),
        Some("url" | "git" | "git-subdir") => {
            let url = field("url").context("the marketplace gives no address")?;
            if url.contains("://") {
                url
            } else {
                format!("https://github.com/{url}.git")
            }
        }
        Some("command") => {
            bail!("it is installed by running a command, which ramharness does not do")
        }
        other => bail!(
            "its kind of source is not supported: {}",
            other.unwrap_or("none")
        ),
    };
    if !url.starts_with("https://") {
        bail!("{url} is not an https address");
    }
    Ok(Source::Git {
        url,
        path: field("path").unwrap_or_default(),
        at,
    })
}

/// A plugin copied out of its source, ready to be moved into place.
struct Staged {
    plugin: Plugin,
    commit: Option<String>,
    temp: tempfile::TempDir,
}

fn stage(
    from: &Fetched,
    offer: &Offer,
    into: &Path,
    kept: Option<&Path>,
) -> anyhow::Result<Staged> {
    std::fs::create_dir_all(into)?;
    let temp = tempfile::tempdir_in(into)?;
    // Without a manifest the folder is the name.
    let root = temp.path().join(plain_name(&offer.name));
    let mut commit = from.commit.clone();
    let mut copied = Copied::default();
    match &offer.entry {
        None => copied.copy(&from.dir, &root)?,
        Some(entry) => {
            // Keeps another repository until its files are copied.
            let _other;
            let dir = match entry["source"].as_str() {
                Some(path) => inside(&from.dir, path)?,
                None => {
                    let other = remote(&entry["source"])?.fetch(kept)?;
                    commit = other.commit;
                    _other = other._temp;
                    other.dir
                }
            };
            // With `strict: false` the entry may be the manifest: it names
            // the parts of a bigger repository that belong to the plugin.
            let parts = PARTS.map(|key| match &entry[key] {
                Value::String(path) => vec![path.clone()],
                Value::Array(paths) => paths
                    .iter()
                    .filter_map(|path| path.as_str().map(str::to_string))
                    .collect(),
                _ => Vec::new(),
            });
            if entry["strict"] == false && !dir.join(MANIFEST).is_file() {
                if parts.iter().all(Vec::is_empty) {
                    copied.copy(&dir, &root)?;
                }
                for (key, paths) in PARTS.iter().zip(&parts) {
                    for path in paths {
                        let part = inside(&dir, path)?;
                        let single = part.is_file() || part.join("SKILL.md").is_file();
                        let name = part.file_name().filter(|_| single);
                        let to = root.join(key);
                        copied.copy(&part, &name.map_or(to.clone(), |name| to.join(name)))?;
                    }
                }
                let mut manifest = entry.as_object().cloned().unwrap_or_default();
                for key in ["source", "strict", "category", "tags"]
                    .iter()
                    .chain(&PARTS)
                {
                    manifest.remove(*key);
                }
                std::fs::create_dir_all(root.join(".claude-plugin"))?;
                std::fs::write(
                    root.join(MANIFEST),
                    serde_json::to_string_pretty(&manifest)?,
                )?;
            } else {
                copied.copy(&dir, &root)?;
            }
        }
    }
    let plugin = Plugin::load(&root, "local", None).map_err(|why| anyhow::anyhow!(why))?;
    Ok(Staged {
        plugin,
        commit,
        temp,
    })
}

/// Copies plain files and folders, within limits.
#[derive(Default)]
struct Copied {
    files: usize,
    bytes: u64,
}

impl Copied {
    fn copy(&mut self, from: &Path, to: &Path) -> anyhow::Result<()> {
        let kind = std::fs::symlink_metadata(from)?;
        if kind.is_symlink() {
            return Ok(());
        }
        if kind.is_file() {
            self.files += 1;
            self.bytes += kind.len();
            if self.files > MAX_FILES || self.bytes > MAX_BYTES {
                bail!("it is too big: more than {MAX_FILES} files or 100 MB");
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(from, to)?;
            return Ok(());
        }
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            if entry.file_name() != ".git" {
                self.copy(&entry.path(), &to.join(entry.file_name()))?;
            }
        }
        Ok(())
    }
}

/// A fingerprint of every file below `root`: the same files give the same
/// one.
fn fingerprint(root: &Path) -> anyhow::Result<String> {
    use sha2::Digest;
    fn walk(root: &Path, dir: &Path, hash: &mut sha2::Sha256) -> anyhow::Result<()> {
        let mut paths = std::fs::read_dir(dir)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()?;
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(root, &path, hash)?;
                continue;
            }
            let name = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = std::fs::read(&path)?;
            for part in [name.as_bytes(), &bytes] {
                hash.update((part.len() as u64).to_le_bytes());
                hash.update(part);
            }
        }
        Ok(())
    }
    let mut hash = sha2::Sha256::new();
    walk(root, root, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// What a plugin brings, for the person who decides about it.
fn contents(plugin: &Plugin) -> Value {
    let stem = |path: &Path| {
        path.file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut skills: Vec<String> = Vec::new();
    for dir in plugin.skill_dirs() {
        if dir.join("SKILL.md").is_file() {
            skills.push(
                dir.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            continue;
        }
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.path().join("SKILL.md").is_file() {
                skills.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    let mut commands: Vec<String> = Vec::new();
    for source in plugin.command_sources() {
        use ram_agent::plugins::CommandSource;
        match source {
            CommandSource::Dir(dir) => commands.extend(
                std::fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "md"))
                    .map(|entry| stem(&entry.path())),
            ),
            CommandSource::File { name, path } => commands.push(name.unwrap_or(stem(&path))),
            CommandSource::Inline { name, .. } => commands.push(name),
        }
    }
    // The programs it runs by itself, word for word.
    let mut hooks: Vec<String> = Vec::new();
    for table in plugin.hook_tables() {
        for (event, groups) in table.as_object().into_iter().flatten() {
            for group in groups.as_array().into_iter().flatten() {
                for hook in group["hooks"].as_array().into_iter().flatten() {
                    let what = ["command", "url", "prompt"]
                        .iter()
                        .find_map(|key| hook[key].as_str())
                        .unwrap_or_default();
                    hooks.push(format!("{event}: {what}"));
                }
            }
        }
    }
    let servers: Vec<String> = plugin
        .mcp_servers()
        .iter()
        .map(|(name, server)| {
            let args = server["args"].as_array().into_iter().flatten();
            let words = server["command"].as_str().into_iter();
            let command: Vec<&str> = words.chain(args.filter_map(Value::as_str)).collect();
            match server["url"].as_str() {
                Some(url) => format!("{name}: {url}"),
                None => format!("{name}: {}", command.join(" ")),
            }
        })
        .collect();
    skills.sort();
    commands.sort();
    json!({
        "skills": skills,
        "commands": commands,
        "agents": plugin.agent_files().iter().map(|path| stem(path)).collect::<Vec<_>>(),
        "hooks": hooks,
        "mcp_servers": servers,
        "programs": plugin.bin_dir().is_some(),
        "monitors": plugin.monitor_entries().len(),
    })
}

fn store(home: &Path) -> PathBuf {
    home.join(".ramharness").join("plugins")
}

/// Half-made copies, beside the plugins so that moving one into place is a
/// rename, and outside them so that a session never loads one.
fn staging(home: &Path) -> PathBuf {
    home.join(".ramharness").join("plugins-new")
}

/// Repositories people looked at, for an hour.
fn cache(home: &Path) -> PathBuf {
    home.join(".ramharness").join("plugins-cache")
}

/// What `source` offers; with `name`, or when there is only one, also what
/// is inside.
pub fn look(home: &Path, source: &str, name: Option<&str>) -> anyhow::Result<Value> {
    let kept = cache(home);
    let from = Source::parse(source)?.fetch(Some(&kept))?;
    let mut found = offers(&from.dir, source.split('#').next().unwrap_or(source))?;
    if let Some(name) = name {
        found.retain(|offer| offer.name == name);
        if found.is_empty() {
            bail!("{source} has no plugin named {name}");
        }
    }
    let (inside, seen) = if let [only] = found.as_slice() {
        let staged = stage(&from, only, &staging(home), Some(&kept))?;
        (
            contents(&staged.plugin),
            Some(fingerprint(&staged.plugin.root)?),
        )
    } else {
        (Value::Null, None)
    };
    let plugins: Vec<Value> = found
        .iter()
        .map(|offer| {
            json!({
                "name": offer.name,
                "description": offer.description,
                "installed": store(home).join(plain_name(&offer.name)).is_dir(),
                "contents": inside,
                "seen": seen,
            })
        })
        .collect();
    Ok(json!({"source": source, "commit": from.commit, "plugins": plugins}))
}

/// Puts a plugin of `source` in place and returns its name. One already
/// there under that name is replaced when it came from the same source.
/// `seen` is the fingerprint `look` gave: other files are then refused.
pub fn add(
    home: &Path,
    source: &str,
    name: Option<&str>,
    seen: Option<&str>,
) -> anyhow::Result<String> {
    let parsed = Source::parse(source)?;
    let source = match &parsed {
        Source::Folder(dir) => dir.display().to_string(),
        Source::Git { .. } => source.to_string(),
    };
    // What was looked at is what is added; without a look it is the newest.
    let kept = seen.map(|_| cache(home));
    let from = parsed.fetch(kept.as_deref())?;
    let mut found = offers(&from.dir, source.split('#').next().unwrap_or(&source))?;
    if let Some(name) = name {
        found.retain(|offer| offer.name == name);
    }
    let offer = match found.as_slice() {
        [only] => only,
        [] => bail!("{source} has no plugin named {}", name.unwrap_or("that")),
        many => {
            let names: Vec<&str> = many.iter().map(|offer| offer.name.as_str()).collect();
            bail!(
                "{source} offers {}; choose one with --name: {}",
                many.len(),
                names.join(", ")
            )
        }
    };
    let staged = stage(&from, offer, &staging(home), kept.as_deref())?;
    let name = staged.plugin.name.clone();
    if seen.is_some_and(|seen| fingerprint(&staged.plugin.root).ok().as_deref() != Some(seen)) {
        bail!("{name} changed since you looked at it; look again");
    }
    let place = store(home).join(&name);
    if place.exists() {
        let before = read_json(&place.join(RECEIPT)).unwrap_or_default();
        if before["source"] != source.as_str() {
            bail!(
                "a plugin named {name} is already there, from {}; remove it first",
                before["source"].as_str().unwrap_or("another place")
            );
        }
    }
    let receipt = json!({
        "source": source,
        "name": offer.entry.is_some().then_some(&offer.name),
        "commit": staged.commit,
    });
    std::fs::write(
        staged.plugin.root.join(RECEIPT),
        serde_json::to_string_pretty(&receipt)?,
    )?;
    std::fs::create_dir_all(store(home))?;
    let old = staged.temp.path().join(".old");
    if place.exists() {
        std::fs::rename(&place, &old)
            .with_context(|| format!("{name} is in use; close its sessions and try again"))?;
    }
    if let Err(err) = std::fs::rename(&staged.plugin.root, &place) {
        if old.exists() {
            let _ = std::fs::rename(&old, &place);
        }
        return Err(err).with_context(|| format!("could not put {name} in place"));
    }
    Ok(name)
}

fn place_of(home: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let place = store(home).join(name);
    if name.is_empty() || plain_name(name) != name || !place.is_dir() {
        bail!("no plugin named {name} in {}", store(home).display());
    }
    Ok(place)
}

/// Gets a plugin again from where it came from. `false`: nothing is new.
pub fn update(home: &Path, name: &str) -> anyhow::Result<bool> {
    let place = place_of(home, name)?;
    let receipt = read_json(&place.join(RECEIPT))
        .with_context(|| format!("{name} was not added with `plugins add`"))?;
    let source = receipt["source"].as_str().context("no source noted")?;
    add(home, source, receipt["name"].as_str(), None)?;
    let now = read_json(&place.join(RECEIPT))?;
    Ok(now["commit"].is_null() || now["commit"] != receipt["commit"])
}

/// Deletes a plugin's files. What it stored for itself
/// (`~/.ramharness/plugins-data`) stays.
pub fn remove(home: &Path, name: &str) -> anyhow::Result<()> {
    let place = place_of(home, name)?;
    // Out of the way first: a folder deleted halfway would still load.
    let trash = staging(home).join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir_all(staging(home))?;
    std::fs::rename(&place, &trash)
        .with_context(|| format!("{name} is in use; close its sessions and try again"))?;
    std::fs::remove_dir_all(&trash)?;
    // Otherwise the same plugin, added again one day, would start switched off.
    note_switch(home, name, None)
}

/// Turns a plugin on or off for new sessions.
pub fn switch(home: &Path, name: &str, on: bool) -> anyhow::Result<()> {
    place_of(home, name)?;
    note_switch(home, name, Some(on))
}

/// Writes a plugin's entry in the settings; `None` takes the entry out.
fn note_switch(home: &Path, name: &str, on: Option<bool>) -> anyhow::Result<()> {
    let path = home.join(".ramharness").join("settings.json");
    let mut settings = if path.is_file() {
        read_json(&path)?
    } else {
        json!({})
    };
    let Some(all) = settings.as_object_mut() else {
        bail!("{} must hold a JSON object", path.display());
    };
    let key = format!("{name}@local");
    match on {
        Some(on) => {
            let plugins = all.entry("enabledPlugins").or_insert_with(|| json!({}));
            if !plugins.is_object() {
                *plugins = json!({});
            }
            plugins[key] = json!(on);
        }
        None => {
            let plugins = all.get_mut("enabledPlugins").and_then(Value::as_object_mut);
            if plugins.and_then(|p| p.remove(&key)).is_none() {
                return Ok(());
            }
        }
    }
    let next = path.with_extension("json.new");
    std::fs::write(&next, serde_json::to_string_pretty(&settings)? + "\n")?;
    std::fs::rename(&next, &path)?;
    Ok(())
}

/// Where a plugin came from, when `add` put it there.
pub fn source_of(plugin: &Plugin) -> Option<String> {
    let receipt = read_json(&plugin.root.join(RECEIPT)).ok()?;
    receipt["source"].as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn write(root: &Path, path: &str, text: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, text).expect("file");
    }

    fn git_source(url: &str, path: &str, at: Option<&str>) -> Source {
        Source::Git {
            url: url.to_string(),
            path: path.to_string(),
            at: at.map(str::to_string),
        }
    }

    #[test]
    fn sources_are_read_as_people_write_them() {
        let parse = |text: &str| Source::parse(text).ok();
        let url = "https://github.com/a/b.git";
        for (text, path, at) in [
            ("a/b", "", None),
            ("a/b/plugins/x#v2", "plugins/x", Some("v2")),
            ("https://github.com/a/b", "", None),
            ("https://github.com/a/b.git", "", None),
            (
                "https://github.com/a/b/tree/main/plugins/x",
                "plugins/x",
                Some("main"),
            ),
        ] {
            assert_eq!(parse(text), Some(git_source(url, path, at)), "{text}");
        }
        for text in [
            "",
            "a",
            "../b/c",
            "-x/y",
            "git@github.com:a/b",
            "http://x.y/z",
            "file:///c/x",
            "a/b#--upload-pack=x",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_plugin_folder_is_shown_added_updated_and_removed() {
        let (home, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (home, dir) = (home.path(), from.path());
        write(
            dir,
            MANIFEST,
            r#"{"name": "tidy", "description": "Keeps things tidy"}"#,
        );
        write(
            dir,
            "skills/sweep/SKILL.md",
            "---\nname: sweep\ndescription: d\n---\n",
        );
        write(dir, "commands/clean.md", "clean up");
        write(
            dir,
            "hooks/hooks.json",
            r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "sweep.sh"}]}]}}"#,
        );
        write(dir, ".git/config", "not copied");
        let source = dir.to_str().unwrap();

        let seen = look(home, source, None).unwrap();
        let plugin = &seen["plugins"][0];
        assert_eq!(
            (&plugin["name"], &plugin["installed"]),
            (&json!("tidy"), &json!(false))
        );
        assert_eq!(plugin["contents"]["skills"], json!(["sweep"]));
        assert_eq!(plugin["contents"]["commands"], json!(["clean"]));
        assert_eq!(plugin["contents"]["hooks"], json!(["Stop: sweep.sh"]));

        let digest = seen["plugins"][0]["seen"].as_str().unwrap();
        assert!(add(home, source, None, Some("other")).is_err());
        assert_eq!(add(home, source, None, Some(digest)).unwrap(), "tidy");
        let place = store(home).join("tidy");
        assert!(place.join("commands/clean.md").is_file() && !place.join(".git").exists());

        write(dir, "commands/clean.md", "clean better");
        assert!(update(home, "tidy").unwrap());
        assert_eq!(
            std::fs::read_to_string(place.join("commands/clean.md")).unwrap(),
            "clean better"
        );

        switch(home, "tidy", false).unwrap();
        let settings = read_json(&home.join(".ramharness/settings.json")).unwrap();
        assert_eq!(settings["enabledPlugins"]["tidy@local"], json!(false));

        assert!(remove(home, "../plugins").is_err());
        remove(home, "tidy").unwrap();
        assert!(!place.exists());
        let settings = read_json(&home.join(".ramharness/settings.json")).unwrap();
        assert_eq!(settings["enabledPlugins"], json!({}));
        assert_eq!(
            std::fs::read_dir(staging(home)).unwrap().count(),
            0,
            "nothing is left behind"
        );
    }

    #[test]
    fn a_repository_that_was_looked_at_is_kept_for_a_while() {
        let home = tempfile::tempdir().unwrap();
        let kept = cache(home.path());
        let url = "https://example.invalid/a/b.git";
        let source = git_source(url, "", None);
        let place = kept.join(cache_key(url, None));
        write(
            &place,
            "repo/SKILL.md",
            "---\nname: s\ndescription: d\n---\n",
        );
        write(&place, "commit", "abc");
        // The address does not exist, so the files can only be the kept ones.
        let found = source.fetch(Some(&kept)).unwrap();
        assert_eq!(found.commit.as_deref(), Some("abc"));
        assert!(found.dir.join("SKILL.md").is_file());
        // Without the kept files, or for another branch, it asks again.
        assert!(source.fetch(None).is_err());
        assert!(git_source(url, "", Some("v2")).fetch(Some(&kept)).is_err());
        // Over time.
        let old = std::time::SystemTime::now() - KEPT * 2;
        let file = std::fs::File::options()
            .write(true)
            .open(place.join("commit"))
            .unwrap();
        file.set_modified(old).unwrap();
        drop(file);
        assert!(!is_fresh(&place));
    }

    #[test]
    fn a_marketplace_entry_can_name_parts_of_a_repository() {
        let (home, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (home, dir) = (home.path(), from.path());
        write(
            dir,
            "skills/one/SKILL.md",
            "---\nname: one\ndescription: d\n---\n",
        );
        write(
            dir,
            "skills/two/SKILL.md",
            "---\nname: two\ndescription: d\n---\n",
        );
        write(
            dir,
            MARKETPLACE,
            r#"{"plugins": [
            {"name": "first", "description": "One skill", "source": "./", "strict": false, "skills": ["./skills/one"]},
            {"name": "bad", "source": {"source": "command", "command": "x"}},
            {"name": "out", "source": "./../elsewhere"}
        ]}"#,
        );
        let source = dir.to_str().unwrap();
        let seen = look(home, source, None).unwrap();
        assert_eq!(seen["plugins"].as_array().unwrap().len(), 3);
        assert_eq!(seen["plugins"][0]["contents"], Value::Null);

        let one = look(home, source, Some("first")).unwrap();
        assert_eq!(one["plugins"][0]["contents"]["skills"], json!(["one"]));
        assert!(
            add(home, source, None, None)
                .unwrap_err()
                .to_string()
                .contains("--name")
        );
        assert_eq!(add(home, source, Some("first"), None).unwrap(), "first");
        assert!(!store(home).join("first/skills/two").exists());
        for name in ["bad", "out"] {
            assert!(add(home, source, Some(name), None).is_err(), "{name}");
        }
    }
}
