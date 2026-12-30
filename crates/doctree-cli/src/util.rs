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

impl From<doctree_ingest::IngestError> for CliError {
    fn from(err: doctree_ingest::IngestError) -> Self {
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

/// Discovers the workspace root and loads `doctree.toml` without parsing items.
///
/// # Errors
///
/// Returns [`CliError`] if `doctree.toml` cannot be discovered or parsed.
pub fn discover_workspace_config(
    global: &GlobalOpts,
) -> Result<(PathBuf, WorkspaceConfig), CliError> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliError::usage(format!("failed to read current directory: {err}")))?;
    let discovered = discover_root(global.config.as_deref(), global.root.as_deref(), &cwd)?;
    let config = WorkspaceConfig::load(&discovered.config_path)?;
    Ok((discovered.root, config))
}

/// Discovers the workspace root and resolves `<root>/<config.database.sqlite_path>`.
///
/// # Errors
///
/// Returns [`CliError`] if `doctree.toml` cannot be discovered or parsed.
pub fn discover_db_context(global: &GlobalOpts) -> Result<(PathBuf, PathBuf), CliError> {
    let (root, config) = discover_workspace_config(global)?;
    let db_path = root.join(&config.database.sqlite_path);
    Ok((root, db_path))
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

/// Validates that a human signer identifier is non-empty after trimming.
///
/// # Errors
///
/// Returns [`CliError`] if `signer` is empty or whitespace-only.
pub fn validate_signer(signer: &str) -> Result<&str, CliError> {
    let trimmed = signer.trim();
    if trimmed.is_empty() {
        return Err(CliError::usage("--signer must not be empty"));
    }
    Ok(trimmed)
}

/// Validates an explicit `YYYY-MM-DD` date or defaults to the current UTC date.
///
/// # Errors
///
/// Returns [`CliError`] if `explicit` is provided and is not a valid calendar
/// date in `YYYY-MM-DD` format.
pub fn resolve_date(explicit: Option<&str>) -> Result<String, CliError> {
    match explicit {
        Some(raw) => {
            let trimmed = raw.trim();
            validate_iso_date(trimmed)?;
            Ok(trimmed.to_owned())
        }
        None => Ok(current_utc_date()),
    }
}

fn validate_iso_date(s: &str) -> Result<(), CliError> {
    let bytes = s.as_bytes();
    let valid_format = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
    if !valid_format {
        return Err(CliError::usage(format!(
            "invalid --date '{s}': expected YYYY-MM-DD"
        )));
    }

    let year: u32 = s[0..4].parse().unwrap_or(0);
    let month: u32 = s[5..7].parse().unwrap_or(0);
    let day: u32 = s[8..10].parse().unwrap_or(0);

    let is_leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap => 29,
        2 => 28,
        _ => 0,
    };

    if year == 0 || max_day == 0 || day == 0 || day > max_day {
        return Err(CliError::usage(format!(
            "invalid --date '{s}': not a valid calendar date"
        )));
    }
    Ok(())
}

/// Returns the current UTC calendar date formatted as `YYYY-MM-DD`.
#[must_use]
pub fn current_utc_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format_unix_days_as_iso_date(secs / 86_400)
}

/// Converts days since `1970-01-01` to `YYYY-MM-DD` (Howard Hinnant's algorithm).
fn format_unix_days_as_iso_date(days_since_epoch: u64) -> String {
    let z = i64::try_from(days_since_epoch).unwrap_or(i64::MAX - 719_468) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

/// Returns the default config filename (`doctree.toml`).
#[must_use]
pub const fn config_file_name() -> &'static str {
    CONFIG_FILE_NAME
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_days_format_known_dates() {
        assert_eq!(format_unix_days_as_iso_date(0), "1970-01-01");
        assert_eq!(format_unix_days_as_iso_date(19_723), "2024-01-01");
        assert_eq!(format_unix_days_as_iso_date(19_782), "2024-02-29");
        assert_eq!(format_unix_days_as_iso_date(20_454), "2026-01-01");
        assert_eq!(format_unix_days_as_iso_date(20_817), "2026-12-30");
    }

    #[test]
    fn validate_date_accepts_valid_and_rejects_invalid() {
        assert!(resolve_date(Some("2026-12-30")).is_ok());
        assert!(resolve_date(Some("2024-02-29")).is_ok());
        assert!(resolve_date(Some("2026-02-29")).is_err());
        assert!(resolve_date(Some("2026-13-01")).is_err());
        assert!(resolve_date(Some("2026-12-32")).is_err());
        assert!(resolve_date(Some("2026/12/30")).is_err());
        assert!(resolve_date(Some("not-a-date")).is_err());
        assert!(validate_iso_date(&current_utc_date()).is_ok());
    }

    #[test]
    fn validate_signer_rejects_blank() {
        assert_eq!(validate_signer(" @alice ").unwrap(), "@alice");
        assert!(validate_signer("").is_err());
        assert!(validate_signer("   ").is_err());
    }
}
