//! Shared helpers for workspace loading, path formatting, and CLI errors.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use doctree_core::{
    CONFIG_FILE_NAME, LoadedWorkspace, WorkspaceConfig, discover_root, load_workspace_with_config,
};
use doctree_store_sqlite::{SqliteBackend, open_or_sync};

/// Global CLI context resolved from top-level flags.
#[derive(Debug, Clone)]
pub struct GlobalOpts {
    /// Explicit `--config` path, if provided.
    pub config: Option<PathBuf>,
    /// Explicit `--root` directory, if provided.
    pub root: Option<PathBuf>,
    /// Optional `--doc` slug filter / target document.
    pub doc: Option<String>,
    /// Emit machine-readable JSON output.
    pub json: bool,
}

/// Structured CLI failure carrying a process exit code.
#[derive(Debug)]
pub struct CliError {
    /// Process exit code (`1` for policy/drift/validation failure, `2` for usage/runtime error).
    pub exit_code: i32,
    /// Human-readable error message.
    pub message: String,
    /// Whether the failure message was already rendered to stdout (e.g., JSON report).
    pub already_reported: bool,
}

impl CliError {
    /// Constructs a runtime/usage error with exit code `2`.
    #[must_use]
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            message: message.into(),
            already_reported: false,
        }
    }

    /// Returns a silent exit code `1` error when output has already been printed.
    #[must_use]
    pub const fn reported_failure() -> Self {
        Self {
            exit_code: 1,
            message: String::new(),
            already_reported: true,
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<doctree_core::DoctreeError> for CliError {
    fn from(err: doctree_core::DoctreeError) -> Self {
        Self::usage(err.to_string())
    }
}

impl From<doctree_render::RenderError> for CliError {
    fn from(err: doctree_render::RenderError) -> Self {
        Self::usage(err.to_string())
    }
}

impl From<doctree_git::GitError> for CliError {
    fn from(err: doctree_git::GitError) -> Self {
        Self::usage(err.to_string())
    }
}

impl From<doctree_store::StoreError> for CliError {
    fn from(err: doctree_store::StoreError) -> Self {
        Self::usage(err.to_string())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(err: serde_json::Error) -> Self {
        Self::usage(err.to_string())
    }
}

/// Discovers and loads the workspace using Spec §6 precedence.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace root cannot be found or loaded.
pub fn discover_and_load(global: &GlobalOpts) -> Result<LoadedWorkspace, CliError> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliError::usage(format!("failed to read current directory: {err}")))?;
    let discovered = discover_root(global.config.as_deref(), global.root.as_deref(), &cwd)?;
    let ws = load_workspace_with_config(&discovered.root, &discovered.config_path)?;
    Ok(ws)
}

/// Discovers the workspace root directory without requiring all items to load cleanly.
///
/// # Errors
///
/// Returns [`CliError`] if `doctree.toml` cannot be discovered.
pub fn discover_workspace_root(global: &GlobalOpts) -> Result<PathBuf, CliError> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliError::usage(format!("failed to read current directory: {err}")))?;
    let discovered = discover_root(global.config.as_deref(), global.root.as_deref(), &cwd)?;
    Ok(discovered.root)
}

/// Discovers the workspace root and resolves `<root>/<config.database.sqlite_path>`.
///
/// # Errors
///
/// Returns [`CliError`] if `doctree.toml` cannot be discovered or parsed.
pub fn discover_db_context(global: &GlobalOpts) -> Result<(PathBuf, PathBuf), CliError> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliError::usage(format!("failed to read current directory: {err}")))?;
    let discovered = discover_root(global.config.as_deref(), global.root.as_deref(), &cwd)?;
    let config = WorkspaceConfig::load(&discovered.config_path)?;
    let db_path = discovered.root.join(&config.database.sqlite_path);
    Ok((discovered.root, db_path))
}

/// Discovers the workspace, opens/syncs its SQLite read model, and returns the backend.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace cannot be discovered or synced.
pub fn open_backend(global: &GlobalOpts) -> Result<SqliteBackend, CliError> {
    let (root, db_path) = discover_db_context(global)?;
    let (backend, _summary) = open_or_sync(&root, &db_path)?;
    Ok(backend)
}

/// Formats a path with POSIX `/` separators for deterministic display and JSON output.
#[must_use]
pub fn path_to_posix(path: &Path) -> String {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::ParentDir => parts.push("..".to_owned()),
            Component::RootDir => parts.push(String::new()),
            Component::Prefix(p) => parts.push(p.as_os_str().to_string_lossy().into_owned()),
        }
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// Computes a POSIX relative path from directory `from_dir` to `to_path`.
#[must_use]
pub fn relative_path_posix(from_dir: &Path, to_path: &Path) -> String {
    let from_parts = normalized_components(from_dir);
    let to_parts = normalized_components(to_path);

    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let mut rel = Vec::new();
    for _ in common..from_parts.len() {
        rel.push("..".to_owned());
    }
    for part in &to_parts[common..] {
        rel.push(part.clone());
    }

    if rel.is_empty() {
        ".".to_owned()
    } else {
        rel.join("/")
    }
}

fn normalized_components(path: &Path) -> Vec<String> {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                if !parts.is_empty() {
                    parts.pop();
                }
            }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    parts
}

/// Writes a file, creating parent directories if needed.
///
/// # Errors
///
/// Returns [`CliError`] if directory creation or writing fails.
pub fn write_file(path: &Path, content: &str) -> Result<(), CliError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| {
            CliError::usage(format!(
                "failed to create directory '{}': {err}",
                parent.display()
            ))
        })?;
    }
    std::fs::write(path, content)
        .map_err(|err| CliError::usage(format!("failed to write '{}': {err}", path.display())))
}

/// Returns the default config filename (`doctree.toml`).
#[must_use]
pub const fn config_file_name() -> &'static str {
    CONFIG_FILE_NAME
}
