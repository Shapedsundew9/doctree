//! Git provenance, point-in-time ref loading, ref diffing, worktree session
//! management, and ratification integrity checking for `doctree`.
//!
//! Uses `gix` strictly for pure-Rust read-only repository discovery, HEAD
//! resolution, single-pass commit history walking, and object-database
//! tree/blob reads at arbitrary refs without mutating the working tree.
//! Mutating worktree, staging, commit, diff, and pruning operations run
//! through the `git` CLI with explicit `-C` and sanitized identity env vars.

pub mod diff;
pub mod provenance;
pub mod ratification;
pub mod refs;
pub mod test_support;
pub mod worktree;

use std::path::{Path, PathBuf};

use thiserror::Error;

pub use diff::{ItemChange, ItemRefSummary, LinkChange, RefDiffReport, diff_refs};
pub use provenance::{FileProvenance, collect_provenance, head_commit_sha, working_tree_digest};
pub use ratification::{RatificationReport, RatificationViolation, check_ratification_integrity};
pub use refs::load_workspace_at_ref;
pub use worktree::{
    AGENT_SESSION_TRAILER, CommitResult, DEFAULT_BRANCH_PREFIX, DEFAULT_SESSION_PREFIX,
    DEFAULT_WORKTREES_DIR, SessionConfig, WorktreeManager, WorktreeSession, validate_session_id,
};

/// Errors produced by Git operations in `doctree-git`.
#[derive(Debug, Error)]
pub enum GitError {
    /// Failed to discover or open a Git repository.
    #[error("failed to discover Git repository at '{path}': {message}")]
    Discover {
        /// Path where discovery was attempted.
        path: PathBuf,
        /// Underlying error details.
        message: String,
    },

    /// Operation required a Git repository, but none was found at or above `path`.
    #[error("'{path}' is not inside a Git repository")]
    NotARepository {
        /// Path where no repository was found.
        path: PathBuf,
    },

    /// Failed to resolve a Git ref to a commit object.
    #[error("failed to resolve Git ref '{git_ref}': {message}")]
    RefNotFound {
        /// Requested branch, tag, SHA, or revspec.
        git_ref: String,
        /// Underlying error details.
        message: String,
    },

    /// Failed to read or decode an object from the Git object database.
    #[error("failed to read Git object '{oid}': {message}")]
    ObjectRead {
        /// Object ID being read.
        oid: String,
        /// Underlying error details.
        message: String,
    },

    /// Expected file was absent from the tree at `git_ref`.
    #[error("missing '{path}' at Git ref '{git_ref}'")]
    MissingTreeEntry {
        /// Requested Git ref.
        git_ref: String,
        /// Repository-relative POSIX path that was missing.
        path: String,
    },

    /// Git blob contained non-UTF-8 bytes where UTF-8 text was expected.
    #[error("file '{path}' at Git ref '{git_ref}' is not valid UTF-8")]
    InvalidUtf8 {
        /// Requested Git ref.
        git_ref: String,
        /// Repository-relative POSIX path.
        path: String,
    },

    /// Failed while walking Git commit history.
    #[error("failed to walk Git commit history: {message}")]
    Walk {
        /// Underlying error details.
        message: String,
    },

    /// Failed to compute a workspace path relative to the Git repository workdir.
    #[error(
        "workspace root '{workspace_root}' is not located within Git repository root '{repo_root}'"
    )]
    WorkspacePrefix {
        /// Workspace directory passed by caller.
        workspace_root: PathBuf,
        /// Discovered Git worktree root.
        repo_root: PathBuf,
    },

    /// Filesystem I/O error while reading working-tree files.
    #[error("I/O error at '{path}': {source}")]
    Io {
        /// Path where the I/O operation failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// JSON parse error while reading an extension schema blob from Git.
    #[error("failed to parse JSON schema '{path}': {source}")]
    SchemaJson {
        /// Repository-relative POSIX path of the schema blob.
        path: String,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },

    /// Error propagated from `doctree-core` config, schema, or TOML parsing.
    #[error(transparent)]
    Core(#[from] doctree_core::DoctreeError),

    /// Session identifier failed strict safety validation.
    #[error("invalid session ID '{session_id}': {reason}")]
    InvalidSessionId {
        /// Rejected session identifier.
        session_id: String,
        /// Explanation of why validation failed.
        reason: String,
    },

    /// A caller-supplied path attempted to escape the workspace or worktree root.
    #[error("path '{path}' rejected: {reason}")]
    PathEscape {
        /// Rejected path string.
        path: String,
        /// Explanation of why the path was rejected.
        reason: String,
    },

    /// Compare-and-swap (CAS) base SHA did not match the current commit SHA.
    #[error("stale base SHA: expected '{expected}', actual '{actual}'")]
    StaleBaseSha {
        /// Base SHA supplied by the caller.
        expected: String,
        /// Actual HEAD commit SHA observed in the repository or worktree.
        actual: String,
    },

    /// A `git` CLI invocation failed or exited with an unexpected status.
    #[error("git {args:?} failed (status={status:?}): {stderr}")]
    GitCommand {
        /// Arguments passed to `git` (excluding `-C <dir>`).
        args: Vec<String>,
        /// Process exit code if available.
        status: Option<i32>,
        /// Trimmed standard error output.
        stderr: String,
    },

    /// Commit was requested with no paths to stage.
    #[error("cannot commit session '{session_id}' with no staged paths")]
    EmptyPaths {
        /// Session identifier.
        session_id: String,
    },
}

/// Runs `git -C <dir> -c commit.gpgsign=false <args>` with sanitized identity env vars.
pub(crate) fn run_git_raw(dir: &Path, args: &[&str]) -> Result<std::process::Output, GitError> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("-c")
        .arg("commit.gpgsign=false")
        .args(args)
        .env("GIT_AUTHOR_NAME", "Doctree Agent")
        .env("GIT_AUTHOR_EMAIL", "doctree-agent@local")
        .env("GIT_COMMITTER_NAME", "Doctree Agent")
        .env("GIT_COMMITTER_EMAIL", "doctree-agent@local")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|source| GitError::Io {
            path: dir.to_path_buf(),
            source,
        })
}

/// Runs `git -C <dir>` and returns stdout as UTF-8, failing with [`GitError::GitCommand`]
/// on non-zero exit status.
pub(crate) fn run_git(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    let output = run_git_raw(dir, args)?;
    if !output.status.success() {
        return Err(GitError::GitCommand {
            args: args.iter().map(|s| (*s).to_owned()).collect(),
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Normalizes a path string to POSIX `/` separators, collapsing redundant `./` prefixes.
pub(crate) fn normalize_posix_path(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let mut parts = Vec::new();
    for segment in replaced.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        parts.push(segment);
    }
    parts.join("/")
}

/// Joins a repository-relative prefix with a workspace-relative POSIX path.
pub(crate) fn join_repo_path(prefix: &str, rel_path: &str) -> String {
    let clean_rel = normalize_posix_path(rel_path);
    if prefix.is_empty() {
        clean_rel
    } else if clean_rel.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix}/{clean_rel}")
    }
}

/// Discovers the Git repository containing `workspace_root`, returning `Ok(None)`
/// when `workspace_root` is not inside any Git repository.
pub(crate) fn try_discover_repo(
    workspace_root: &Path,
) -> Result<Option<(gix::Repository, String)>, GitError> {
    let repo = match gix::discover(workspace_root) {
        Ok(repo) => repo,
        Err(err) => {
            if is_not_a_repository(&err) {
                return Ok(None);
            }
            return Err(GitError::Discover {
                path: workspace_root.to_path_buf(),
                message: err.to_string(),
            });
        }
    };

    let prefix = compute_workspace_prefix(&repo, workspace_root)?;
    Ok(Some((repo, prefix)))
}

/// Discovers the Git repository containing `workspace_root`, failing with
/// [`GitError::NotARepository`] if none exists.
pub(crate) fn discover_repo(workspace_root: &Path) -> Result<(gix::Repository, String), GitError> {
    try_discover_repo(workspace_root)?.ok_or_else(|| GitError::NotARepository {
        path: workspace_root.to_path_buf(),
    })
}

fn is_not_a_repository(err: &gix::Error) -> bool {
    matches!(
        err.downcast_any_ref::<gix::discover::upwards::Error>(),
        Some(
            gix::discover::upwards::Error::NoGitRepository { .. }
                | gix::discover::upwards::Error::NoGitRepositoryWithinCeiling { .. }
                | gix::discover::upwards::Error::NoGitRepositoryWithinFs { .. }
        )
    )
}

fn compute_workspace_prefix(
    repo: &gix::Repository,
    workspace_root: &Path,
) -> Result<String, GitError> {
    let Some(workdir) = repo.workdir() else {
        return Ok(String::new());
    };

    if let Ok(rel) = workspace_root.strip_prefix(workdir) {
        return Ok(path_to_posix(rel));
    }

    let canon_work = workdir.canonicalize().map_err(|source| GitError::Io {
        path: workdir.to_path_buf(),
        source,
    })?;
    let canon_ws = workspace_root
        .canonicalize()
        .map_err(|source| GitError::Io {
            path: workspace_root.to_path_buf(),
            source,
        })?;

    let rel = canon_ws
        .strip_prefix(&canon_work)
        .map_err(|_| GitError::WorkspacePrefix {
            workspace_root: workspace_root.to_path_buf(),
            repo_root: workdir.to_path_buf(),
        })?;

    Ok(path_to_posix(rel))
}

fn path_to_posix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    normalize_posix_path(&raw)
}

/// Resolves a Git revspec (branch, lightweight/annotated tag, SHA, `HEAD~1`, etc.)
/// to its peeled commit object.
pub(crate) fn resolve_commit<'repo>(
    repo: &'repo gix::Repository,
    git_ref: &str,
) -> Result<gix::Commit<'repo>, GitError> {
    let id = repo
        .rev_parse_single(git_ref)
        .map_err(|err| GitError::RefNotFound {
            git_ref: git_ref.to_owned(),
            message: err.to_string(),
        })?;
    let object = id.object().map_err(|err| GitError::RefNotFound {
        git_ref: git_ref.to_owned(),
        message: err.to_string(),
    })?;
    object
        .peel_to_commit()
        .map_err(|err| GitError::RefNotFound {
            git_ref: git_ref.to_owned(),
            message: err.to_string(),
        })
}
