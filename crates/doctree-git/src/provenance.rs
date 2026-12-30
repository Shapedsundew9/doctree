//! Git HEAD resolution, single-pass commit provenance extraction, and working-tree digesting.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use gix::bstr::BStr;
use gix::hash::ObjectId;
use gix::objs::tree::EntryKind;
use gix::revision::walk::Sorting;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{GitError, join_repo_path, normalize_posix_path, resolve_commit, try_discover_repo};

/// Domain prefix for deterministic working-tree content digests.
const WORKING_TREE_DIGEST_DOMAIN: &str = "doctree-wt-v1";

/// Commit provenance summary for a single tracked workspace file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileProvenance {
    /// Full SHA-1 hex ID of the earliest commit touching this file.
    pub first_commit_sha: String,
    /// Full SHA-1 hex ID of the most recent commit touching this file.
    pub last_commit_sha: String,
    /// Commit timestamp of `last_commit_sha` formatted as ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`).
    pub last_commit_at: String,
    /// Committer identity of `last_commit_sha` (e.g., `"Name <email>"`).
    pub last_committer: String,
}

/// Resolves the full commit SHA of `HEAD` for the repository containing `repo_root`.
///
/// Returns `Ok(None)` gracefully when `repo_root` is not inside a Git repository
/// or when `HEAD` is unborn (no commits yet).
///
/// # Errors
///
/// Returns [`GitError::Discover`] or [`GitError::ObjectRead`] if a repository exists
/// but cannot be opened or its `HEAD` reference is corrupt.
pub fn head_commit_sha(repo_root: &Path) -> Result<Option<String>, GitError> {
    let Some((repo, _prefix)) = try_discover_repo(repo_root)? else {
        return Ok(None);
    };
    let head = repo.head().map_err(|err| GitError::ObjectRead {
        oid: "HEAD".to_owned(),
        message: err.to_string(),
    })?;
    if head.is_unborn() {
        return Ok(None);
    }
    let id = head
        .try_into_peeled_id()
        .map_err(|err| GitError::ObjectRead {
            oid: "HEAD".to_owned(),
            message: err.to_string(),
        })?;
    Ok(id.map(|oid| oid.to_string()))
}

/// Collects per-file Git provenance for `tracked_paths` by walking commit history once.
///
/// Paths in `tracked_paths` are interpreted relative to `repo_root` and normalized
/// to POSIX `/` separators. The returned map is keyed by those normalized workspace-relative
/// POSIX paths.
///
/// When `git_ref` is `None`, walks from `HEAD`. If `repo_root` is not inside a Git
/// repository or `HEAD` is unborn (and `git_ref` is `None`), returns an empty map.
///
/// # Errors
///
/// Returns [`GitError`] if `git_ref` cannot be resolved, repository discovery fails
/// (when `git_ref` is `Some`), or reading objects during history traversal fails.
pub fn collect_provenance(
    repo_root: &Path,
    git_ref: Option<&str>,
    tracked_paths: &[String],
) -> Result<BTreeMap<String, FileProvenance>, GitError> {
    if tracked_paths.is_empty() {
        return Ok(BTreeMap::new());
    }

    let discovered = try_discover_repo(repo_root)?;
    let (repo, repo_prefix) = match discovered {
        Some(pair) => pair,
        None if git_ref.is_none() => return Ok(BTreeMap::new()),
        None => {
            return Err(GitError::NotARepository {
                path: repo_root.to_path_buf(),
            });
        }
    };

    let Some(tip_id) = resolve_tip_commit_id(&repo, git_ref)? else {
        return Ok(BTreeMap::new());
    };

    let mut trie = PathTrie::default();
    for raw_path in tracked_paths {
        let ws_path = normalize_posix_path(raw_path);
        if ws_path.is_empty() {
            continue;
        }
        let repo_path = join_repo_path(&repo_prefix, &ws_path);
        trie.insert(&repo_path, ws_path);
    }

    if trie.is_empty() {
        return Ok(BTreeMap::new());
    }

    let mut result: BTreeMap<String, FileProvenance> = BTreeMap::new();
    let walk = repo
        .rev_walk([tip_id])
        .sorting(Sorting::DateOrder)
        .all()
        .map_err(|err| GitError::Walk {
            message: err.to_string(),
        })?;

    for step in walk {
        let info = step.map_err(|err| GitError::Walk {
            message: err.to_string(),
        })?;
        let commit = info.object().map_err(|err| GitError::ObjectRead {
            oid: info.id().to_string(),
            message: err.to_string(),
        })?;
        let commit_tree_id = commit
            .tree_id()
            .map_err(|err| GitError::ObjectRead {
                oid: commit.id().to_string(),
                message: err.to_string(),
            })?
            .detach();

        let parent_tree_ids = collect_parent_tree_ids(&repo, &commit)?;
        let touched = find_touched_leaves(&repo, commit_tree_id, &parent_tree_ids, &trie)?;
        if touched.is_empty() {
            continue;
        }

        let commit_sha = commit.id().to_string();
        let mut commit_meta: Option<(String, String)> = None;

        for (ws_keys, present_in_commit) in touched {
            for ws_key in ws_keys {
                if let Some(existing) = result.get_mut(ws_key) {
                    if present_in_commit {
                        existing.first_commit_sha.clone_from(&commit_sha);
                    }
                } else {
                    let (last_commit_at, last_committer) = if let Some(meta) = &commit_meta {
                        meta.clone()
                    } else {
                        let meta = extract_commit_meta(&commit)?;
                        commit_meta = Some(meta.clone());
                        meta
                    };
                    result.insert(
                        ws_key.clone(),
                        FileProvenance {
                            first_commit_sha: commit_sha.clone(),
                            last_commit_sha: commit_sha.clone(),
                            last_commit_at,
                            last_committer,
                        },
                    );
                }
            }
        }
    }

    Ok(result)
}

fn resolve_tip_commit_id(
    repo: &gix::Repository,
    git_ref: Option<&str>,
) -> Result<Option<ObjectId>, GitError> {
    if let Some(r) = git_ref {
        return Ok(Some(resolve_commit(repo, r)?.id().detach()));
    }
    let head = repo.head().map_err(|err| GitError::ObjectRead {
        oid: "HEAD".to_owned(),
        message: err.to_string(),
    })?;
    if head.is_unborn() {
        return Ok(None);
    }
    let id = head
        .try_into_peeled_id()
        .map_err(|err| GitError::ObjectRead {
            oid: "HEAD".to_owned(),
            message: err.to_string(),
        })?;
    Ok(id.map(gix::Id::detach))
}

/// Computes a deterministic SHA-256 digest over `tracked_paths` and their working-tree contents.
///
/// Paths are normalized to POSIX `/` separators, deduplicated, and sorted before
/// hashing so input ordering does not affect the output. Missing files are encoded
/// distinctly (`"M"`) so deletions change the digest instead of failing.
///
/// Formatted as `sha256:<64-lowercase-hex>`.
///
/// # Errors
///
/// Returns [`GitError::Io`] on filesystem errors other than [`ErrorKind::NotFound`].
pub fn working_tree_digest(repo_root: &Path, tracked_paths: &[String]) -> Result<String, GitError> {
    let sorted_paths: BTreeSet<String> = tracked_paths
        .iter()
        .map(|p| normalize_posix_path(p))
        .filter(|p| !p.is_empty())
        .collect();

    let mut hasher = Sha256::new();
    hasher.update(WORKING_TREE_DIGEST_DOMAIN.as_bytes());
    hasher.update(b"\n");

    for posix_path in sorted_paths {
        hasher.update(posix_path.as_bytes());
        hasher.update(b"\0");

        let abs_path = repo_root.join(&posix_path);
        match fs::read(&abs_path) {
            Ok(bytes) => {
                hasher.update(b"F");
                hasher.update((bytes.len() as u64).to_be_bytes());
                hasher.update(&bytes);
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                hasher.update(b"M");
            }
            Err(source) => {
                return Err(GitError::Io {
                    path: abs_path,
                    source,
                });
            }
        }
    }

    let digest = hasher.finalize();
    Ok(format!("sha256:{}", hex_lower(&digest)))
}

fn collect_parent_tree_ids(
    repo: &gix::Repository,
    commit: &gix::Commit<'_>,
) -> Result<Vec<ObjectId>, GitError> {
    let mut tree_ids = Vec::new();
    for parent_id in commit.parent_ids() {
        let parent_commit = repo
            .find_commit(parent_id)
            .map_err(|err| GitError::ObjectRead {
                oid: parent_id.to_string(),
                message: err.to_string(),
            })?;
        let parent_tree_id = parent_commit
            .tree_id()
            .map_err(|err| GitError::ObjectRead {
                oid: parent_id.to_string(),
                message: err.to_string(),
            })?
            .detach();
        tree_ids.push(parent_tree_id);
    }
    Ok(tree_ids)
}

#[derive(Default)]
struct PathTrie {
    /// Workspace-relative POSIX keys mapped to this exact file path (non-empty for leaves).
    leaf_keys: Vec<String>,
    /// Child directory/file segments in deterministic order.
    children: BTreeMap<String, PathTrie>,
}

impl PathTrie {
    fn insert(&mut self, repo_path: &str, ws_key: String) {
        let mut node = self;
        for segment in repo_path.split('/').filter(|s| !s.is_empty()) {
            node = node.children.entry(segment.to_owned()).or_default();
        }
        if !node.leaf_keys.contains(&ws_key) {
            node.leaf_keys.push(ws_key);
        }
    }

    fn is_empty(&self) -> bool {
        self.leaf_keys.is_empty() && self.children.is_empty()
    }
}

/// Returns `(workspace_keys, present_in_commit)` for every tracked leaf changed in `commit_tree_id`.
fn find_touched_leaves<'a>(
    repo: &gix::Repository,
    commit_tree_id: ObjectId,
    parent_tree_ids: &[ObjectId],
    trie: &'a PathTrie,
) -> Result<Vec<(&'a [String], bool)>, GitError> {
    let mut out = Vec::new();

    match parent_tree_ids {
        [] => {
            collect_present_leaves(repo, commit_tree_id, trie, &mut out)?;
        }
        [parent_id] => {
            diff_trie_trees(repo, Some(commit_tree_id), Some(*parent_id), trie, &mut out)?;
        }
        [first_parent, rest_parents @ ..] => {
            let mut candidates: Vec<(String, &'a [String], Option<ObjectId>)> = Vec::new();
            diff_trie_with_paths(
                repo,
                Some(commit_tree_id),
                Some(*first_parent),
                trie,
                "",
                &mut candidates,
            )?;

            if candidates.is_empty() {
                return Ok(out);
            }

            let mut other_trees = Vec::with_capacity(rest_parents.len());
            for pid in rest_parents {
                other_trees.push(repo.find_tree(*pid).map_err(|err| GitError::ObjectRead {
                    oid: pid.to_string(),
                    message: err.to_string(),
                })?);
            }

            for (repo_path, ws_keys, child_oid) in candidates {
                let mut differs_from_all = true;
                for ptree in &other_trees {
                    let p_oid = ptree
                        .lookup_entry_by_path(Path::new(&repo_path))
                        .map_err(|err| GitError::ObjectRead {
                            oid: ptree.id().to_string(),
                            message: err.to_string(),
                        })?
                        .map(|e| e.object_id());
                    if p_oid == child_oid {
                        differs_from_all = false;
                        break;
                    }
                }
                if differs_from_all {
                    out.push((ws_keys, child_oid.is_some()));
                }
            }
        }
    }

    Ok(out)
}

fn collect_present_leaves<'a>(
    repo: &gix::Repository,
    tree_id: ObjectId,
    trie: &'a PathTrie,
    out: &mut Vec<(&'a [String], bool)>,
) -> Result<(), GitError> {
    let git_tree = repo
        .find_tree(tree_id)
        .map_err(|err| GitError::ObjectRead {
            oid: tree_id.to_string(),
            message: err.to_string(),
        })?;
    let decoded = git_tree.decode().map_err(|err| GitError::ObjectRead {
        oid: tree_id.to_string(),
        message: err.to_string(),
    })?;

    for (seg, sub_trie) in &trie.children {
        let Some(entry) = decoded
            .entries
            .iter()
            .find(|e| e.filename == BStr::new(seg.as_bytes()))
        else {
            continue;
        };
        if !sub_trie.leaf_keys.is_empty() && entry.mode.kind() != EntryKind::Tree {
            out.push((&sub_trie.leaf_keys, true));
        }
        if !sub_trie.children.is_empty() && entry.mode.kind() == EntryKind::Tree {
            collect_present_leaves(repo, entry.oid.to_owned(), sub_trie, out)?;
        }
    }
    Ok(())
}

fn diff_trie_trees<'a>(
    repo: &gix::Repository,
    child_tree_id: Option<ObjectId>,
    parent_tree_id: Option<ObjectId>,
    trie: &'a PathTrie,
    out: &mut Vec<(&'a [String], bool)>,
) -> Result<(), GitError> {
    if child_tree_id == parent_tree_id {
        return Ok(());
    }

    let child_tree = match child_tree_id {
        Some(id) => Some(repo.find_tree(id).map_err(|err| GitError::ObjectRead {
            oid: id.to_string(),
            message: err.to_string(),
        })?),
        None => None,
    };
    let parent_tree = match parent_tree_id {
        Some(id) => Some(repo.find_tree(id).map_err(|err| GitError::ObjectRead {
            oid: id.to_string(),
            message: err.to_string(),
        })?),
        None => None,
    };

    let child_decoded = child_tree
        .as_ref()
        .map(gix::Tree::decode)
        .transpose()
        .map_err(|err| GitError::ObjectRead {
            oid: child_tree_id.map_or_else(String::new, |id| id.to_string()),
            message: err.to_string(),
        })?;
    let parent_decoded = parent_tree
        .as_ref()
        .map(gix::Tree::decode)
        .transpose()
        .map_err(|err| GitError::ObjectRead {
            oid: parent_tree_id.map_or_else(String::new, |id| id.to_string()),
            message: err.to_string(),
        })?;

    for (seg, sub_trie) in &trie.children {
        let name = BStr::new(seg.as_bytes());
        let child_entry = child_decoded
            .as_ref()
            .and_then(|t| t.entries.iter().find(|e| e.filename == name));
        let parent_entry = parent_decoded
            .as_ref()
            .and_then(|t| t.entries.iter().find(|e| e.filename == name));

        let c_oid = child_entry.map(|e| e.oid.to_owned());
        let p_oid = parent_entry.map(|e| e.oid.to_owned());
        if c_oid == p_oid {
            continue;
        }

        if !sub_trie.leaf_keys.is_empty() {
            let c_file_oid = child_entry
                .filter(|e| e.mode.kind() != EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            let p_file_oid = parent_entry
                .filter(|e| e.mode.kind() != EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            if c_file_oid != p_file_oid {
                out.push((&sub_trie.leaf_keys, c_file_oid.is_some()));
            }
        }

        if !sub_trie.children.is_empty() {
            let c_sub = child_entry
                .filter(|e| e.mode.kind() == EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            let p_sub = parent_entry
                .filter(|e| e.mode.kind() == EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            diff_trie_trees(repo, c_sub, p_sub, sub_trie, out)?;
        }
    }

    Ok(())
}

fn diff_trie_with_paths<'a>(
    repo: &gix::Repository,
    child_tree_id: Option<ObjectId>,
    parent_tree_id: Option<ObjectId>,
    trie: &'a PathTrie,
    prefix: &str,
    out: &mut Vec<(String, &'a [String], Option<ObjectId>)>,
) -> Result<(), GitError> {
    if child_tree_id == parent_tree_id {
        return Ok(());
    }

    let child_tree = match child_tree_id {
        Some(id) => Some(repo.find_tree(id).map_err(|err| GitError::ObjectRead {
            oid: id.to_string(),
            message: err.to_string(),
        })?),
        None => None,
    };
    let parent_tree = match parent_tree_id {
        Some(id) => Some(repo.find_tree(id).map_err(|err| GitError::ObjectRead {
            oid: id.to_string(),
            message: err.to_string(),
        })?),
        None => None,
    };

    let child_decoded = child_tree
        .as_ref()
        .map(gix::Tree::decode)
        .transpose()
        .map_err(|err| GitError::ObjectRead {
            oid: child_tree_id.map_or_else(String::new, |id| id.to_string()),
            message: err.to_string(),
        })?;
    let parent_decoded = parent_tree
        .as_ref()
        .map(gix::Tree::decode)
        .transpose()
        .map_err(|err| GitError::ObjectRead {
            oid: parent_tree_id.map_or_else(String::new, |id| id.to_string()),
            message: err.to_string(),
        })?;

    for (seg, sub_trie) in &trie.children {
        let name = BStr::new(seg.as_bytes());
        let child_entry = child_decoded
            .as_ref()
            .and_then(|t| t.entries.iter().find(|e| e.filename == name));
        let parent_entry = parent_decoded
            .as_ref()
            .and_then(|t| t.entries.iter().find(|e| e.filename == name));

        let c_oid = child_entry.map(|e| e.oid.to_owned());
        let p_oid = parent_entry.map(|e| e.oid.to_owned());
        if c_oid == p_oid {
            continue;
        }

        let path = if prefix.is_empty() {
            seg.clone()
        } else {
            format!("{prefix}/{seg}")
        };

        if !sub_trie.leaf_keys.is_empty() {
            let c_file_oid = child_entry
                .filter(|e| e.mode.kind() != EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            let p_file_oid = parent_entry
                .filter(|e| e.mode.kind() != EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            if c_file_oid != p_file_oid {
                out.push((path.clone(), &sub_trie.leaf_keys, c_file_oid));
            }
        }

        if !sub_trie.children.is_empty() {
            let c_sub = child_entry
                .filter(|e| e.mode.kind() == EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            let p_sub = parent_entry
                .filter(|e| e.mode.kind() == EntryKind::Tree)
                .map(|e| e.oid.to_owned());
            diff_trie_with_paths(repo, c_sub, p_sub, sub_trie, &path, out)?;
        }
    }

    Ok(())
}

fn extract_commit_meta(commit: &gix::Commit<'_>) -> Result<(String, String), GitError> {
    let time = commit.time().map_err(|err| GitError::ObjectRead {
        oid: commit.id().to_string(),
        message: err.to_string(),
    })?;
    let committer = commit.committer().map_err(|err| GitError::ObjectRead {
        oid: commit.id().to_string(),
        message: err.to_string(),
    })?;
    let trimmed = committer.trim();
    let name = String::from_utf8_lossy(trimmed.name.as_ref());
    let email = String::from_utf8_lossy(trimmed.email.as_ref());
    let formatted_committer = if email.is_empty() {
        name.into_owned()
    } else {
        format!("{name} <{email}>")
    };
    Ok((format_time_utc(time.seconds), formatted_committer))
}

/// Formats a Unix epoch timestamp (seconds) as ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`)
/// using Howard Hinnant's civil-from-days algorithm.
fn format_time_utc(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);

    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::format_time_utc;

    #[test]
    fn format_time_utc_known_epochs() {
        assert_eq!(format_time_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_time_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_time_utc(1_767_225_599), "2025-12-31T23:59:59Z");
        assert_eq!(format_time_utc(1_709_164_800), "2024-02-29T00:00:00Z");
    }
}
