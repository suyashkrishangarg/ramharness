//! The dispatch pipeline.
//!
//! ```text
//! parse -> validate -> normalize -> classify -> policy
//!       -> [caller logs tool.started durably]
//!       -> execute -> reduce -> ToolResult
//! ```
//!
//! [`ToolDispatcher::prepare`] owns the first five stages. It returns a
//! [`ToolPlan`] whose paths are already canonical, checked against the sandbox
//! policy and free of protected paths. [`ToolDispatcher::execute`] takes only a
//! plan, so a caller cannot reach a process spawn without a plan it could have
//! logged first.

use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use ram_sandbox::CancelToken;
use ram_sandbox::CommandOutcome;
use ram_sandbox::CommandSpec;
use ram_sandbox::Denial;
use ram_sandbox::ExitOutcome;
use ram_sandbox::SandboxBackend;
use ram_sandbox::SandboxError;
use ram_sandbox::SandboxPolicy;
use ram_sandbox::explain_denial;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::args::ApplyPatchArgs;
use crate::args::EditArgs;
use crate::args::GlobArgs;
use crate::args::GrepArgs;
use crate::args::ListDirArgs;
use crate::args::ReadArgs;
use crate::args::ShellArgs;
use crate::edit::EditRequest;
use crate::error::ToolErrorCode;
use crate::error::ToolFailure;
use crate::error::ToolMetadata;
use crate::error::ToolResult;
use crate::glob::GlobRequest;
use crate::grep::GrepRequest;
use crate::list_dir::ListDirRequest;
use crate::patch::PatchOp;
use crate::patch::PatchPlan;
use crate::path::PathFailure;
use crate::path::ProtectedPaths;
use crate::path::Workspace;
use crate::read::ReadRequest;
use crate::reduce::cap_bytes;
use crate::shell::Shell;
use crate::shell::ShellInventory;
use crate::spec::Limits;
use crate::spec::ToolClass;
use crate::spec::tool_names;

/// One model tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

impl ToolCall {
    pub fn new(id: impl Into<String>, name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments,
        }
    }
}

/// What a call touches, for conflict detection in the scheduler.
///
/// Paths are the common case. The other variants exist because a shell, a port,
/// the git index or an unknown plugin resource cannot be reasoned about as a
/// file path; the scheduler serializes those instead of guessing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Resource {
    Path {
        path: PathBuf,
        access: ResourceAccess,
    },
    Shell {
        session: String,
        root: PathBuf,
        access: ResourceAccess,
    },
    Port {
        port: u16,
        access: ResourceAccess,
    },
    GitIndex {
        access: ResourceAccess,
    },
    Other {
        name: String,
        access: ResourceAccess,
    },
}

impl Resource {
    pub fn path(path: impl Into<PathBuf>, access: ResourceAccess) -> Self {
        Self::Path {
            path: path.into(),
            access,
        }
    }

    pub fn shell(
        session: impl Into<String>,
        root: impl Into<PathBuf>,
        access: ResourceAccess,
    ) -> Self {
        Self::Shell {
            session: session.into(),
            root: root.into(),
            access,
        }
    }

    pub fn port(port: u16, access: ResourceAccess) -> Self {
        Self::Port { port, access }
    }

    pub fn git_index(access: ResourceAccess) -> Self {
        Self::GitIndex { access }
    }

    pub fn other(name: impl Into<String>, access: ResourceAccess) -> Self {
        Self::Other {
            name: name.into(),
            access,
        }
    }

    pub fn access(&self) -> ResourceAccess {
        match self {
            Self::Path { access, .. }
            | Self::Shell { access, .. }
            | Self::Port { access, .. }
            | Self::GitIndex { access }
            | Self::Other { access, .. } => *access,
        }
    }

    pub fn path_ref(&self) -> Option<&Path> {
        match self {
            Self::Path { path, .. } => Some(path),
            Self::Shell { root, .. } => Some(root),
            Self::Port { .. } | Self::GitIndex { .. } | Self::Other { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceAccess {
    Read,
    Write,
    Execute,
}

impl ResourceAccess {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
        }
    }
}

/// A validated, normalized call ready to execute.
#[derive(Debug, Clone)]
pub struct ToolPlan {
    pub call_id: String,
    pub tool: String,
    pub class: ToolClass,
    pub resources: Vec<Resource>,
    pub action: ToolAction,
}

/// The normalized action behind a plan.
#[derive(Debug, Clone)]
pub enum ToolAction {
    Read(ReadRequest),
    Glob(GlobRequest),
    Grep(GrepRequest),
    ListDir(ListDirRequest),
    Edit(EditRequest),
    Write(crate::write::WriteRequest),
    Notebook(crate::notebook::NotebookRequest),
    ApplyPatch(PatchPlan),
    Shell(ShellRequest),
}

/// A shell command with exact argv inputs.
#[derive(Debug, Clone)]
pub struct ShellRequest {
    pub tool: String,
    pub shell: Shell,
    pub script: String,
    pub cwd: PathBuf,
    pub timeout: Duration,
    /// What a bash script leaves running stays, and the call with it: the
    /// caller watches the output for [`crate::shell::left_running`].
    pub stay: bool,
}

/// Owns the workspace, policy, backend and tool semantics.
pub struct ToolDispatcher {
    workspace: Workspace,
    protected: ProtectedPaths,
    policy: SandboxPolicy,
    backend: Arc<dyn SandboxBackend>,
    shells: ShellInventory,
    limits: Limits,
    standby: Arc<crate::standby::Standby>,
    /// Files this session read or changed, for `write`'s check.
    reads: Arc<crate::write::ReadLedger>,
    /// Full access: no sandbox and no path limits ([`Self::unconfined`]).
    open: bool,
    /// Where outputs too long to show are kept whole.
    kept: Option<Arc<crate::kept::KeptOutputs>>,
}

impl std::fmt::Debug for ToolDispatcher {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ToolDispatcher")
            .field("workspace", &self.workspace.root())
            .field("backend", &self.backend.name())
            .field("shells", &self.shells)
            .finish_non_exhaustive()
    }
}

impl ToolDispatcher {
    /// Builds a dispatcher. The policy must already describe this workspace.
    pub fn new(
        workspace: impl AsRef<Path>,
        policy: SandboxPolicy,
        backend: Arc<dyn SandboxBackend>,
    ) -> Result<Self, ToolFailure> {
        let workspace = Workspace::new(workspace)?;
        policy.validate().map_err(|error| {
            ToolFailure::new(
                ToolErrorCode::Backend,
                format!("sandbox policy is invalid: {error}"),
                "Fix the policy roots before starting the session.",
            )
        })?;
        let protected = ProtectedPaths::new(workspace.root());
        Ok(Self {
            workspace,
            protected,
            policy,
            backend,
            shells: ShellInventory::discover(),
            limits: Limits::default(),
            standby: Arc::new(crate::standby::Standby::new()),
            reads: Arc::new(crate::write::ReadLedger::default()),
            open: false,
            kept: None,
        })
    }

    /// Whether these are the tools of full access ([`Self::unconfined`]).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The same tools without limits, for full access: commands run as the
    /// user on the real computer, with their own environment and the
    /// network, and the file tools take any path. Files already read count
    /// as read. `bins` go first on the commands' PATH.
    pub fn unconfined(&self, bins: &[PathBuf]) -> Self {
        let root = self.workspace.root();
        let mut policy = SandboxPolicy::new(root).with_network(ram_sandbox::NetworkMode::Allow);
        policy.environment = crate::policy::host_environment();
        policy.allow_unconfined = true;
        Self {
            workspace: self.workspace.clone().opened(),
            protected: ProtectedPaths::new(root).lifted(),
            policy: crate::policy::with_path_dirs(policy, bins),
            backend: Arc::new(ram_sandbox::LocalBackend::new()),
            shells: self.shells.clone(),
            limits: self.limits.clone(),
            standby: Arc::new(crate::standby::Standby::new()),
            reads: self.reads.clone(),
            open: true,
            kept: self.kept.clone(),
        }
    }

    /// A copy with more folders added (`/add-dir` during a session). The
    /// sandbox backend, standby shells and read ledger are shared.
    pub fn with_more_dirs(&self, dirs: &[PathBuf]) -> Result<Self, ToolFailure> {
        Self {
            workspace: self.workspace.clone(),
            protected: self.protected.clone(),
            policy: self.policy.clone(),
            backend: self.backend.clone(),
            shells: self.shells.clone(),
            limits: self.limits.clone(),
            standby: self.standby.clone(),
            reads: self.reads.clone(),
            open: self.open,
            kept: self.kept.clone(),
        }
        .with_added_dirs(dirs)
    }

    /// Adds folders to the workspace (`--add-dir`): the file tools may use
    /// them, sandboxed commands may write them, and their git internals,
    /// `.env` and startup files are protected as the workspace's are.
    pub fn with_added_dirs(mut self, dirs: &[PathBuf]) -> Result<Self, ToolFailure> {
        self.workspace = self.workspace.with_added(dirs)?;
        if self.open {
            return Ok(self);
        }
        let added = self.workspace.added().to_vec();
        self.protected = ProtectedPaths::new(self.workspace.root()).with_added(&added);
        for dir in &added {
            self.policy = crate::policy::with_added_root(self.policy.clone(), dir);
        }
        self.policy.validate().map_err(|error| {
            ToolFailure::new(
                ToolErrorCode::Backend,
                format!("sandbox policy is invalid: {error}"),
                "Check the added folders, then retry.",
            )
        })?;
        Ok(self)
    }

    /// Keeps outputs too long to show in `kept`, whose folder the policy may
    /// let commands read. Without this they are only cut.
    pub fn with_kept_outputs(mut self, kept: crate::kept::KeptOutputs) -> Self {
        self.kept = Some(Arc::new(kept));
        self
    }

    /// Writes an output that is about to be cut to a file.
    pub fn keep_output(&self, text: &str) -> Option<PathBuf> {
        self.kept.as_ref()?.keep(text)
    }

    /// Where a copy of a file called `name` may be kept for the commands.
    pub fn new_kept_path(&self, name: &str) -> Option<PathBuf> {
        self.kept.as_ref()?.new_path(name)
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn policy(&self) -> &SandboxPolicy {
        &self.policy
    }

    /// Name of the sandbox backend commands run under, such as `mxc` or `local`.
    pub fn backend_name(&self) -> &str {
        self.backend.name()
    }

    pub fn shells(&self) -> &ShellInventory {
        &self.shells
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Stages 1-5: parse, validate, normalize, classify and policy.
    pub fn prepare(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let known = tool_names();
        match call.name.as_str() {
            "read" => self.prepare_read(call),
            "glob" => self.prepare_glob(call),
            "grep" => self.prepare_grep(call),
            "list_dir" => self.prepare_list_dir(call),
            "edit" => self.prepare_edit(call),
            "write" => self.prepare_write(call),
            "notebook_edit" => self.prepare_notebook(call),
            "apply_patch" => self.prepare_apply_patch(call),
            "bash" | "pwsh" => self.prepare_shell(call),
            other => Err(ToolFailure::unknown_tool(other, &known)),
        }
    }

    fn prepare_read(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: ReadArgs = parse_args(call, "path, offset, limit")?;
        let offset = args.offset.unwrap_or(1);
        if offset == 0 {
            return Err(ToolFailure::invalid(
                "offset is 1-based and must be at least 1",
                "Pass offset=1 for the first line, or omit it.",
            ));
        }
        let limit = args.limit.unwrap_or(self.limits.max_read_lines);
        if limit == 0 || limit > crate::read::MAX_LINES {
            return Err(ToolFailure::invalid(
                format!("limit must be between 1 and 5000, got {limit}"),
                "Use a limit between 1 and 5000, or omit it for the default 2000.",
            ));
        }
        let path = self.resolve(&args.path, ResourceAccess::Read)?;
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::ReadOnly,
            resources: vec![Resource::path(path.clone(), ResourceAccess::Read)],
            action: ToolAction::Read(ReadRequest {
                path,
                offset,
                limit,
                outline: args.offset.is_none() && args.limit.is_none(),
            }),
        })
    }

    fn prepare_glob(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: GlobArgs = parse_args(call, "pattern, path")?;
        if args.pattern.trim().is_empty() {
            return Err(ToolFailure::invalid(
                "pattern is empty",
                "Pass a glob such as `**/*.rs`.",
            ));
        }
        let base = match &args.path {
            Some(path) => self.resolve(path, ResourceAccess::Read)?,
            None => self.workspace.root().to_path_buf(),
        };
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::ReadOnly,
            resources: vec![Resource::path(base.clone(), ResourceAccess::Read)],
            action: ToolAction::Glob(GlobRequest {
                pattern: args.pattern,
                base,
                protected: self.protected.clone(),
            }),
        })
    }

    fn prepare_grep(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: GrepArgs = parse_args(
            call,
            "pattern, path, include, case_sensitive, fixed_strings, files_only, max_matches",
        )?;
        if args.pattern.is_empty() {
            return Err(ToolFailure::invalid(
                "pattern is empty",
                "Pass a regular expression, or fixed_strings=true with a literal string.",
            ));
        }
        let max_matches = args.max_matches.unwrap_or(self.limits.max_grep_matches);
        if max_matches == 0 || max_matches > 2000 {
            return Err(ToolFailure::invalid(
                format!("max_matches must be between 1 and 2000, got {max_matches}"),
                "Use a smaller bound, or omit max_matches for the default 200.",
            ));
        }
        let base = match &args.path {
            Some(path) => self.resolve(path, ResourceAccess::Read)?,
            None => self.workspace.root().to_path_buf(),
        };
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::ReadOnly,
            resources: vec![Resource::path(base.clone(), ResourceAccess::Read)],
            action: ToolAction::Grep(GrepRequest {
                pattern: args.pattern,
                base,
                include: args.include,
                case_sensitive: args.case_sensitive.unwrap_or(true),
                fixed_strings: args.fixed_strings.unwrap_or(false),
                files_only: args.files_only.unwrap_or(false),
                max_matches,
                protected: self.protected.clone(),
            }),
        })
    }

    fn prepare_list_dir(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: ListDirArgs = parse_args(call, "path, depth")?;
        let depth = args.depth.unwrap_or(1);
        if !(1..=4).contains(&depth) {
            return Err(ToolFailure::invalid(
                format!("depth must be between 1 and 4, got {depth}"),
                "Use depth=1 for one level, or up to depth=4.",
            ));
        }
        let base = match &args.path {
            Some(path) => self.resolve(path, ResourceAccess::Read)?,
            None => self.workspace.root().to_path_buf(),
        };
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::ReadOnly,
            resources: vec![Resource::path(base.clone(), ResourceAccess::Read)],
            action: ToolAction::ListDir(ListDirRequest {
                base,
                depth,
                protected: self.protected.clone(),
            }),
        })
    }

    fn prepare_edit(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: EditArgs = parse_args(call, "path, old_string, new_string, replace_all")?;
        if args.old_string == args.new_string {
            return Err(crate::edit::same_text());
        }
        let path = self.resolve(&args.path, ResourceAccess::Write)?;
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::Write,
            resources: vec![Resource::path(path.clone(), ResourceAccess::Write)],
            action: ToolAction::Edit(EditRequest {
                path,
                old_string: args.old_string,
                new_string: args.new_string,
                replace_all: args.replace_all.unwrap_or(false),
            }),
        })
    }

    fn prepare_write(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: crate::args::WriteArgs = parse_args(call, "path, content")?;
        let path = self.resolve(&args.path, ResourceAccess::Write)?;
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::Write,
            resources: vec![Resource::path(path.clone(), ResourceAccess::Write)],
            action: ToolAction::Write(crate::write::WriteRequest {
                path,
                content: args.content,
            }),
        })
    }

    fn prepare_notebook(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: crate::args::NotebookEditArgs = parse_args(
            call,
            "notebook_path, cell_id, new_source, cell_type, edit_mode",
        )?;
        let mode = match args.edit_mode.as_deref().unwrap_or("replace") {
            "replace" => crate::notebook::EditMode::Replace,
            "insert" => crate::notebook::EditMode::Insert,
            "delete" => crate::notebook::EditMode::Delete,
            other => {
                return Err(ToolFailure::invalid(
                    format!("unknown edit_mode {other:?}"),
                    "Use replace, insert or delete.",
                ));
            }
        };
        if let Some(kind) = args.cell_type.as_deref()
            && !matches!(kind, "code" | "markdown" | "raw")
        {
            return Err(ToolFailure::invalid(
                format!("unknown cell_type {kind:?}"),
                "Use code, markdown or raw.",
            ));
        }
        let path = self.resolve(&args.notebook_path, ResourceAccess::Write)?;
        if !crate::notebook::is_notebook(&path) {
            return Err(ToolFailure::invalid(
                "notebook_edit changes .ipynb files",
                "Use edit or write for other files.",
            ));
        }
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::Write,
            resources: vec![Resource::path(path.clone(), ResourceAccess::Write)],
            action: ToolAction::Notebook(crate::notebook::NotebookRequest {
                path,
                cell: args.cell_id,
                source: args.new_source,
                cell_type: args.cell_type,
                mode,
            }),
        })
    }

    fn prepare_apply_patch(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: ApplyPatchArgs = parse_args(call, "patch")?;
        if args.patch.trim().is_empty() {
            return Err(ToolFailure::invalid(
                "patch is empty",
                "Pass a patch beginning with `*** Begin Patch` and ending with `*** End Patch`.",
            ));
        }
        let parsed = crate::patch::parse(&args.patch)?;
        let mut operations = Vec::with_capacity(parsed.operations.len());
        let mut resources = Vec::new();
        let mut seen = BTreeSet::new();
        for operation in parsed.operations {
            match operation {
                crate::patch::ParsedOp::Add { path, contents } => {
                    let path = self.resolve_patch_path(&path, &mut seen)?;
                    resources.push(Resource::path(path.clone(), ResourceAccess::Write));
                    operations.push(PatchOp::Add { path, contents });
                }
                crate::patch::ParsedOp::Delete { path } => {
                    let resolved = self.resolve_patch_path(&path, &mut seen)?;
                    self.reject_symlink_source(&path, "delete")?;
                    resources.push(Resource::path(resolved.clone(), ResourceAccess::Write));
                    operations.push(PatchOp::Delete { path: resolved });
                }
                crate::patch::ParsedOp::Update {
                    path,
                    move_to,
                    hunks,
                } => {
                    let resolved = self.resolve_patch_path(&path, &mut seen)?;
                    if move_to.is_some() {
                        self.reject_symlink_source(&path, "move")?;
                    }
                    resources.push(Resource::path(resolved.clone(), ResourceAccess::Write));
                    let move_to = match move_to {
                        Some(target) => {
                            let target = self.resolve_patch_path(&target, &mut seen)?;
                            resources.push(Resource::path(target.clone(), ResourceAccess::Write));
                            Some(target)
                        }
                        None => None,
                    };
                    operations.push(PatchOp::Update {
                        path: resolved,
                        move_to,
                        hunks,
                    });
                }
            }
        }
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::Write,
            resources,
            action: ToolAction::ApplyPatch(PatchPlan { operations }),
        })
    }

    /// Resolves one patch path and rejects two sections that normalize to the
    /// same file. The parser only catches identical spellings.
    /// A path as results name it: relative inside the workspace. The model
    /// writes paths the way it reads them, and a long one costs at each step.
    fn shown(&self, path: &Path) -> String {
        crate::glob::relative_path(path, self.workspace.root())
    }

    fn resolve_patch_path(
        &self,
        raw: &str,
        seen: &mut BTreeSet<PathBuf>,
    ) -> Result<PathBuf, ToolFailure> {
        let path = self.resolve(raw, ResourceAccess::Write)?;
        if !seen.insert(path.clone()) {
            return Err(ToolFailure::new(
                ToolErrorCode::PatchFailed,
                format!(
                    "the patch touches {} more than once after path normalization",
                    path.display()
                ),
                "Combine the changes for one path into a single section.",
            ));
        }
        Ok(path)
    }

    /// Refuses to delete or move a symlink. The resolved path is the link's
    /// target, so acting on it would remove or relocate the wrong file.
    fn reject_symlink_source(&self, raw: &str, verb: &str) -> Result<(), ToolFailure> {
        let path = self
            .workspace
            .resolve_no_follow(raw)
            .map_err(PathFailure::into_tool_failure)?;
        if std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            return Err(ToolFailure::new(
                ToolErrorCode::Unsupported,
                format!(
                    "refusing to {verb} {} because it is a symlink",
                    path.display()
                ),
                "Edit the link target directly, or remove the link with a shell tool.",
            ));
        }
        Ok(())
    }

    fn prepare_shell(&self, call: &ToolCall) -> Result<ToolPlan, ToolFailure> {
        let args: ShellArgs = parse_args(call, "command, timeout_ms, cwd, description")?;
        if args.command.trim().is_empty() {
            return Err(ToolFailure::invalid(
                "command is empty",
                "Pass the script to run, such as `cargo test`.",
            ));
        }
        let shell = self.shells.shell_for(&call.name).ok_or_else(|| {
            ToolFailure::new(
                ToolErrorCode::Backend,
                format!("no `{}` shell was found on this host", call.name),
                if call.name == "bash" {
                    "Install Git for Windows (Git Bash) or set RAMHARNESS_BASH to a bash.exe path."
                } else {
                    "Install PowerShell 7 or set RAMHARNESS_PWSH to a pwsh.exe path."
                },
            )
        })?;
        let timeout_ms = args
            .timeout_ms
            .unwrap_or(self.limits.default_shell_timeout_ms)
            // More than the most is no mistake worth a step: a command that needs longer goes on
            // in the background.
            .min(self.limits.max_shell_timeout_ms);
        if timeout_ms == 0 {
            return Err(ToolFailure::invalid(
                "timeout_ms must be at least 1, got 0",
                "Leave it out for two minutes, or give milliseconds.",
            ));
        }
        let cwd = match &args.cwd {
            Some(path) => self.resolve(path, ResourceAccess::Execute)?,
            None => self.workspace.root().to_path_buf(),
        };
        // A missing folder must fail here: a sandbox backend given one ran
        // the command in C:\Windows\system32 instead (Harness Lab, 2026-12-17).
        if !cwd.is_dir() {
            return Err(crate::list_dir::missing_base(&cwd, &self.workspace));
        }
        // A command that only reads claims a read of its folder, so the
        // scheduler can overlap it with other reads; policy still sees a
        // command (ToolClass::Exec).
        let resource = if crate::readonly::is_read_only_command(&args.command, shell.kind) {
            Resource::path(cwd.clone(), ResourceAccess::Read)
        } else {
            Resource::shell("workspace", cwd.clone(), ResourceAccess::Execute)
        };
        let mut args = args;
        if cfg!(windows)
            && shell.kind == crate::shell::ShellKind::PowerShell
            && let Some(command) =
                crate::bashisms::rewrite(&args.command, shell.is_windows_powershell())
        {
            args.command = command;
        }
        let script = match shell.is_windows_powershell() {
            true => {
                // Both outputs are captured anyway, and Windows PowerShell
                // wraps every line it moves in an error report.
                let command = args.command.trim_end();
                let command = command.strip_suffix("2>&1").unwrap_or(command);
                crate::chain::and_chains(command).unwrap_or_else(|| command.to_string())
            }
            false => args.command,
        };
        Ok(ToolPlan {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            class: ToolClass::Exec,
            resources: vec![resource],
            action: ToolAction::Shell(ShellRequest {
                tool: call.name.clone(),
                shell: shell.clone(),
                script,
                cwd,
                timeout: Duration::from_millis(timeout_ms),
                stay: false,
            }),
        })
    }

    fn resolve(&self, raw: &str, access: ResourceAccess) -> Result<PathBuf, ToolFailure> {
        // The session's own long outputs, whose paths it was given.
        if access == ResourceAccess::Read
            && let Some(kept) = &self.kept
            && Path::new(raw).is_absolute()
            && kept.holds(Path::new(raw))
        {
            return Ok(crate::path::canonicalize_best_effort(Path::new(raw)));
        }
        match self.workspace.resolve(raw) {
            Ok(path) => {
                if self.protected.is_protected(&path) {
                    // Explained here, not from the sandbox policy: `.git/config`
                    // is read-only to the shell (git needs it) but still off
                    // limits to the file tools.
                    let workspace = self.workspace.root().display();
                    return Err(ToolFailure::denied(ram_sandbox::DenialExplanation {
                        message: format!(
                            "{} access to {} was denied: the path is protected by engine policy.",
                            access_name(access),
                            path.display()
                        ),
                        remedy: format!(
                            "Choose a different path. Protected paths (git internals, environment files, secrets) are never readable or writable by the file tools. Work inside {workspace} instead."
                        ),
                    }));
                }
                let allowed = self.open
                    || match access {
                        ResourceAccess::Read => self.policy.allows_read(&path),
                        ResourceAccess::Write | ResourceAccess::Execute => {
                            self.policy.allows_write(&path)
                        }
                    };
                if !allowed {
                    return Err(self.denied(
                        &path,
                        access,
                        "the path is outside the sandbox roots",
                    ));
                }
                Ok(path)
            }
            Err(PathFailure {
                outside: true,
                path,
                ..
            }) => {
                if let Some(ours) = self.workspace.counterpart(&path)
                    && !self
                        .protected
                        .is_protected(&self.workspace.root().join(&ours))
                {
                    return Err(ToolFailure::invalid(
                        format!("{} is not in the project folder.", path.display()),
                        format!(
                            "Use `{ours}`. Paths are relative to the project folder, {}.",
                            self.workspace.root().display()
                        ),
                    ));
                }
                let denial = Denial::new(
                    Some(path.display().to_string()),
                    access_name(access),
                    "the path is outside the workspace",
                );
                Err(ToolFailure::denied(explain_denial(&denial, &self.policy)))
            }
            Err(failure) => Err(failure.into_tool_failure()),
        }
    }

    fn denied(&self, path: &Path, access: ResourceAccess, reason: &str) -> ToolFailure {
        let denial = Denial::new(
            Some(path.display().to_string()),
            access_name(access),
            reason.to_string(),
        );
        ToolFailure::denied(explain_denial(&denial, &self.policy))
    }

    /// Stage 6-10: execute and reduce. Accepts only a prepared plan.
    pub fn execute(&self, plan: ToolPlan) -> ToolResult {
        self.execute_with(plan, None)
    }

    /// Executes a prepared plan, stopping it when `cancel` is set.
    ///
    /// File tools are short and check the token before they touch anything; a
    /// shell call hands the token to the backend, which kills the process tree
    /// when it can. A backend that cannot interrupt a blocking call records the
    /// real outcome instead of pretending the call was cancelled.
    pub fn execute_cancellable(&self, plan: ToolPlan, cancel: &CancelToken) -> ToolResult {
        if cancel.is_cancelled() {
            return ToolResult::cancelled(plan.call_id, plan.tool);
        }
        self.execute_with(plan, Some(cancel))
    }

    fn execute_with(&self, plan: ToolPlan, cancel: Option<&CancelToken>) -> ToolResult {
        let started = Instant::now();
        // Whether the files about to change parse, to tell when they no longer do.
        let parsed = match &plan.action {
            ToolAction::Edit(_) | ToolAction::Write(_) | ToolAction::ApplyPatch(_) => {
                Some(crate::syntax::Before::of(plan.resources.iter().filter_map(
                    |resource| match resource {
                        Resource::Path { path, .. } => Some(path.clone()),
                        _ => None,
                    },
                )))
            }
            _ => None,
        };
        // Files a successful read or change leaves as the session saw them.
        let seen: Vec<PathBuf> = match &plan.action {
            ToolAction::Read(_) | ToolAction::Edit(_) | ToolAction::ApplyPatch(_) => plan
                .resources
                .iter()
                .filter_map(|resource| match resource {
                    Resource::Path { path, .. } => Some(path.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let result = match plan.action {
            ToolAction::Read(request) => crate::read::read(&request, &self.limits)
                .map(|(output, truncated)| {
                    let path = request.path.display().to_string();
                    let output = match output.strip_prefix(&path) {
                        Some(rest) => format!("{}{rest}", self.shown(&request.path)),
                        None => output,
                    };
                    (output, truncated, None, None)
                })
                .map_err(|mut failure| {
                    if failure.code == ToolErrorCode::NotFound
                        && let Some(near) = crate::list_dir::near(&request.path, &self.workspace)
                    {
                        failure.remedy = format!("Did you mean {near}? {}", failure.remedy);
                    }
                    failure
                }),
            ToolAction::Notebook(request) => crate::notebook::edit(&request, &self.reads)
                .map(|report| (report, false, None, None)),
            ToolAction::Write(request) if crate::write::holds(&request) => {
                self.reads.record(&request.path);
                Ok((
                    format!(
                        "unchanged: {} already held exactly this text, so nothing was written. If it should hold something else, what you send has to differ; text with many backslashes or quotes is easier to write with a short script.\n",
                        self.shown(&request.path)
                    ),
                    false,
                    None,
                    None,
                ))
            }
            ToolAction::Write(request) => {
                crate::write::write(&request, &self.reads).map(|(created, bytes)| {
                    (
                        format!(
                            "{} {} ({bytes} bytes{}), exactly as you sent it\n",
                            if created { "created" } else { "wrote" },
                            self.shown(&request.path),
                            words_in(&request.path)
                        ),
                        false,
                        None,
                        None,
                    )
                })
            }
            ToolAction::Glob(request) => crate::glob::glob(&request, &self.workspace, &self.limits)
                .map(|(output, truncated)| (output, truncated, None, None)),
            ToolAction::Grep(request) => crate::grep::grep(&request, &self.workspace, &self.limits)
                .map(|(output, truncated)| (output, truncated, None, None)),
            ToolAction::ListDir(request) => {
                crate::list_dir::list_dir(&request, &self.workspace, &self.limits)
                    .map(|(output, truncated)| (output, truncated, None, None))
            }
            ToolAction::Edit(request) => crate::edit::edit(&request, self.limits.max_file_bytes)
                .map(|outcome| {
                    (
                        if outcome.created {
                            format!(
                                "created {} ({} bytes{})\n",
                                self.shown(&request.path),
                                outcome.bytes_written,
                                words_in(&request.path)
                            )
                        } else {
                            format!(
                                "edited {}{}: {} replacement(s) using {} match; first match at line {}\n{}",
                                self.shown(&request.path),
                                words_in(&request.path),
                                outcome.replacements,
                                outcome.strategy.as_str(),
                                outcome.first_line,
                                outcome.now
                            )
                        },
                        false,
                        None,
                        None,
                    )
                }),
            ToolAction::ApplyPatch(plan) => crate::patch::apply(&plan, self.limits.max_file_bytes)
                .map(|outcome| {
                    let mut output =
                        format!("applied patch: {} change(s)\n", outcome.changed.len());
                    for change in &outcome.changed {
                        output.push_str(change);
                        output.push('\n');
                    }
                    (output, false, None, None)
                }),
            ToolAction::Shell(request) => self.execute_shell(&request, cancel),
        };

        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if result.is_ok() {
            for path in &seen {
                self.reads.record(path);
            }
        }
        match result {
            Ok((mut output, truncated, metadata, failure)) => {
                let (reduced, cut) = cap_bytes(&output, self.limits.max_output_bytes);
                output = reduced;
                if let Some(parsed) = parsed {
                    output.push_str(&parsed.news());
                }
                let mut metadata = metadata.unwrap_or_default();
                metadata.duration_ms = Some(duration_ms);
                metadata.truncated = metadata.truncated || truncated || cut;
                if let Some(failure) = failure {
                    ToolResult::failed_with_output(
                        plan.call_id,
                        plan.tool,
                        output,
                        failure,
                        metadata,
                    )
                } else {
                    ToolResult::success(plan.call_id, plan.tool, output, metadata)
                }
            }
            Err(failure) => ToolResult::failed(
                plan.call_id,
                plan.tool,
                failure,
                ToolMetadata {
                    duration_ms: Some(duration_ms),
                    ..ToolMetadata::default()
                },
            ),
        }
    }

    /// Convenience for tests and one-shot callers; the actor uses the split.
    pub fn run(&self, call: &ToolCall) -> ToolResult {
        match self.prepare(call) {
            Ok(plan) => self.execute(plan),
            Err(failure) => ToolResult::failed(
                call.id.clone(),
                call.name.clone(),
                failure,
                ToolMetadata::default(),
            ),
        }
    }

    fn execute_shell(
        &self,
        request: &ShellRequest,
        cancel: Option<&CancelToken>,
    ) -> Result<(String, bool, Option<ToolMetadata>, Option<ToolFailure>), ToolFailure> {
        let open = cancel.filter(|token| token.wants_input());
        let outcome = match match open {
            Some(token) => self.execute_with_input(request, token)?,
            None => self.execute_via_stdin(request, cancel)?,
        } {
            Some(outcome) => outcome,
            None => {
                let (spec, policy) = self.shell_spec(request)?;
                match cancel {
                    Some(token) => self.backend.execute_cancellable(&spec, &policy, token),
                    None => self.backend.execute(&spec, &policy),
                }
                .map_err(backend_failure)?
            }
        };
        let mut outcome = outcome;
        let mut stopped = request.shell.kind == crate::shell::ShellKind::PowerShell
            && crate::shell::starts_a_process(&request.script)
            && !request.stay;
        if let Some((output, _)) = crate::shell::left_running(&outcome.stdout_lossy()) {
            outcome.stdout = output.into_bytes();
            stopped = !request.stay;
        }
        let mut result = self.shell_answer(request, &outcome, cancel);
        if stopped {
            result.0.push_str(STOPPED_WITH_IT);
        }
        Ok(result)
    }

    fn shell_answer(
        &self,
        request: &ShellRequest,
        outcome: &CommandOutcome,
        cancel: Option<&CancelToken>,
    ) -> (String, bool, Option<ToolMetadata>, Option<ToolFailure>) {
        shell_result(
            &request.tool,
            &request.script,
            outcome,
            &self.limits,
            &self.policy,
            cancel,
            |text| self.keep_output(text),
        )
    }

    /// The answer of a bash call whose script has ended while programs it
    /// started go on. `None` while `printed` does not say so.
    pub fn script_ended(
        &self,
        request: &ShellRequest,
        printed: &str,
        duration: Duration,
    ) -> Option<(String, bool)> {
        let (output, left) = crate::shell::left_running(printed)?;
        let outcome = CommandOutcome {
            outcome: ExitOutcome::Exited(left.code),
            stdout: output.into_bytes(),
            stderr: Vec::new(),
            duration,
            denials: Vec::new(),
            warnings: Vec::new(),
            backend: self.backend.name().to_string(),
        };
        let mut text = self.shell_answer(request, &outcome, None).0;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!(
            "[ramharness] What this command started goes on (PID {}).",
            left.pids
        ));
        if cfg!(target_os = "linux") && outcome.backend != "local" {
            text.push_str(
                " In this sandbox each command has a network of its own, so later commands cannot \
                 reach its ports: use it in the command that starts it. The user's browser can \
                 open them, under the same http://localhost address.",
            );
        }
        Some((text, left.code == 0))
    }

    /// The process of a shell call, and the policy with what it needs.
    fn shell_spec(
        &self,
        request: &ShellRequest,
    ) -> Result<(CommandSpec, std::borrow::Cow<'_, SandboxPolicy>), ToolFailure> {
        if request.shell.kind != crate::shell::ShellKind::Bash {
            let spec = request
                .shell
                .command(&request.script, &request.cwd, request.timeout)?;
            return Ok((spec, std::borrow::Cow::Borrowed(&self.policy)));
        }
        let (argv, variables) = request.shell.attended(&request.script, request.stay);
        let invalid = |error: &dyn std::fmt::Display| {
            ToolFailure::invalid(
                format!("could not build a command: {error}"),
                "Check the command and timeout, then retry.",
            )
        };
        if request.script.contains('\0') {
            return Err(invalid(&"it contains a NUL byte"));
        }
        let spec = CommandSpec::new(argv, &request.cwd, request.timeout)
            .map_err(|error| invalid(&error))?;
        let policy = self.policy.clone().with_environment(variables);
        Ok((spec, std::borrow::Cow::Owned(policy)))
    }
}

/// Said when a command left programs running and they could not stay.
const STOPPED_WITH_IT: &str = "\n[ramharness] Programs this command left running were stopped when it ended. \
     To keep one, such as a server, start it in a call of its own with run_in_background: true.\n";

/// Extra time a shell started for one call may live past the call's own
/// timeout, which counts from the send: the sandbox's backstop.
const START_MARGIN: Duration = Duration::from_secs(30);

impl ToolDispatcher {
    /// Starts the ready `tool` shell now, if it reads its script from stdin
    /// and none is ready, so a turn's first call does not wait for it.
    pub fn warm_up(&self, tool: &str) {
        let Some(shell) = self.shells.shell_for(tool) else {
            return;
        };
        let Some(argv) = shell.stdin_argv() else {
            return;
        };
        self.refill_standby(argv, shell.program.clone());
    }

    fn refill_standby(&self, argv: Vec<String>, program: PathBuf) {
        if !self.standby.enabled() {
            return;
        }
        let timeout =
            crate::standby::IDLE + Duration::from_millis(self.limits.max_shell_timeout_ms);
        if let Ok(spec) = CommandSpec::new(argv, self.workspace.root(), timeout) {
            self.standby.refill(
                Arc::clone(&self.backend),
                self.policy.clone(),
                spec,
                program,
            );
        }
    }

    /// Runs a command whose input stays open, so that it can be answered
    /// while it runs. `None` when the backend cannot.
    fn execute_with_input(
        &self,
        request: &ShellRequest,
        token: &CancelToken,
    ) -> Result<Option<CommandOutcome>, ToolFailure> {
        let (spec, policy) = self.shell_spec(request)?;
        let Some(started) = self.backend.prestart(&spec, &policy) else {
            token.open_input(None);
            return Ok(None);
        };
        let mut process = started.map_err(backend_failure)?;
        token.open_input(process.take_input());
        let outcome = process.wait(request.timeout, token);
        token.open_input(None);
        outcome.map(Some).map_err(backend_failure)
    }

    /// Runs a shell that reads its script from stdin (see [`crate::standby`]).
    /// `None` when the shell or the backend cannot, and the call takes the
    /// argv path.
    fn execute_via_stdin(
        &self,
        request: &ShellRequest,
        cancel: Option<&CancelToken>,
    ) -> Result<Option<CommandOutcome>, ToolFailure> {
        let Some(argv) = request.shell.stdin_argv() else {
            return Ok(None);
        };
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Ok(Some(CommandOutcome::cancelled(self.backend.name())));
        }
        let root = self.workspace.root();
        let start = |cwd: &Path, timeout: Duration| {
            let spec = CommandSpec::new(argv.clone(), cwd, timeout).map_err(|error| {
                ToolFailure::invalid(
                    format!("could not build a command: {error}"),
                    "Check the command and timeout, then retry.",
                )
            })?;
            Ok::<_, ToolFailure>(self.backend.prestart(&spec, &self.policy))
        };
        // A ready shell is stopped after the longest time a call may take.
        let warm = if request.cwd == root && self.standby.enabled() && !request.stay {
            self.standby.take(&request.shell.program)
        } else {
            None
        };
        let from_standby = warm.is_some();
        let mut process = match warm {
            Some(process) => process,
            None => match start(&request.cwd, request.timeout + START_MARGIN)? {
                Some(started) => started.map_err(backend_failure)?,
                None => return Ok(None),
            },
        };
        let script = if request.stay {
            format!("{}{}", crate::shell::POWERSHELL_STAYS, request.script)
        } else {
            request.script.clone()
        };
        if let Err(error) = process.send(script.as_bytes()) {
            // A ready shell can die while it waits (its sandbox timeout, a
            // killed process). It received no complete script, so start a
            // fresh one; a fresh one failing is a real error.
            if !from_standby {
                return Err(backend_failure(SandboxError::Io(error)));
            }
            process = match start(&request.cwd, request.timeout + START_MARGIN)? {
                Some(started) => started.map_err(backend_failure)?,
                None => return Ok(None),
            };
            process
                .send(script.as_bytes())
                .map_err(|error| backend_failure(SandboxError::Io(error)))?;
        }
        let token = cancel.cloned().unwrap_or_default();
        let outcome = process
            .wait(request.timeout, &token)
            .map_err(backend_failure)?;
        self.refill_standby(argv, request.shell.program.clone());
        Ok(Some(outcome))
    }
}

/// The length of a text for people, as `, 145 words`. A person asks for "at
/// most 150 words", and the model took a step to count them.
fn words_in(path: &Path) -> String {
    let prose = path.extension().is_some_and(|ending| {
        ["md", "txt", "rst", "tex"]
            .iter()
            .any(|text| ending.eq_ignore_ascii_case(text))
    });
    match std::fs::read_to_string(path) {
        Ok(text) if prose => format!(", {} words", text.split_whitespace().count()),
        _ => String::new(),
    }
}

/// What went wrong, without the frame Windows PowerShell draws around it: the
/// command again, a wavy line and two lines of its own names. With `2>&1` it
/// frames even the first line a program writes to stderr, so a progress
/// message looks like a failure; of that one only the program's words stay.
fn plain_errors(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut at = 0;
    while at < lines.len() {
        // `At line:1 char:1`, or the path of a script with the same ending.
        let place = lines[at].starts_with("At ") && lines[at].contains(" char:");
        // The names wrap when the window is narrow.
        let end = lines[at..]
            .iter()
            .take(12)
            .position(|line| line.trim_start().starts_with("+ FullyQualifiedErrorId"));
        let (true, Some(end)) = (place, end) else {
            kept.push(lines[at]);
            at += 1;
            continue;
        };
        let frame = &lines[at..=at + end];
        if frame[end].contains("NativeCommandError") {
            // `python : its words` were only its words.
            if let Some(first) = kept.last_mut()
                && let Some((program, words)) = first.split_once(" : ")
                && frame.iter().any(|line| line.contains(program))
            {
                *first = words;
            }
        } else {
            kept.push(lines[at]);
            kept.extend(
                frame
                    .iter()
                    .skip(1)
                    .take_while(|line| !line.trim_start().starts_with("+ CategoryInfo"))
                    .filter(|line| !line.trim_start_matches(['+', ' ']).starts_with('~')),
            );
        }
        at += end + 1;
        if lines.get(at).is_some_and(|line| line.trim().is_empty()) {
            at += 1;
        }
    }
    let mut text = kept.join("\n");
    if stderr.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Without this a model took the computer for offline, tried eight ways around
/// it, and told the user so.
const NETWORK_IS_OFF: &str = "[ramharness] The sandbox of this session keeps commands off the internet; the computer \
     itself may be online. Nothing can be downloaded or installed, so do not look for a way around it. Do what \
     works without it, and tell the user what they can turn on for the rest: `--allow-network` in the terminal, \
     Settings > Permissions > Internet in the app.\n";

/// Whether a program says it could not look up or reach a host.
fn missed_the_network(output: &str) -> bool {
    let output = output.to_ascii_lowercase();
    [
        "temporary failure resolving",
        "temporary failure in name resolution",
        "could not resolve host",
        "couldn't resolve host",
        "name or service not known",
        "nodename nor servname",
        "remote name could not be resolved",
        "no such host is known",
        "getaddrinfo failed",
        "getaddrinfo enotfound",
        "getaddrinfo eai_again",
        "network is unreachable",
        "dns error:",
        "failed to lookup address",
        "winerror 10013",
    ]
    .iter()
    .any(|said| output.contains(said))
}

/// Whether the script's last program is a search, which ends with 1 when it
/// found nothing: an answer, not a failure.
fn ends_with_a_search(script: &str) -> bool {
    let (mut last, mut part) = (String::new(), String::new());
    let mut quote = None;
    let mut chars = script.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            // The end of `2>&1`.
            (None, '&') if part.ends_with('>') => {}
            (None, '|' | ';' | '&' | '\n') => {
                if !part.trim().is_empty() {
                    last = std::mem::take(&mut part);
                }
                part.clear();
                continue;
            }
            (None | Some('"'), '\\') => {
                chars.next();
            }
            (None, '\'' | '"') => quote = Some(c),
            (Some(open), _) if c == open => quote = None,
            _ => {}
        }
        part.push(c);
    }
    if !part.trim().is_empty() {
        last = part;
    }
    let mut words = last
        .split_whitespace()
        .skip_while(|word| word.contains('=') && !word.starts_with('-'));
    let program = words.next().unwrap_or_default();
    let program = program.rsplit(['/', '\\']).next().unwrap_or_default();
    match program.trim_end_matches(".exe") {
        "grep" | "egrep" | "fgrep" | "zgrep" | "rg" | "ag" | "pgrep" => true,
        "git" => words.next() == Some("grep"),
        _ => false,
    }
}

fn shell_result(
    tool: &str,
    script: &str,
    outcome: &CommandOutcome,
    limits: &Limits,
    policy: &SandboxPolicy,
    cancel: Option<&CancelToken>,
    keep: impl FnOnce(&str) -> Option<PathBuf>,
) -> (String, bool, Option<ToolMetadata>, Option<ToolFailure>) {
    let exit = match outcome.outcome {
        ExitOutcome::Exited(code) => format!("exit={code}"),
        ExitOutcome::TimedOut => "timed_out".to_string(),
        ExitOutcome::Killed => "killed".to_string(),
    };
    let duration = u64::try_from(outcome.duration.as_millis()).unwrap_or(u64::MAX);
    let mut output = format!("{exit} duration={duration}ms backend={}\n", outcome.backend);
    output.push_str(&crate::reduce::fold_repeats(&outcome.stdout_lossy()));
    if !outcome.stderr.is_empty() {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str("stderr:\n");
        let stderr = outcome.stderr_lossy();
        if tool == "pwsh" {
            output.push_str(&crate::reduce::fold_repeats(&plain_errors(&stderr)));
        } else {
            output.push_str(&crate::reduce::fold_repeats(&stderr));
        }
    }

    let explanations: Vec<_> = outcome
        .denials
        .iter()
        .map(|denial| {
            let rank = denial_rank(&denial.access);
            (rank, explain_denial(denial, policy))
        })
        .collect();
    if !outcome.denials.is_empty() {
        output.push_str("\nSandbox denials:\n");
        for denial in &outcome.denials {
            output.push_str(&format!("- {}\n", denial.reason));
        }
        for (_, explanation) in &explanations {
            output.push_str(&format!("Remedy: {}\n", explanation.remedy));
        }
    }

    let (mut output, truncated) =
        crate::reduce::cap_keeping(&output, limits.max_command_bytes, keep);
    // Also after a success: in a pipe the last program decides the exit code.
    if policy.network == ram_sandbox::NetworkMode::Deny
        && outcome.backend != "local"
        && missed_the_network(&output)
    {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(NETWORK_IS_OFF);
    }
    let silent = outcome.stdout.trim_ascii().is_empty() && outcome.stderr.trim_ascii().is_empty();
    let nothing_found = silent
        && outcome.outcome == ExitOutcome::Exited(1)
        && outcome.denials.is_empty()
        && ends_with_a_search(script);
    if nothing_found {
        output.push_str("nothing found\n");
    }
    let failure = if !outcome.success() && !nothing_found {
        if outcome.outcome == ExitOutcome::Killed && cancel.is_some_and(CancelToken::is_cancelled) {
            Some(ToolFailure::new(
                ToolErrorCode::Cancelled,
                format!("`{tool}` was cancelled"),
                "Re-run the call if you still need its result.",
            ))
        } else if let Some(limitation) = msys2_container_limitation(tool, outcome) {
            Some(limitation)
        } else if let Some(hint) = windows_powershell_chaining(tool, outcome) {
            Some(hint)
        } else if outcome.outcome == ExitOutcome::TimedOut {
            Some(ToolFailure::new(
                ToolErrorCode::Timeout,
                format!("`{tool}` exceeded its timeout"),
                "Increase timeout_ms, or narrow the command to a smaller step.",
            ))
        } else if let Some((_, explanation)) = explanations.iter().max_by_key(|(rank, _)| *rank) {
            Some(ToolFailure::denied(explanation.clone()))
        } else if let Some(signal) = (outcome.outcome.code())
            .filter(|code| cfg!(unix) && (129..160).contains(code))
            .map(|code| code - 128)
        {
            Some(ToolFailure::new(
                ToolErrorCode::CommandFailed,
                format!("`{tool}` or its last program was ended by signal {signal}"),
                "Look for a kill that matched more than it should, or for memory running out.",
            ))
        } else {
            Some(ToolFailure::new(
                ToolErrorCode::CommandFailed,
                format!(
                    "`{tool}` exited with code {}",
                    outcome.outcome.code().unwrap_or(-1)
                ),
                if cfg!(windows)
                    && tool == "pwsh"
                    && outcome.stdout.is_empty()
                    && outcome.stderr.is_empty()
                {
                    "It printed nothing. The Unix programs that come with Git (sed, awk, find and \
                     others) cannot run here; use PowerShell or the file tools."
                } else {
                    "It printed nothing. Run it so that it says what went wrong."
                },
            ))
        }
    } else {
        None
    };
    // The exit code is on the first line, and what went wrong is in the output.
    let said = failure
        .as_ref()
        .is_some_and(|failure| failure.code == ToolErrorCode::CommandFailed)
        && !silent;
    if let Some(failure) = failure.as_ref().filter(|_| !said) {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&failure.render());
        output.push('\n');
    }

    let metadata = ToolMetadata {
        duration_ms: Some(duration),
        backend: Some(outcome.backend.clone()),
        exit_code: outcome.outcome.code(),
        truncated,
        denial_count: outcome.denials.len(),
        violations: outcome.violations(),
        warnings: outcome.warnings.clone(),
    };
    (output, truncated, Some(metadata), failure)
}

/// Orders denials by how much they explain a failed command: a refused write
/// is the reason the command failed, while a refused read is often a
/// speculative probe the shell made while starting.
fn denial_rank(access: &str) -> u8 {
    let access = access.to_ascii_lowercase();
    if access.contains("write")
        || access.contains("delete")
        || access.contains("create")
        || access.contains("append")
        || access.contains("rename")
    {
        4
    } else if access.contains("execute") {
        3
    } else if access.contains("read") {
        2
    } else {
        1
    }
}

/// Maps a known MSYS2-in-MXC failure to an actionable message.
///
/// MSYS2 and Cygwin create their shared-memory directory under
/// `\BaseNamedObjects`. MXC's Windows ProcessContainer partitions the object
/// namespace, so that create is refused with `STATUS_ACCESS_DENIED` and the
/// shell exits with `STATUS_DLL_INIT_FAILED` before it runs any command. The
/// signature below is specific to this failure; a host that can run Git Bash
/// never reaches this branch.
fn msys2_container_limitation(tool: &str, outcome: &CommandOutcome) -> Option<ToolFailure> {
    if tool != "bash" {
        return None;
    }
    let stderr = outcome.stderr_lossy();
    let is_access_denied = outcome.outcome == ram_sandbox::ExitOutcome::Exited(-1073741502);
    let mentions_named_objects =
        stderr.contains("NtCreateDirectoryObject") || stderr.contains("BaseNamedObjects");
    if !is_access_denied && !mentions_named_objects {
        return None;
    }
    Some(ToolFailure::new(
        ToolErrorCode::Backend,
        "Git Bash could not start inside the MXC Windows container: MSYS2 needs the `\\BaseNamedObjects` object directory, which the container denies.",
        "Use the `pwsh` tool for shell commands on this host and translate the script to PowerShell. For file work, prefer the `read`, `grep`, `glob` and `list_dir` tools, which never need a shell.",
    ))
}

/// Windows PowerShell 5.1 rejects `||`, and any `&&` that [`crate::chain`] left alone.
/// The generic "fix the command" remedy did not help a 2B model, which sent
/// `cd <dir> && python ...` 35 times (2026-12-16); this one says what to do.
fn windows_powershell_chaining(tool: &str, outcome: &CommandOutcome) -> Option<ToolFailure> {
    if tool != "pwsh" {
        return None;
    }
    let stderr = outcome.stderr_lossy();
    if !stderr.contains("is not a valid statement separator") {
        return None;
    }
    Some(ToolFailure::new(
        ToolErrorCode::CommandFailed,
        "Windows PowerShell 5.1 could not read this use of `&&` or `||`, so the command did not run at all.",
        "Chain with `;` instead, or `cmd1; if ($?) { cmd2 }` when cmd2 must wait for cmd1 to succeed. Commands already start in the workspace, so drop any `cd <dir> &&` prefix: for example send `python test.py`, not `cd <dir> && python test.py`.",
    ))
}

fn backend_failure(error: SandboxError) -> ToolFailure {
    ToolFailure::new(
        ToolErrorCode::Backend,
        format!("the sandbox could not run the command: {error}"),
        "Run `ramharness doctor` to check the sandbox backend, then retry.",
    )
}

fn parse_args<T: DeserializeOwned>(call: &ToolCall, fields: &str) -> Result<T, ToolFailure> {
    let arguments = if call.arguments.is_null() {
        Value::Object(serde_json::Map::new())
    } else {
        call.arguments.clone()
    };
    if !arguments.is_object() {
        return Err(ToolFailure::invalid(
            format!("arguments for `{}` must be a JSON object", call.name),
            format!("Pass an object with these fields: {fields}."),
        ));
    }
    serde_json::from_value(arguments).map_err(|error| {
        ToolFailure::invalid(
            format!("invalid arguments for `{}`: {error}", call.name),
            format!("Pass only these fields, with the documented types: {fields}."),
        )
    })
}

fn access_name(access: ResourceAccess) -> &'static str {
    match access {
        ResourceAccess::Read => "read",
        ResourceAccess::Write => "write",
        ResourceAccess::Execute => "execute",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershells_frame_around_an_error_is_dropped() {
        let native = "python : warn: careful\r\nAt line:1 char:1\r\n+ python err.py 2>&1 | x\r\n+ ~~~~~~~~\r\n    + CategoryInfo          : NotSpecified: (warn: careful:String) [], RemoteException\r\n    + FullyQualifiedErrorId : NativeCommandError\r\n \r\nsecond line\r\n";
        assert_eq!(plain_errors(native), "warn: careful\nsecond line\n");
        let own = "Get-Item : Cannot find path 'C:\\x'.\nAt line:2 char:3\n+   Get-Item C:\\x\n+   ~~~~~~~~\n    + CategoryInfo          : ObjectNotFound: (C:\\x:String) [Get-Item], \n   ItemNotFoundException\n    + FullyQualifiedErrorId : PathNotFound\n \n";
        assert_eq!(
            plain_errors(own),
            "Get-Item : Cannot find path 'C:\\x'.\nAt line:2 char:3\n+   Get-Item C:\\x\n"
        );
        assert_eq!(plain_errors("At last char: no\n"), "At last char: no\n");
    }

    #[test]
    fn a_search_that_finds_nothing_has_not_failed() {
        let policy = SandboxPolicy::new("/work");
        let run = |script: &str, stderr: &str, code: i32| {
            let outcome = outcome(stderr, code);
            shell_result(
                "bash",
                script,
                &outcome,
                &Limits::default(),
                &policy,
                None,
                |_| None,
            )
        };
        for script in [
            "grep -rn todo src",
            "cd src && grep 'a|b; c' x.rs 2>&1",
            "cat log | LC_ALL=C /usr/bin/grep -E \"x\\\"|y\"\n",
            "git grep todo",
        ] {
            let (output, _, _, failure) = run(script, "", 1);
            assert!(failure.is_none(), "{script}");
            assert!(output.ends_with("nothing found\n"), "{output}");
        }
        for (script, stderr, code) in [
            ("grep x missing", "grep: missing: No such file", 2),
            ("grep x a", "", 2),
            ("grep -q x a; make", "", 1),
            ("echo grep | false", "", 1),
        ] {
            assert!(run(script, stderr, code).3.is_some(), "{script}");
        }
    }

    #[test]
    fn a_missing_network_is_put_down_to_the_sandbox() {
        let show = |said: &str, policy: &SandboxPolicy| {
            shell_result(
                "bash",
                "",
                &outcome(said, 0),
                &Limits::default(),
                policy,
                None,
                |_| None,
            )
            .0
        };
        let closed = SandboxPolicy::new("/work");
        let open = closed.clone().with_network(ram_sandbox::NetworkMode::Allow);
        let failed = "W: Temporary failure resolving 'archive.ubuntu.com'";
        assert!(show(failed, &closed).ends_with(NETWORK_IS_OFF));
        assert!(!show(failed, &open).contains("[ramharness]"));
        assert!(!show("12 passed", &closed).contains("[ramharness]"));
    }

    fn outcome(stderr: &str, code: i32) -> CommandOutcome {
        CommandOutcome {
            outcome: ExitOutcome::Exited(code),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
            duration: Duration::from_millis(1),
            denials: Vec::new(),
            warnings: Vec::new(),
            backend: "mxc".to_string(),
        }
    }

    #[test]
    fn the_msys2_container_failure_maps_to_a_pwsh_remedy() {
        let stderr =
            "fatal error - NtCreateDirectoryObject(\\BaseNamedObjects\\msys-2.0S5-abc): 0xC0000022";
        let failure =
            msys2_container_limitation("bash", &outcome(stderr, -1073741502)).expect("mapped");
        assert_eq!(failure.code, ToolErrorCode::Backend);
        assert!(failure.remedy.contains("pwsh"));
        assert!(failure.message.contains("BaseNamedObjects"));
    }

    #[test]
    fn other_shell_failures_are_not_mapped_to_the_msys2_limitation() {
        assert!(msys2_container_limitation("bash", &outcome("ordinary failure", 1)).is_none());
        let msys = "NtCreateDirectoryObject(\\BaseNamedObjects\\msys-2.0S5-abc): 0xC0000022";
        assert!(msys2_container_limitation("pwsh", &outcome(msys, 1)).is_none());
    }

    #[test]
    fn a_powershell_51_chaining_error_gets_a_specific_remedy() {
        let stderr = "At line:1 char:20\r\n+ cd x && python t.py\r\nThe token '&&' is not a valid statement separator in this version.";
        let failure = windows_powershell_chaining("pwsh", &outcome(stderr, 1)).expect("mapped");
        assert!(failure.remedy.contains("Chain with `;`"));
        assert!(failure.remedy.contains("drop any `cd <dir> &&` prefix"));
        assert!(windows_powershell_chaining("pwsh", &outcome("ordinary failure", 1)).is_none());
        assert!(windows_powershell_chaining("bash", &outcome(stderr, 1)).is_none());
    }

    #[test]
    fn write_denials_outrank_read_denials() {
        assert!(denial_rank("write") > denial_rank("read"));
        assert!(denial_rank("execute") > denial_rank("read"));
        assert!(denial_rank("other") < denial_rank("read"));
    }
}
