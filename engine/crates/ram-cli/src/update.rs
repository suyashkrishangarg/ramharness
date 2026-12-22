//! `ramharness update`: replaces this binary with the newest release (ADR 0055).
//!
//! The newest tag comes from where `releases/latest` redirects, which needs no
//! GitHub token and has no API rate limit. The platform archive and its
//! `.sha256` are downloaded from the release, the hash is checked, the archive
//! is unpacked with the system `tar` (Windows 10 and later ship one that reads
//! zip files), the new binary must report the new version, and then it takes
//! the old one's place by rename: on Windows the running `.exe` is renamed to
//! `.old` first, as a running program cannot be overwritten but can be renamed.
//!
//! `chat` also checks, at most once a day and without waiting for it, and
//! shows a line when a newer release is out. `RAMHARNESS_NO_UPDATE_CHECK=1`
//! turns that off.

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use sha2::Digest;

/// Where releases come from.
const REPO_URL: &str = "https://github.com/suyashkrishangarg/ramharness";
/// Overrides [`REPO_URL`], for a fork or a test server.
pub(crate) const REPO_URL_ENV: &str = "RAMHARNESS_UPDATE_URL";
/// `1` turns off the passive check in `chat`.
pub(crate) const NO_CHECK_ENV: &str = "RAMHARNESS_NO_UPDATE_CHECK";
/// How long a passive check's answer is reused.
const CHECK_EVERY: chrono::Duration = chrono::Duration::hours(24);

fn repo_url() -> String {
    std::env::var(REPO_URL_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| REPO_URL.to_string())
        .trim_end_matches('/')
        .to_string()
}

fn current_version() -> semver::Version {
    #[allow(clippy::expect_used)] // the crate version is always valid semver
    semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("crate version")
}

/// The release archive for a platform, as the release scripts name it.
pub(crate) fn asset_name(version: &str, os: &str, arch: &str) -> anyhow::Result<String> {
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => bail!("there is no ramharness release for {other} processors"),
    };
    Ok(match os {
        // Only an x64 build is published; Windows on Arm runs it emulated.
        "windows" => format!("ramharness-{version}-windows-x64.zip"),
        "linux" => format!("ramharness-{version}-linux-{arch}.tar.gz"),
        "macos" => format!("ramharness-{version}-macos-{arch}.tar.gz"),
        other => bail!("there is no ramharness release for {other}"),
    })
}

/// The tag a `releases/latest` redirect points at.
pub(crate) fn tag_from_location(location: &str) -> Option<String> {
    let (_, tag) = location
        .trim_end_matches('/')
        .rsplit_once("/releases/tag/")?;
    let tag = tag.split(['?', '#']).next()?;
    (!tag.is_empty() && !tag.contains('/')).then(|| tag.to_string())
}

/// The version of a `vX.Y.Z` tag.
pub(crate) fn tag_version(tag: &str) -> Option<semver::Version> {
    semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
}

/// The hash in a `.sha256` file (`<hex>  <name>`), lower-cased.
pub(crate) fn parse_sha256(text: &str) -> Option<String> {
    let hash = text.split_whitespace().next()?.to_ascii_lowercase();
    (hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(hash)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn client(redirects: bool, timeout: Duration) -> anyhow::Result<reqwest::Client> {
    let policy = if redirects {
        reqwest::redirect::Policy::limited(10)
    } else {
        reqwest::redirect::Policy::none()
    };
    Ok(reqwest::Client::builder()
        .user_agent(concat!("ramharness/", env!("CARGO_PKG_VERSION")))
        .redirect(policy)
        .timeout(timeout)
        .build()?)
}

/// The newest release's tag.
async fn latest_tag(timeout: Duration) -> anyhow::Result<String> {
    let url = format!("{}/releases/latest", repo_url());
    let response = client(false, timeout)?
        .get(&url)
        .send()
        .await
        .with_context(|| format!("could not reach {url}"))?;
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    match location.as_deref().and_then(tag_from_location) {
        Some(tag) => Ok(tag),
        None => bail!(
            "{url} answered {} without naming a release",
            response.status()
        ),
    }
}

async fn download(url: &str) -> anyhow::Result<Vec<u8>> {
    let response = client(true, Duration::from_secs(600))?
        .get(url)
        .send()
        .await
        .with_context(|| format!("could not download {url}"))?;
    if !response.status().is_success() {
        bail!("{url}: {}", response.status());
    }
    Ok(response.bytes().await?.to_vec())
}

/// Whether the Microsoft Store installed this binary: it keeps its apps in a
/// folder of that name, which only Windows can write to.
fn from_store(exe: &Path) -> bool {
    cfg!(windows)
        && exe
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case("WindowsApps"))
}

/// Where this binary came from, when that means `update` must not replace it.
fn managed_elsewhere(exe: &Path) -> Option<&'static str> {
    let dir = exe.parent()?;
    if from_store(exe) {
        return Some("this ramharness came from the Microsoft Store, which updates it");
    }
    if dir.join("ramharness-desktop.exe").exists() || dir.join("ramharness-desktop").exists() {
        return Some(
            "this ramharness came with the desktop app, which updates it: \
             open Settings → About → Check for updates",
        );
    }
    let in_target = exe.components().any(|part| part.as_os_str() == "target")
        && matches!(
            dir.file_name().and_then(|name| name.to_str()),
            Some("debug" | "release")
        );
    in_target.then_some("this ramharness is a build from source: pull and rebuild instead")
}

/// `ramharness update [--check]`.
pub(crate) async fn run(check_only: bool) -> anyhow::Result<()> {
    let current = current_version();
    let tag = latest_tag(Duration::from_secs(20)).await?;
    let Some(latest) = tag_version(&tag) else {
        bail!("the newest release, {tag}, is not a version this ramharness understands");
    };
    remember(&tag);
    if latest <= current {
        println!("ramharness {current} is the newest release.");
        return Ok(());
    }
    if check_only {
        println!(
            "ramharness {latest} is out (this is {current}). Run `ramharness update` to install it."
        );
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    if let Some(reason) = managed_elsewhere(&exe) {
        bail!("{reason}");
    }
    let asset = asset_name(
        &latest.to_string(),
        std::env::consts::OS,
        std::env::consts::ARCH,
    )?;
    let base = format!("{}/releases/download/{tag}", repo_url());
    println!("Downloading {asset}…");
    let archive = download(&format!("{base}/{asset}")).await?;
    let sums = download(&format!("{base}/{asset}.sha256")).await?;
    let want = parse_sha256(&String::from_utf8_lossy(&sums))
        .ok_or_else(|| anyhow::anyhow!("{asset}.sha256 holds no SHA-256 hash"))?;
    let got = hex(&sha2::Sha256::digest(&archive));
    if got != want {
        bail!(
            "{asset} does not match its checksum (expected {want}, got {got}); nothing was changed"
        );
    }
    let work = tempfile::Builder::new()
        .prefix("ramharness-update-")
        .tempdir()?;
    let archive_path = work.path().join(&asset);
    std::fs::write(&archive_path, &archive)?;
    let unpacked = work.path().join("unpacked");
    std::fs::create_dir(&unpacked)?;
    unpack(&archive_path, &unpacked)?;
    let name = if cfg!(windows) {
        "ramharness.exe"
    } else {
        "ramharness"
    };
    let new = unpacked.join(name);
    if !new.is_file() {
        bail!("{asset} holds no {name}");
    }
    check_reports(&new, &latest)?;
    replace(&exe, &new)?;
    println!(
        "Updated ramharness {current} → {latest} at {}.",
        exe.display()
    );
    Ok(())
}

fn unpack(archive: &Path, into: &Path) -> anyhow::Result<()> {
    let tar = if cfg!(windows) {
        // Not Git's GNU tar, which cannot read zip files.
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        system.join("System32").join("tar.exe")
    } else {
        PathBuf::from("tar")
    };
    let status = std::process::Command::new(&tar)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .status()
        .with_context(|| format!("could not run {}", tar.display()))?;
    if !status.success() {
        bail!("{} could not unpack {}", tar.display(), archive.display());
    }
    Ok(())
}

/// The downloaded binary must start and report the version it was released as.
fn check_reports(binary: &Path, version: &semver::Version) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(binary, std::fs::Permissions::from_mode(0o755))?;
    }
    let output = std::process::Command::new(binary)
        .args(["version", "--json"])
        .output()
        .context("the downloaded ramharness did not start")?;
    let reported: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    let reported = reported["version"].as_str().unwrap_or("");
    if reported != version.to_string() {
        bail!(
            "the downloaded ramharness reports version {reported:?}, not {version}; nothing was changed"
        );
    }
    Ok(())
}

/// Puts `new` in place of `exe`. The copy lands next to `exe` first, so the
/// final step is a rename on one volume; a failure puts the old binary back.
pub(crate) fn replace(exe: &Path, new: &Path) -> anyhow::Result<()> {
    let staged = sibling(exe, "new");
    std::fs::copy(new, &staged)
        .with_context(|| format!("could not write next to {}", exe.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    if cfg!(windows) {
        let old = sibling(exe, "old");
        let _ = std::fs::remove_file(&old);
        if let Err(err) = std::fs::rename(exe, &old) {
            let _ = std::fs::remove_file(&staged);
            return Err(err).with_context(|| format!("could not move {} aside", exe.display()));
        }
        if let Err(err) = std::fs::rename(&staged, exe) {
            let _ = std::fs::rename(&old, exe);
            let _ = std::fs::remove_file(&staged);
            return Err(err)
                .with_context(|| format!("could not put the new {} in place", exe.display()));
        }
    } else if let Err(err) = std::fs::rename(&staged, exe) {
        let _ = std::fs::remove_file(&staged);
        return Err(err)
            .with_context(|| format!("could not put the new {} in place", exe.display()));
    }
    Ok(())
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(suffix);
    exe.with_file_name(name)
}

/// Removes the `.old` binary an earlier update on Windows left behind (it was
/// running then, so it could not be deleted).
pub(crate) fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        let old = sibling(&exe, "old");
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
    }
}

// ---- the passive check ------------------------------------------------------

fn cache_path() -> Option<PathBuf> {
    Some(
        ram_server::provider::user_home()?
            .join(".ramharness")
            .join("update-check.json"),
    )
}

fn remember(tag: &str) {
    if let Some(path) = cache_path() {
        let entry = serde_json::json!({
            "checked_at": chrono::Utc::now().to_rfc3339(),
            "from": repo_url(),
            "latest": tag,
        });
        let _ = std::fs::write(path, entry.to_string());
    }
}

/// The cached newest tag, when the cache is younger than [`CHECK_EVERY`] and
/// came from the same place `from` (a fork or test server keeps its own).
pub(crate) fn cached(text: &str, from: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let entry: serde_json::Value = serde_json::from_str(text).ok()?;
    if entry["from"].as_str() != Some(from) {
        return None;
    }
    let at = chrono::DateTime::parse_from_rfc3339(entry["checked_at"].as_str()?).ok()?;
    let age = now.signed_duration_since(at.with_timezone(&chrono::Utc));
    (age >= chrono::Duration::zero() && age < CHECK_EVERY)
        .then(|| entry["latest"].as_str().map(str::to_string))
        .flatten()
}

/// The line `chat` shows when `latest` is newer than this binary.
pub(crate) fn notice(current: &semver::Version, latest_tag: &str) -> Option<String> {
    let latest = tag_version(latest_tag)?;
    (latest > *current).then(|| {
        format!("ramharness {latest} is out (this is {current}): run `ramharness update`, or update the desktop app")
    })
}

/// For `chat`: the update line, if there is a newer release. Reads the day-old
/// cache when it can; otherwise asks GitHub with a short timeout. Errors stay
/// quiet: a missed check is not worth a message.
pub(crate) async fn passive_notice() -> Option<String> {
    if std::env::var(NO_CHECK_ENV).is_ok_and(|value| value == "1")
        || std::env::current_exe().is_ok_and(|exe| from_store(&exe))
    {
        return None;
    }
    clean_up();
    let fresh = cache_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| cached(&text, &repo_url(), chrono::Utc::now()));
    let tag = match fresh {
        Some(tag) => tag,
        None => {
            let tag = latest_tag(Duration::from_secs(4)).await.ok()?;
            remember(&tag);
            tag
        }
    };
    notice(&current_version(), &tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_names_match_the_release_scripts() {
        assert_eq!(
            asset_name("0.3.3", "windows", "x86_64").ok().as_deref(),
            Some("ramharness-0.3.3-windows-x64.zip")
        );
        assert_eq!(
            asset_name("0.3.3", "windows", "aarch64").ok().as_deref(),
            Some("ramharness-0.3.3-windows-x64.zip")
        );
        assert_eq!(
            asset_name("0.3.3", "linux", "aarch64").ok().as_deref(),
            Some("ramharness-0.3.3-linux-arm64.tar.gz")
        );
        assert_eq!(
            asset_name("0.3.3", "macos", "x86_64").ok().as_deref(),
            Some("ramharness-0.3.3-macos-x64.tar.gz")
        );
        assert!(asset_name("0.3.3", "freebsd", "x86_64").is_err());
        assert!(asset_name("0.3.3", "linux", "riscv64").is_err());
    }

    #[test]
    fn the_latest_redirect_names_the_tag() {
        assert_eq!(
            tag_from_location("https://github.com/o/r/releases/tag/v0.3.3").as_deref(),
            Some("v0.3.3")
        );
        assert_eq!(
            tag_from_location("https://github.com/o/r/releases").as_deref(),
            None
        );
        assert_eq!(
            tag_from_location("https://github.com/o/r/releases/tag/").as_deref(),
            None
        );
        assert_eq!(tag_version("v0.3.3"), semver::Version::parse("0.3.3").ok());
        assert_eq!(tag_version("nightly"), None);
    }

    #[test]
    fn a_checksum_file_gives_its_hash() {
        let hash = "AB".repeat(32);
        assert_eq!(
            parse_sha256(&format!("{hash}  ramharness.zip")),
            Some(hash.to_ascii_lowercase())
        );
        assert_eq!(parse_sha256("not-a-hash  x"), None);
        assert_eq!(parse_sha256(""), None);
    }

    #[test]
    fn only_a_newer_release_gets_a_notice() {
        let current = semver::Version::new(0, 3, 2);
        assert!(notice(&current, "v0.3.3").is_some_and(|text| text.contains("0.3.3 is out")));
        assert_eq!(notice(&current, "v0.3.2"), None);
        assert_eq!(notice(&current, "v0.3.1"), None);
        assert_eq!(notice(&current, "junk"), None);
    }

    #[test]
    fn the_cache_is_used_for_a_day() {
        let now = chrono::Utc::now();
        let entry = |at: chrono::DateTime<chrono::Utc>| {
            serde_json::json!({ "checked_at": at.to_rfc3339(), "from": "https://x", "latest": "v9.9.9" })
                .to_string()
        };
        assert_eq!(
            cached(&entry(now - chrono::Duration::hours(2)), "https://x", now).as_deref(),
            Some("v9.9.9")
        );
        assert_eq!(
            cached(&entry(now - chrono::Duration::hours(25)), "https://x", now),
            None
        );
        assert_eq!(
            cached(&entry(now + chrono::Duration::hours(2)), "https://x", now),
            None
        );
        assert_eq!(cached("{}", "https://x", now), None);
        let other = entry(now - chrono::Duration::hours(2));
        assert_eq!(cached(&other, "https://fork", now), None);
    }

    #[test]
    #[allow(clippy::expect_used)] // a test: a failed setup should panic
    fn replacing_swaps_the_binary_and_leaves_no_staged_copy() {
        let dir = tempfile::tempdir().expect("dir");
        let exe = dir.path().join(if cfg!(windows) {
            "ramharness.exe"
        } else {
            "ramharness"
        });
        let new = dir.path().join("downloaded");
        std::fs::write(&exe, "old").expect("exe");
        std::fs::write(&new, "new").expect("new");
        replace(&exe, &new).expect("replace");
        assert_eq!(std::fs::read_to_string(&exe).expect("read"), "new");
        assert!(!sibling(&exe, "new").exists());
        assert_eq!(sibling(&exe, "old").exists(), cfg!(windows));
    }

    #[test]
    fn a_desktop_or_source_build_is_not_replaced() {
        let dir = tempfile::tempdir().ok();
        let Some(dir) = dir else { return };
        let exe = dir.path().join("ramharness.exe");
        assert_eq!(managed_elsewhere(&exe), None);
        let _ = std::fs::write(dir.path().join("ramharness-desktop.exe"), "");
        assert!(managed_elsewhere(&exe).is_some_and(|why| why.contains("desktop app")));
        let source = Path::new("/src/engine/target/release/ramharness");
        assert!(managed_elsewhere(source).is_some_and(|why| why.contains("from source")));
        if cfg!(windows) {
            let store = Path::new(
                r"C:\Program Files\WindowsApps\ramharness_0.4.0.0_x64__a1\ramharness.exe",
            );
            assert!(managed_elsewhere(store).is_some_and(|why| why.contains("Store")));
        }
    }
}
