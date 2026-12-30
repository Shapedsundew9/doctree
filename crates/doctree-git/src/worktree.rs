//! Isolated Git worktree session management and compare-and-swap (CAS) engine.
//!
//! All mutating operations (worktree creation/removal/pruning, staging, committing,
//! diffing, and resetting) execute via the `git` CLI with explicit `-C` and
//! sanitized identity environment variables while keeping `gix` strictly read-only.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{GitError, discover_repo, join_repo_path, normalize_posix_path, run_git, run_git_raw};

/// Git commit trailer attached to every commit created in an agent worktree session.
pub const AGENT_SESSION_TRAILER: &str = "Doctree-Agent-Session";

/// Default repository-relative directory holding isolated agent worktrees.
pub const DEFAULT_WORKTREES_DIR: &str = ".worktrees";

/// Default Git branch prefix for agent proposal branches.
pub const DEFAULT_BRANCH_PREFIX: &str = "doctree-agent/";

/// Default directory name prefix for agent worktree folders.
pub const DEFAULT_SESSION_PREFIX: &str = "agent-";

/// Maximum permitted length for a session identifier.
const MAX_SESSION_ID_LEN: usize = 64;

/// Configuration controlling worktree paths and branch naming.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionConfig {
    /// Repository-relative directory under which session worktrees are created.
    pub worktrees_dir: String,
    /// Prefix applied to session branch names (e.g., `"doctree-agent/"`).
    pub branch_prefix: String,
    /// Prefix applied to session worktree directory names (e.g., `"agent-"`).
    pub session_prefix: String,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            worktrees_dir: DEFAULT_WORKTREES_DIR.to_owned(),
            branch_prefix: DEFAULT_BRANCH_PREFIX.to_owned(),
            session_prefix: DEFAULT_SESSION_PREFIX.to_owned(),
        }
    }
}

/// Active isolated Git worktree session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeSession {
    /// Validated session identifier (matching `^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Git branch checked out in the worktree (e.g., `"doctree-agent/<session_id>"`).
    pub branch: String,
    /// Absolute path to the root of the isolated Git worktree.
    pub worktree_path: PathBuf,
    /// Commit SHA the session branched from (or merge-base with repository `HEAD`).
    pub base_sha: String,
    /// Current `HEAD` commit SHA inside the session worktree.
    pub head_sha: String,
}

/// Result returned by [`WorktreeManager::commit_session_changes`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitResult {
    /// Full SHA-1 hex ID of the newly created commit.
    pub new_sha: String,
    /// Unified diff comparing the previous session `HEAD` to `new_sha`.
    pub unified_diff: String,
}

/// Resolved repository layout supporting workspaces nested inside a monorepo.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RepoLayout {
    /// Root directory of the Git repository workdir (parent of `.git`).
    repo_root: PathBuf,
    /// POSIX-normalized workspace path relative to `repo_root` (`""` when identical).
    workspace_prefix: String,
}

/// Manages isolated Git worktree sessions for agent write proposals.
#[derive(Debug, Clone)]
pub struct WorktreeManager {
    root: PathBuf,
    config: SessionConfig,
}

impl WorktreeManager {
    /// Creates a new [`WorktreeManager`] targeting `repo_root` (which may be either
    /// the Git repository root or a nested workspace subdirectory inside it).
    #[must_use]
    pub fn new(repo_root: impl Into<PathBuf>, config: SessionConfig) -> Self {
        Self {
            root: repo_root.into(),
            config,
        }
    }

    /// Returns the root path originally passed to [`WorktreeManager::new`].
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the active [`SessionConfig`].
    #[must_use]
    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    /// Returns the workspace directory path inside `session.worktree_path`.
    ///
    /// When the managed workspace sits at the Git repository root, this equals
    /// `session.worktree_path`. For nested workspaces (e.g., `examples/vision`),
    /// it returns `session.worktree_path.join("examples/vision")`.
    ///
    /// # Errors
    ///
    /// Returns [`GitError`] if the Git repository cannot be discovered or the
    /// workspace path does not reside inside it.
    pub fn worktree_workspace_path(&self, session: &WorktreeSession) -> Result<PathBuf, GitError> {
        let layout = self.resolve_layout()?;
        Ok(if layout.workspace_prefix.is_empty() {
            session.worktree_path.clone()
        } else {
            session.worktree_path.join(&layout.workspace_prefix)
        })
    }

    /// Returns the workspace prefix relative to the Git repository root (`""` at root).
    ///
    /// # Errors
    ///
    /// Returns [`GitError`] if the Git repository cannot be discovered or the
    /// workspace path does not reside inside it.
    pub fn workspace_prefix(&self) -> Result<String, GitError> {
        Ok(self.resolve_layout()?.workspace_prefix)
    }

    /// Ensures an isolated worktree exists for `session_id`, enforcing CAS when
    /// `base_sha` is supplied.
    ///
    /// - Validates `session_id` strictly against `^[a-zA-Z0-9_-]{1,64}$`.
    /// - Reuses an existing worktree at `<repo_root>/<worktrees_dir>/<session_prefix><session_id>`.
    /// - Creates a new worktree on branch `<branch_prefix><session_id>` otherwise.
    /// - If `base_sha` is `Some(expected)`, verifies it matches the existing worktree
    ///   `HEAD` (on reuse) or the repository `HEAD` (on creation), returning
    ///   [`GitError::StaleBaseSha`] on mismatch.
    ///
    /// # Errors
    ///
    /// Returns [`GitError::InvalidSessionId`], [`GitError::PathEscape`],
    /// [`GitError::StaleBaseSha`], [`GitError::NotARepository`], [`GitError::Io`],
    /// or [`GitError::GitCommand`].
    pub fn ensure_session(
        &self,
        session_id: &str,
        base_sha: Option<&str>,
    ) -> Result<WorktreeSession, GitError> {
        validate_session_id(session_id)?;
        let layout = self.resolve_layout()?;
        let worktrees_dir = validate_relative_path(&self.config.worktrees_dir)?;

        let branch = format!("{}{session_id}", self.config.branch_prefix);
        let dir_name = format!("{}{session_id}", self.config.session_prefix);
        validate_single_segment(&dir_name)?;

        let worktrees_base = layout.repo_root.join(&worktrees_dir);
        let worktree_path = worktrees_base.join(&dir_name);

        if worktree_path.exists() {
            if !worktree_path.join(".git").exists() {
                return Err(GitError::PathEscape {
                    path: worktree_path.display().to_string(),
                    reason: "existing directory is not a Git worktree".to_owned(),
                });
            }

            let head_sha = rev_parse_commit(&worktree_path, "HEAD")?;
            if let Some(expected) = base_sha {
                verify_cas(&layout.repo_root, expected, &head_sha)?;
            }
            let session_base = merge_base_or_head(&layout.repo_root, &head_sha);

            return Ok(WorktreeSession {
                session_id: session_id.to_owned(),
                branch: current_branch_name(&worktree_path).unwrap_or(branch),
                worktree_path,
                base_sha: session_base,
                head_sha,
            });
        }

        let repo_head = rev_parse_commit(&layout.repo_root, "HEAD")?;
        fs::create_dir_all(&worktrees_base).map_err(|source| GitError::Io {
            path: worktrees_base.clone(),
            source,
        })?;

        let wt_path_str = worktree_path.to_string_lossy().into_owned();
        if branch_exists(&layout.repo_root, &branch)? {
            // Prune stale metadata in case a previous worktree dir was deleted externally.
            let _ = run_git_raw(&layout.repo_root, &["worktree", "prune"]);
            let branch_head = rev_parse_commit(&layout.repo_root, &branch)?;
            if let Some(expected) = base_sha {
                verify_cas(&layout.repo_root, expected, &branch_head)?;
            }
            run_git(
                &layout.repo_root,
                &["worktree", "add", &wt_path_str, &branch],
            )?;
            let session_base = merge_base_or_head(&layout.repo_root, &branch_head);
            return Ok(WorktreeSession {
                session_id: session_id.to_owned(),
                branch,
                worktree_path,
                base_sha: session_base,
                head_sha: branch_head,
            });
        }

        if let Some(expected) = base_sha {
            verify_cas(&layout.repo_root, expected, &repo_head)?;
        }

        run_git(
            &layout.repo_root,
            &["worktree", "add", "-b", &branch, &wt_path_str, &repo_head],
        )?;

        Ok(WorktreeSession {
            session_id: session_id.to_owned(),
            branch,
            worktree_path,
            base_sha: repo_head.clone(),
            head_sha: repo_head,
        })
    }

    /// Stages only the specified workspace-relative `paths`, commits them inside
    /// `session.worktree_path` with trailer `Doctree-Agent-Session: <session_id>`,
    /// and returns the new commit SHA and unified diff.
    ///
    /// # Errors
    ///
    /// Returns [`GitError::InvalidSessionId`], [`GitError::EmptyPaths`],
    /// [`GitError::PathEscape`], or [`GitError::GitCommand`].
    pub fn commit_session_changes(
        &self,
        session: &WorktreeSession,
        message: &str,
        paths: &[String],
    ) -> Result<CommitResult, GitError> {
        validate_session_id(&session.session_id)?;
        if paths.is_empty() {
            return Err(GitError::EmptyPaths {
                session_id: session.session_id.clone(),
            });
        }

        let layout = self.resolve_layout()?;
        let prev_head = rev_parse_commit(&session.worktree_path, "HEAD")?;

        let mut repo_paths = Vec::with_capacity(paths.len());
        for raw_path in paths {
            let ws_rel = validate_relative_path(raw_path)?;
            let repo_rel = join_repo_path(&layout.workspace_prefix, &ws_rel);
            verify_contained_if_exists(&session.worktree_path, &repo_rel)?;
            repo_paths.push(repo_rel);
        }

        let mut add_args = vec!["add", "-A", "--"];
        for p in &repo_paths {
            add_args.push(p.as_str());
        }
        run_git(&session.worktree_path, &add_args)?;

        let commit_msg = format_commit_message_with_trailer(message, &session.session_id);
        run_git(&session.worktree_path, &["commit", "-m", &commit_msg])?;

        let new_sha = rev_parse_commit(&session.worktree_path, "HEAD")?;
        let unified_diff = run_git(
            &session.worktree_path,
            &["diff", "--no-color", &prev_head, &new_sha],
        )?;

        Ok(CommitResult {
            new_sha,
            unified_diff,
        })
    }

    /// Computes a unified diff covering tracked changes (`git diff HEAD`) plus
    /// untracked files, then resets and cleans the worktree so `dry_run = true`
    /// leaves zero residual mutations.
    ///
    /// # Errors
    ///
    /// Returns [`GitError`] if reading the diff or resetting the worktree fails.
    pub fn dry_run_diff(&self, session: &WorktreeSession) -> Result<String, GitError> {
        validate_session_id(&session.session_id)?;

        let diff_res = compute_working_tree_diff(&session.worktree_path);
        let reset_res = self.reset_session(session);

        let diff = diff_res?;
        reset_res?;
        Ok(diff)
    }

    /// Hard-resets `session.worktree_path` to `HEAD` and removes untracked files
    /// and directories (`git reset --hard HEAD && git clean -fd`).
    ///
    /// # Errors
    ///
    /// Returns [`GitError::InvalidSessionId`] or [`GitError::GitCommand`].
    pub fn reset_session(&self, session: &WorktreeSession) -> Result<(), GitError> {
        validate_session_id(&session.session_id)?;
        run_git(&session.worktree_path, &["reset", "--hard", "HEAD"])?;
        run_git(&session.worktree_path, &["clean", "-fd"])?;
        Ok(())
    }

    /// Lists all active agent worktree sessions managed under `worktrees_dir`.
    ///
    /// Results are sorted deterministically by `session_id`.
    ///
    /// # Errors
    ///
    /// Returns [`GitError`] if repository discovery or `git worktree list` fails.
    pub fn list_sessions(&self) -> Result<Vec<WorktreeSession>, GitError> {
        let layout = self.resolve_layout()?;
        let worktrees_dir = validate_relative_path(&self.config.worktrees_dir)?;
        let worktrees_base = layout.repo_root.join(&worktrees_dir);

        if !worktrees_base.exists() {
            return Ok(Vec::new());
        }
        let canon_base = worktrees_base
            .canonicalize()
            .map_err(|source| GitError::Io {
                path: worktrees_base.clone(),
                source,
            })?;

        let raw = run_git(&layout.repo_root, &["worktree", "list", "--porcelain"])?;
        let mut sessions = Vec::new();

        for entry in parse_worktree_porcelain(&raw) {
            let entry_path = entry
                .path
                .canonicalize()
                .unwrap_or_else(|_| entry.path.clone());
            let Ok(rel) = entry_path.strip_prefix(&canon_base) else {
                continue;
            };
            let Some(dir_name) = rel.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(session_id) = dir_name.strip_prefix(&self.config.session_prefix) else {
                continue;
            };
            if validate_session_id(session_id).is_err() {
                continue;
            }
            let branch = entry
                .branch
                .unwrap_or_else(|| format!("{}{session_id}", self.config.branch_prefix));
            let base_sha = merge_base_or_head(&layout.repo_root, &entry.head);
            sessions.push(WorktreeSession {
                session_id: session_id.to_owned(),
                branch,
                worktree_path: entry.path,
                base_sha,
                head_sha: entry.head,
            });
        }

        sessions.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        Ok(sessions)
    }

    /// Removes finished/stale agent worktrees via `git worktree remove --force`
    /// followed by `git worktree prune`.
    ///
    /// When `all` is `true`, every session worktree under `worktrees_dir` is removed.
    /// When `all` is `false`, only worktrees that are missing/prunable or whose
    /// branch `HEAD` is an ancestor of repository `HEAD` with a clean working tree
    /// are removed.
    ///
    /// Returns the sorted list of removed session IDs.
    ///
    /// # Errors
    ///
    /// Returns [`GitError`] if listing, removing, or pruning worktrees fails.
    pub fn prune_sessions(&self, all: bool) -> Result<Vec<String>, GitError> {
        let layout = self.resolve_layout()?;
        let repo_head = rev_parse_commit(&layout.repo_root, "HEAD").ok();
        let sessions = self.list_sessions()?;

        let mut removed = Vec::new();
        for session in sessions {
            let should_remove = if all {
                true
            } else {
                !session.worktree_path.exists()
                    || (is_clean_worktree(&session.worktree_path)
                        && repo_head.as_deref().is_some_and(|head| {
                            is_ancestor(&layout.repo_root, &session.head_sha, head)
                        }))
            };

            if !should_remove {
                continue;
            }

            let wt_str = session.worktree_path.to_string_lossy().into_owned();
            run_git(
                &layout.repo_root,
                &["worktree", "remove", "--force", &wt_str],
            )?;
            removed.push(session.session_id);
        }

        run_git(&layout.repo_root, &["worktree", "prune"])?;

        // Remove the empty worktrees container directory if nothing remains.
        if let Ok(worktrees_dir) = validate_relative_path(&self.config.worktrees_dir) {
            let worktrees_base = layout.repo_root.join(&worktrees_dir);
            if worktrees_base.is_dir()
                && fs::read_dir(&worktrees_base).is_ok_and(|mut entries| entries.next().is_none())
            {
                let _ = fs::remove_dir(&worktrees_base);
            }
        }

        removed.sort();
        Ok(removed)
    }

    fn resolve_layout(&self) -> Result<RepoLayout, GitError> {
        let (repo, workspace_prefix) = discover_repo(&self.root)?;
        let repo_root = repo
            .workdir()
            .ok_or_else(|| GitError::NotARepository {
                path: self.root.clone(),
            })?
            .to_path_buf();
        Ok(RepoLayout {
            repo_root,
            workspace_prefix,
        })
    }
}

/// Validates a session identifier against `^[a-zA-Z0-9_-]{1,64}$`.
///
/// Rejects empty strings, strings longer than 64 bytes, path separators (`/`, `\`),
/// `..`, whitespace, and any non-ASCII or punctuation characters.
///
/// # Errors
///
/// Returns [`GitError::InvalidSessionId`] when validation fails.
pub fn validate_session_id(session_id: &str) -> Result<(), GitError> {
    if session_id.is_empty() {
        return Err(GitError::InvalidSessionId {
            session_id: session_id.to_owned(),
            reason: "session ID must not be empty".to_owned(),
        });
    }
    if session_id.len() > MAX_SESSION_ID_LEN {
        return Err(GitError::InvalidSessionId {
            session_id: session_id.to_owned(),
            reason: format!(
                "session ID length {} exceeds maximum of {MAX_SESSION_ID_LEN}",
                session_id.len()
            ),
        });
    }
    if !session_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(GitError::InvalidSessionId {
            session_id: session_id.to_owned(),
            reason: "session ID may only contain ASCII letters, digits, '_' and '-'".to_owned(),
        });
    }
    Ok(())
}

/// Validates a workspace- or repo-relative path, rejecting empty paths, null bytes,
/// absolute paths (including Windows drive prefixes), and `..` traversal segments.
fn validate_relative_path(raw: &str) -> Result<String, GitError> {
    if raw.is_empty() {
        return Err(GitError::PathEscape {
            path: raw.to_owned(),
            reason: "path must not be empty".to_owned(),
        });
    }
    if raw.contains('\0') {
        return Err(GitError::PathEscape {
            path: raw.to_owned(),
            reason: "path must not contain null bytes".to_owned(),
        });
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(GitError::PathEscape {
            path: raw.to_owned(),
            reason: "absolute paths are not allowed".to_owned(),
        });
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(GitError::PathEscape {
            path: raw.to_owned(),
            reason: "absolute drive paths are not allowed".to_owned(),
        });
    }

    let replaced = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(GitError::PathEscape {
                path: raw.to_owned(),
                reason: "parent directory traversal ('..') is not allowed".to_owned(),
            });
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(GitError::PathEscape {
            path: raw.to_owned(),
            reason: "path resolves to root directory".to_owned(),
        });
    }
    Ok(parts.join("/"))
}

fn validate_single_segment(segment: &str) -> Result<(), GitError> {
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains('/')
        || segment.contains('\\')
        || segment.contains('\0')
    {
        return Err(GitError::PathEscape {
            path: segment.to_owned(),
            reason: "worktree directory name must be a single path segment".to_owned(),
        });
    }
    Ok(())
}

/// Rejects symlinks or resolved paths that escape `worktree_root`.
fn verify_contained_if_exists(worktree_root: &Path, repo_rel: &str) -> Result<(), GitError> {
    let candidate = worktree_root.join(repo_rel);
    if !candidate.exists() {
        return Ok(());
    }
    let canon_root = worktree_root
        .canonicalize()
        .map_err(|source| GitError::Io {
            path: worktree_root.to_path_buf(),
            source,
        })?;
    let canon_target = candidate.canonicalize().map_err(|source| GitError::Io {
        path: candidate.clone(),
        source,
    })?;
    if !canon_target.starts_with(&canon_root) {
        return Err(GitError::PathEscape {
            path: repo_rel.to_owned(),
            reason: "resolved path escapes worktree root".to_owned(),
        });
    }
    Ok(())
}

fn rev_parse_commit(dir: &Path, git_ref: &str) -> Result<String, GitError> {
    let spec = format!("{git_ref}^{{commit}}");
    let output = run_git_raw(dir, &["rev-parse", "--verify", &spec])?;
    if !output.status.success() {
        return Err(GitError::RefNotFound {
            git_ref: git_ref.to_owned(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn verify_cas(repo_root: &Path, expected: &str, actual: &str) -> Result<(), GitError> {
    if expected.eq_ignore_ascii_case(actual) {
        return Ok(());
    }
    // Resolve valid refs/abbreviated SHAs so callers can pass either full or short SHAs.
    if let Ok(resolved) = rev_parse_commit(repo_root, expected)
        && resolved.eq_ignore_ascii_case(actual)
    {
        return Ok(());
    }
    Err(GitError::StaleBaseSha {
        expected: expected.to_owned(),
        actual: actual.to_owned(),
    })
}

fn current_branch_name(dir: &Path) -> Option<String> {
    let out = run_git_raw(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if name.is_empty() || name == "HEAD" {
        None
    } else {
        Some(name)
    }
}

fn branch_exists(repo_root: &Path, branch: &str) -> Result<bool, GitError> {
    let ref_name = format!("refs/heads/{branch}");
    let out = run_git_raw(repo_root, &["show-ref", "--verify", "--quiet", &ref_name])?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        other => Err(GitError::GitCommand {
            args: vec![
                "show-ref".to_owned(),
                "--verify".to_owned(),
                "--quiet".to_owned(),
                ref_name,
            ],
            status: other,
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        }),
    }
}

fn merge_base_or_head(repo_root: &Path, head_sha: &str) -> String {
    let Ok(out) = run_git_raw(repo_root, &["merge-base", "HEAD", head_sha]) else {
        return head_sha.to_owned();
    };
    if out.status.success() {
        let mb = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !mb.is_empty() {
            return mb;
        }
    }
    head_sha.to_owned()
}

fn is_ancestor(repo_root: &Path, ancestor: &str, descendant: &str) -> bool {
    run_git_raw(
        repo_root,
        &["merge-base", "--is-ancestor", ancestor, descendant],
    )
    .is_ok_and(|out| out.status.success())
}

fn is_clean_worktree(worktree_path: &Path) -> bool {
    run_git_raw(worktree_path, &["status", "--porcelain"])
        .is_ok_and(|out| out.status.success() && out.stdout.is_empty())
}

fn format_commit_message_with_trailer(message: &str, session_id: &str) -> String {
    let trimmed = message.trim_end();
    let trailer_line = format!("{AGENT_SESSION_TRAILER}: {session_id}");
    if trimmed.lines().any(|line| line.trim() == trailer_line) {
        return trimmed.to_owned();
    }
    if trimmed.is_empty() {
        trailer_line
    } else {
        format!("{trimmed}\n\n{trailer_line}")
    }
}

fn compute_working_tree_diff(worktree_path: &Path) -> Result<String, GitError> {
    let mut diff = run_git(worktree_path, &["diff", "--no-color", "HEAD"])?;

    let untracked_out = run_git_raw(
        worktree_path,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?;
    if !untracked_out.status.success() {
        return Err(GitError::GitCommand {
            args: vec![
                "ls-files".to_owned(),
                "--others".to_owned(),
                "--exclude-standard".to_owned(),
                "-z".to_owned(),
            ],
            status: untracked_out.status.code(),
            stderr: String::from_utf8_lossy(&untracked_out.stderr)
                .trim()
                .to_owned(),
        });
    }

    let mut untracked: Vec<String> = untracked_out
        .stdout
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| normalize_posix_path(&String::from_utf8_lossy(slice)))
        .collect();
    untracked.sort();

    for rel in untracked {
        let out = run_git_raw(
            worktree_path,
            &["diff", "--no-color", "--no-index", "--", "/dev/null", &rel],
        )?;
        // `git diff --no-index` returns exit code 1 whenever files differ.
        if !matches!(out.status.code(), Some(0 | 1)) {
            return Err(GitError::GitCommand {
                args: vec![
                    "diff".to_owned(),
                    "--no-color".to_owned(),
                    "--no-index".to_owned(),
                    "--".to_owned(),
                    "/dev/null".to_owned(),
                    rel,
                ],
                status: out.status.code(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        let chunk = String::from_utf8_lossy(&out.stdout);
        if !chunk.is_empty() {
            if !diff.is_empty() && !diff.ends_with('\n') {
                diff.push('\n');
            }
            diff.push_str(&chunk);
        }
    }

    Ok(diff)
}

struct PorcelainWorktree {
    path: PathBuf,
    head: String,
    branch: Option<String>,
}

fn parse_worktree_porcelain(raw: &str) -> Vec<PorcelainWorktree> {
    let mut entries = Vec::new();
    let mut cur_path: Option<PathBuf> = None;
    let mut cur_head = String::new();
    let mut cur_branch: Option<String> = None;

    for line in raw.lines() {
        if line.is_empty() {
            if let Some(path) = cur_path.take() {
                entries.push(PorcelainWorktree {
                    path,
                    head: std::mem::take(&mut cur_head),
                    branch: cur_branch.take(),
                });
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("worktree ") {
            cur_path = Some(PathBuf::from(rest));
        } else if let Some(rest) = line.strip_prefix("HEAD ") {
            rest.clone_into(&mut cur_head);
        } else if let Some(rest) = line.strip_prefix("branch ") {
            let short = rest.strip_prefix("refs/heads/").unwrap_or(rest);
            cur_branch = Some(short.to_owned());
        }
    }

    if let Some(path) = cur_path {
        entries.push(PorcelainWorktree {
            path,
            head: cur_head,
            branch: cur_branch,
        });
    }

    entries
}
