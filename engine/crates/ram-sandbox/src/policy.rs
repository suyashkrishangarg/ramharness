//! What a sandboxed process may touch.
//!
//! A policy is data, not code: it can be printed, compared and tested without a
//! live sandbox. Backends translate it to their own dialect (MXC filesystem
//! policy, or "not enforced" for the local backend) and never widen it.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

/// Whether a sandboxed process may reach the network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NetworkMode {
    /// Egress, ingress and host loopback are all denied. The default.
    #[default]
    Deny,
    /// The host network is reachable. Requires an explicit opt-in.
    Allow,
}

/// Filesystem, network and environment restrictions for one sandboxed run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxPolicy {
    /// Roots the process may write. Must be absolute and non-empty.
    pub writable_roots: Vec<PathBuf>,
    /// Roots the process may read but not write.
    pub readonly_roots: Vec<PathBuf>,
    /// Paths that are refused even when a parent root would allow them.
    pub denied_paths: Vec<PathBuf>,
    /// Network reachability.
    pub network: NetworkMode,
    /// Verbatim child environment. Nothing is inherited unless listed here.
    pub environment: BTreeMap<String, String>,
    /// Allows [`crate::LocalBackend`] to run without enforcement. Off by
    /// default so no tool path can silently bypass the sandbox.
    pub allow_unconfined: bool,
    /// Asks the backend to record structured denials. Costs extra on Windows
    /// (an ETW trace per run), so it is off unless a caller expects a denial.
    pub capture_denials: bool,
    /// HTTP proxy URL handed to the sandbox for cooperative egress. Only
    /// meaningful with [`NetworkMode::Allow`], and only a loopback URL is
    /// accepted so a policy cannot redirect the child at a remote proxy.
    pub network_proxy: Option<String>,
    /// Whether the child may load desktop DLLs and reach the window station.
    ///
    /// This is not permission to read the clipboard or inject input; those
    /// stay closed. Windows shells (PowerShell 5.1, Node, `where.exe`) abort at
    /// startup with `STATUS_DLL_INIT_FAILED` when MXC's UI isolation is left at
    /// its default, so the default is on. It has no effect off Windows.
    pub desktop_access: bool,
    /// Whether the child is attached to a pseudo-terminal instead of pipes.
    pub pty: bool,
}

impl SandboxPolicy {
    /// A deny-network policy with one writable root and no environment.
    pub fn new(writable_root: impl Into<PathBuf>) -> Self {
        Self {
            writable_roots: vec![writable_root.into()],
            readonly_roots: Vec::new(),
            denied_paths: Vec::new(),
            network: NetworkMode::Deny,
            environment: BTreeMap::new(),
            allow_unconfined: false,
            capture_denials: false,
            network_proxy: None,
            desktop_access: true,
            pty: false,
        }
    }

    /// A Windows policy that MXC's ProcessContainer backend can launch.
    ///
    /// The system root is readable so the shell and its DLLs load; the
    /// environment is the verbatim block MXC demands (`SystemDrive`,
    /// `LOCALAPPDATA`, ...) with the user profile redirected into the
    /// workspace.
    #[cfg(windows)]
    pub fn windows_process_container(writable_root: impl Into<PathBuf>) -> Self {
        let writable_root = writable_root.into();
        let system_root = host_system_root();
        let environment = required_windows_environment(&system_root, &writable_root);
        let mut policy = Self::new(&writable_root).with_readonly_root(&system_root);
        policy.environment = environment.into_iter().collect();
        policy
    }

    /// A Unix policy that MXC's Bubblewrap (Linux) or Seatbelt (macOS) backend
    /// can launch.
    ///
    /// MXC's Unix baselines already bind the system directories a shell needs;
    /// these roots are the same set, listed explicitly so the policy remains
    /// meaningful to backends that do not carry a baseline. `/usr/local` is
    /// deliberately absent: it is user-managed software, not part of the
    /// operating system.
    #[cfg(unix)]
    pub fn unix_process(writable_root: impl Into<PathBuf>) -> Self {
        let writable_root = writable_root.into();
        let mut policy = Self::new(&writable_root);
        for root in [
            "/bin",
            "/usr/bin",
            "/usr/lib",
            "/usr/lib64",
            "/usr/share",
            "/etc",
        ] {
            if Path::new(root).is_dir() {
                policy = policy.with_readonly_root(root);
            }
        }
        let path = std::env::var("PATH")
            .unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_string());
        let home = writable_root.join("home");
        let environment = [
            ("PATH".to_string(), path),
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            (
                "TMPDIR".to_string(),
                writable_root.to_string_lossy().into_owned(),
            ),
            ("LANG".to_string(), "C.UTF-8".to_string()),
            ("TERM".to_string(), "dumb".to_string()),
        ];
        policy.environment = environment.into_iter().collect();
        policy
    }

    pub fn with_readonly_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.readonly_roots.push(root.into());
        self
    }

    pub fn with_denied_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.denied_paths.push(path.into());
        self
    }

    pub fn with_denied_paths(mut self, paths: impl IntoIterator<Item = PathBuf>) -> Self {
        self.denied_paths.extend(paths);
        self
    }

    pub fn with_network(mut self, network: NetworkMode) -> Self {
        self.network = network;
        self
    }

    pub fn with_environment(mut self, entries: impl IntoIterator<Item = (String, String)>) -> Self {
        self.environment.extend(entries);
        self
    }

    pub fn with_allow_unconfined(mut self, allow: bool) -> Self {
        self.allow_unconfined = allow;
        self
    }

    pub fn with_denial_capture(mut self, capture: bool) -> Self {
        self.capture_denials = capture;
        self
    }

    /// Hands the child a loopback HTTP proxy for cooperative egress.
    pub fn with_network_proxy(mut self, proxy: impl Into<String>) -> Self {
        self.network_proxy = Some(proxy.into());
        self
    }

    /// Whether the child may load desktop DLLs. Clipboard and input injection
    /// stay closed either way.
    pub fn with_desktop_access(mut self, access: bool) -> Self {
        self.desktop_access = access;
        self
    }

    /// Runs the child attached to a pseudo-terminal instead of pipes.
    pub fn with_pty(mut self, pty: bool) -> Self {
        self.pty = pty;
        self
    }

    /// The only root a caller should treat as "the workspace".
    pub fn primary_writable_root(&self) -> Option<&Path> {
        self.writable_roots.first().map(PathBuf::as_path)
    }

    /// Checks the policy can be handed to a backend.
    pub fn validate(&self) -> Result<(), SandboxPolicyError> {
        if self.writable_roots.is_empty() {
            return Err(SandboxPolicyError::NoWritableRoot);
        }
        for path in self
            .writable_roots
            .iter()
            .chain(self.readonly_roots.iter())
            .chain(self.denied_paths.iter())
        {
            validate_absolute(path)?;
        }
        for key in self.environment.keys() {
            if key.is_empty() || key.contains('=') {
                return Err(SandboxPolicyError::BadEnvironmentKey(key.clone()));
            }
        }
        if let Some(proxy) = &self.network_proxy {
            if self.network != NetworkMode::Allow {
                return Err(SandboxPolicyError::ProxyRequiresNetwork);
            }
            if !is_loopback_http_proxy(proxy) {
                return Err(SandboxPolicyError::BadNetworkProxy(proxy.clone()));
            }
        }
        Ok(())
    }

    /// Whether `path` is inside a writable root and not denied.
    pub fn allows_write(&self, path: &Path) -> bool {
        !self.is_denied(path)
            && self
                .writable_roots
                .iter()
                .any(|root| path_is_within(path, root))
    }

    /// Whether `path` is inside a writable or read-only root and not denied.
    pub fn allows_read(&self, path: &Path) -> bool {
        !self.is_denied(path)
            && self
                .writable_roots
                .iter()
                .chain(self.readonly_roots.iter())
                .any(|root| path_is_within(path, root))
    }

    /// Whether `path` matches a denied path or sits below one.
    pub fn is_denied(&self, path: &Path) -> bool {
        self.denied_paths
            .iter()
            .any(|denied| path_is_within(path, denied))
    }
}

/// Why a policy cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxPolicyError {
    #[error("a sandbox policy needs at least one writable root")]
    NoWritableRoot,
    #[error("sandbox path {path:?} is not absolute")]
    RelativePath { path: PathBuf },
    #[error("sandbox path {path:?} contains a `..` component; resolve it first")]
    UnnormalizedPath { path: PathBuf },
    #[error("environment key {0:?} is not a valid variable name")]
    BadEnvironmentKey(String),
    #[error("network proxy {0:?} must be an http:// loopback URL")]
    BadNetworkProxy(String),
    #[error("a network proxy is only usable when the policy allows the network")]
    ProxyRequiresNetwork,
}

/// Whether an HTTP proxy URL names a loopback endpoint.
///
/// MXC's host-process backends require a localhost proxy, and accepting a
/// remote URL would turn the policy into an egress redirect rather than a
/// restriction. Only `http://` is accepted: a `https://` proxy needs TLS
/// termination inside the proxy, which this build does not provide.
pub fn is_loopback_http_proxy(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let Some((host, port)) = split_authority(authority) else {
        return false;
    };
    if port == 0 {
        return false;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Splits `host:port`, `[v6]:port` or a bare host (default port 80).
fn split_authority(authority: &str) -> Option<(&str, u16)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(port) => port.parse().ok()?,
            None if tail.is_empty() => 80,
            None => return None,
        };
        return Some((host, port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => Some((host, port.parse().ok()?)),
        Some(_) => None,
        None if authority.is_empty() => None,
        None => Some((authority, 80)),
    }
}

fn validate_absolute(path: &Path) -> Result<(), SandboxPolicyError> {
    if !path.is_absolute() {
        return Err(SandboxPolicyError::RelativePath {
            path: path.to_path_buf(),
        });
    }
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(SandboxPolicyError::UnnormalizedPath {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// Component-wise containment that is case-insensitive on Windows.
///
/// A path that still contains a `..` component is never contained: textual
/// prefix matching would otherwise let `root/../outside` pass as `root`.
pub fn path_is_within(candidate: &Path, root: &Path) -> bool {
    if candidate
        .components()
        .any(|part| part == Component::ParentDir)
    {
        return false;
    }
    let candidate = comparable(candidate);
    let root = comparable(root);
    if root.is_empty() {
        return false;
    }
    candidate == root || candidate.starts_with(&format!("{root}{}", std::path::MAIN_SEPARATOR))
}

fn comparable(path: &Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        let mut text = text.replace('/', "\\");
        while text.len() > 3 && text.ends_with('\\') {
            text.pop();
        }
        text.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        let mut text = text.into_owned();
        while text.len() > 1 && text.ends_with('/') {
            text.pop();
        }
        text
    }
}

/// The host's Windows directory, for read-only roots and `SystemRoot`.
#[cfg(windows)]
pub fn host_system_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

/// The verbatim environment a Windows process container needs to launch.
///
/// MXC validates an explicit environment block and refuses to start a process
/// container without `SystemDrive` and `LOCALAPPDATA`; the C0.5 probe found
/// this the hard way. `LOCALAPPDATA` points inside the writable root so the
/// child cannot write to the real user profile.
pub fn required_windows_environment(
    system_root: &Path,
    writable_root: &Path,
) -> Vec<(String, String)> {
    let system_drive = system_root
        .components()
        .next()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .filter(|drive| drive.ends_with(':'))
        .unwrap_or_else(|| "C:".to_string());
    let system_root = system_root.to_string_lossy().into_owned();
    let system32 = format!("{system_root}\\System32");
    vec![
        ("SystemRoot".to_string(), system_root.clone()),
        ("SystemDrive".to_string(), system_drive.clone()),
        ("windir".to_string(), system_root.clone()),
        ("PATH".to_string(), format!("{system32};{system_root}")),
        ("COMSPEC".to_string(), format!("{system32}\\cmd.exe")),
        ("PATHEXT".to_string(), ".COM;.EXE;.BAT;.CMD".to_string()),
        // Without it Windows PowerShell takes the machine's module path from
        // the registry. One folder there the container cannot read (GitHub's
        // runners list `C:\Modules\az_*` first) stops command discovery, so
        // even `Set-Content` is "not recognized", after a 20 second search.
        (
            "PSModulePath".to_string(),
            format!(
                "{system32}\\WindowsPowerShell\\v1.0\\Modules;{system_drive}\\Program Files\\WindowsPowerShell\\Modules"
            ),
        ),
        (
            "TEMP".to_string(),
            writable_root.to_string_lossy().into_owned(),
        ),
        (
            "TMP".to_string(),
            writable_root.to_string_lossy().into_owned(),
        ),
        (
            "LOCALAPPDATA".to_string(),
            writable_root
                .join("localappdata")
                .to_string_lossy()
                .into_owned(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn base() -> PathBuf {
        std::path::absolute(std::env::temp_dir())
            .expect("absolute temp dir")
            .join("ramharness-policy-test")
    }

    fn workspace() -> PathBuf {
        base().join("workspace")
    }

    fn policy() -> SandboxPolicy {
        SandboxPolicy::new(workspace())
            .with_readonly_root(base().join("vendor"))
            .with_denied_path(workspace().join(".git").join("config"))
    }

    #[test]
    fn writable_roots_are_enforced_component_wise() {
        let policy = policy();
        let root = workspace();
        assert!(policy.allows_write(&root.join("src").join("main.rs")));
        assert!(!policy.allows_write(&root.with_extension("other").join("main.rs")));
        assert!(!policy.allows_write(&base().join("vendor").join("dep.rs")));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_compare_case_insensitively() {
        let policy = policy();
        let upper = workspace().to_string_lossy().to_uppercase();
        assert!(policy.allows_write(Path::new(&format!("{upper}\\src\\main.rs"))));
    }

    #[test]
    fn read_only_roots_allow_reads_but_not_writes() {
        let policy = policy();
        let root = workspace();
        let readonly = base().join("vendor").join("dep.rs");
        assert!(policy.allows_read(&readonly));
        assert!(!policy.allows_write(&readonly));
        assert!(!policy.allows_read(&root.join("..").join("outside.txt")));
    }

    #[test]
    fn denied_paths_win_over_a_writable_parent() {
        let policy = policy();
        let root = workspace();
        assert!(!policy.allows_read(&root.join(".git").join("config")));
        assert!(!policy.allows_write(&root.join(".git").join("config")));
        assert!(policy.allows_read(&root.join(".git").join("HEAD")));
    }

    #[test]
    fn relative_and_unresolved_paths_are_rejected() {
        let relative = SandboxPolicy::new(Path::new("repo"));
        assert_eq!(
            relative.validate().expect_err("relative root"),
            SandboxPolicyError::RelativePath {
                path: PathBuf::from("repo")
            }
        );

        let unresolved = SandboxPolicy::new(workspace().join("..").join("repo"));
        assert!(matches!(
            unresolved.validate().expect_err("parent component"),
            SandboxPolicyError::UnnormalizedPath { .. }
        ));

        assert_eq!(
            SandboxPolicy::default().validate().expect_err("no root"),
            SandboxPolicyError::NoWritableRoot
        );
    }

    #[test]
    fn environment_keys_are_validated() {
        let bad = SandboxPolicy::new(workspace())
            .with_environment(vec![("A=B".to_string(), "x".to_string())]);
        assert_eq!(
            bad.validate().expect_err("bad key"),
            SandboxPolicyError::BadEnvironmentKey("A=B".to_string())
        );
    }

    #[test]
    fn windows_environment_covers_the_variables_mxc_demands() {
        let root = workspace();
        let entries = required_windows_environment(Path::new("C:\\Windows"), &root);
        let names: Vec<&str> = entries.iter().map(|(key, _)| key.as_str()).collect();
        assert!(names.contains(&"SystemDrive"));
        assert!(names.contains(&"LOCALAPPDATA"));
        assert!(names.contains(&"COMSPEC"));
        let local_app_data = entries
            .iter()
            .find(|(key, _)| key == "LOCALAPPDATA")
            .map(|(_, value)| value.clone())
            .expect("LOCALAPPDATA");
        assert!(Path::new(&local_app_data).starts_with(&root));
        let modules = entries
            .iter()
            .find(|(key, _)| key == "PSModulePath")
            .map(|(_, value)| value.clone())
            .expect("PSModulePath");
        assert_eq!(
            modules,
            "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\Modules;C:\\Program Files\\WindowsPowerShell\\Modules",
            "the system's own module folders, never the machine's list"
        );
    }
}
