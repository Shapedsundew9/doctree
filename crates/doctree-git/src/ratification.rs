//! Ratification integrity checker for CI governance (`doctree check-ratification`).
//!
//! Inspects the active branch name, commit trailers in `<base_ref>..HEAD`, and
//! item TOML diffs to ensure agent branches and `Doctree-Agent-Session:` commits
//! cannot create or modify protected human ratification fields or link approvals.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use doctree_core::{Item, Link, WorkspaceConfig, load_item_from_str};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::worktree::AGENT_SESSION_TRAILER;
use crate::{GitError, discover_repo, normalize_posix_path, run_git, run_git_raw};

/// Built-in item field paths always protected from agent ratification edits.
const CORE_PROTECTED_FIELDS: &[&str] = &[
    "review.reviewed_hash",
    "review.ratified_by",
    "review.ratified_at",
];

/// Non-item TOML manifests ignored during item diff inspection.
const NON_ITEM_MANIFESTS: &[&str] = &["doctree.toml", "doc.toml", "outline.toml"];

/// Minimal workspace configuration used purely to parse item TOML files into [`Item`].
const MINIMAL_CONFIG_TOML: &str =
    "[project]\nname = \"ratification-check\"\nschema_version = \"1.0\"\n";

/// Individual ratification integrity violation detected between `base_ref` and `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatificationViolation {
    /// Machine-readable rule identifier (e.g., `"agent_branch_ratification"`).
    pub rule: String,
    /// Repository-relative POSIX path to the offending item TOML file.
    pub file: String,
    /// Commit SHA associated with the violation, when attributed to a specific commit.
    pub commit_sha: Option<String>,
    /// Dotted field path that was unauthorizedly created or modified.
    pub field: String,
    /// Human-readable explanation of the violation.
    pub message: String,
}

/// Summary report returned by [`check_ratification_integrity`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatificationReport {
    /// Base Git ref requested by the caller.
    pub base_ref: String,
    /// Head ref inspected (always `"HEAD"`).
    pub head_ref: String,
    /// Active branch name (`"HEAD"` when detached).
    pub branch: String,
    /// Whether `branch` starts with the configured agent `branch_prefix`.
    pub is_agent_branch: bool,
    /// All detected ratification violations in deterministic order.
    pub violations: Vec<RatificationViolation>,
}

impl RatificationReport {
    /// Returns `true` when zero ratification violations were detected.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }
}

/// Context shared across ratification diff checks.
struct CheckContext<'a> {
    workdir: &'a Path,
    protected_fields: &'a BTreeSet<String>,
    parser_config: &'a WorkspaceConfig,
    seen_keys: BTreeSet<(String, String, Option<String>, String)>,
    violations: Vec<RatificationViolation>,
}

impl CheckContext<'_> {
    fn push_violation(
        &mut self,
        rule: &str,
        file: &str,
        commit_sha: Option<&str>,
        field: &str,
        message: String,
    ) {
        let key = (
            rule.to_owned(),
            file.to_owned(),
            commit_sha.map(str::to_owned),
            field.to_owned(),
        );
        if self.seen_keys.insert(key) {
            self.violations.push(RatificationViolation {
                rule: rule.to_owned(),
                file: file.to_owned(),
                commit_sha: commit_sha.map(str::to_owned),
                field: field.to_owned(),
                message,
            });
        }
    }

    fn inspect_agent_commits(&mut self, base_ref: &str) -> Result<(), GitError> {
        let agent_commits = find_agent_session_commits(self.workdir, base_ref)?;
        for commit_sha in &agent_commits {
            let changed = diff_tree_items(self.workdir, commit_sha)?;
            for entry in changed {
                let old_item = match &entry.old_path {
                    Some(old_path) => {
                        let parent_ref = format!("{commit_sha}^");
                        read_item_at_ref(self.workdir, &parent_ref, old_path, self.parser_config)?
                    }
                    None => None,
                };
                let Some(new_item) = read_item_at_ref(
                    self.workdir,
                    commit_sha,
                    &entry.new_path,
                    self.parser_config,
                )?
                else {
                    continue;
                };
                self.compare_items(
                    &entry.new_path,
                    old_item.as_ref(),
                    &new_item,
                    Some(commit_sha.as_str()),
                    "agent_trailer_ratification",
                );
            }
        }
        Ok(())
    }

    fn inspect_net_diff(&mut self, base_ref: &str, is_agent_branch: bool) -> Result<(), GitError> {
        let net_changed = diff_refs_items(self.workdir, base_ref, "HEAD")?;
        let reported_by_trailer: BTreeSet<(String, String)> = self
            .violations
            .iter()
            .map(|v| (v.file.clone(), v.field.clone()))
            .collect();

        for entry in net_changed {
            let old_item = match &entry.old_path {
                Some(old_path) => {
                    read_item_at_ref(self.workdir, base_ref, old_path, self.parser_config)?
                }
                None => None,
            };
            let Some(new_item) =
                read_item_at_ref(self.workdir, "HEAD", &entry.new_path, self.parser_config)?
            else {
                continue;
            };

            if is_agent_branch {
                let start = self.violations.len();
                self.compare_items(
                    &entry.new_path,
                    old_item.as_ref(),
                    &new_item,
                    None,
                    "agent_branch_ratification",
                );
                self.drop_duplicates_reported_by_trailer(start, &reported_by_trailer);
            }

            if old_item.is_none() && new_item.authorship.source_system.as_deref() == Some("mcp") {
                let start = self.violations.len();
                self.compare_items(
                    &entry.new_path,
                    None,
                    &new_item,
                    None,
                    "mcp_preratified_item",
                );
                self.drop_duplicates_reported_by_trailer(start, &reported_by_trailer);
            }
        }
        Ok(())
    }

    fn drop_duplicates_reported_by_trailer(
        &mut self,
        start: usize,
        reported: &BTreeSet<(String, String)>,
    ) {
        let mut idx = start;
        while idx < self.violations.len() {
            let pair = (
                self.violations[idx].file.clone(),
                self.violations[idx].field.clone(),
            );
            if reported.contains(&pair) {
                self.violations.remove(idx);
            } else {
                idx += 1;
            }
        }
    }

    fn compare_items(
        &mut self,
        file: &str,
        old_item: Option<&Item>,
        new_item: &Item,
        commit_sha: Option<&str>,
        rule: &str,
    ) {
        let Ok(new_val) = serde_json::to_value(new_item) else {
            return;
        };
        let old_val = old_item.and_then(|item| serde_json::to_value(item).ok());

        for field in self.protected_fields {
            let new_f = json_get_path(&new_val, field).filter(|v| !v.is_null());
            match &old_val {
                None if new_f.is_some() => {
                    let msg =
                        format!("unauthorized creation of protected field '{field}' in '{file}'");
                    self.push_violation(rule, file, commit_sha, field, msg);
                }
                Some(old_v) => {
                    let old_f = json_get_path(old_v, field).filter(|v| !v.is_null());
                    if old_f != new_f {
                        let msg = format!(
                            "unauthorized modification of protected field '{field}' in '{file}'"
                        );
                        self.push_violation(rule, file, commit_sha, field, msg);
                    }
                }
                None => {}
            }
        }

        self.compare_links(file, old_item, new_item, commit_sha, rule);
    }

    fn compare_links(
        &mut self,
        file: &str,
        old_item: Option<&Item>,
        new_item: &Item,
        commit_sha: Option<&str>,
        rule: &str,
    ) {
        let mut old_links: BTreeMap<(&str, &str), Vec<&Link>> = BTreeMap::new();
        if let Some(old) = old_item {
            for link in &old.links {
                old_links
                    .entry((link.relation.as_str(), link.target.as_str()))
                    .or_default()
                    .push(link);
            }
        }

        let mut used_indices: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for new_link in &new_item.links {
            let edge_key = (new_link.relation.as_str(), new_link.target.as_str());
            let matched_old = old_links.get(&edge_key).and_then(|list| {
                let idx = used_indices.entry(edge_key).or_insert(0);
                let found = list.get(*idx).copied();
                *idx += 1;
                found
            });

            if let Some(old_link) = matched_old {
                for (field, old_val, new_val) in [
                    (
                        "links.reviewed_by",
                        &old_link.reviewed_by,
                        &new_link.reviewed_by,
                    ),
                    (
                        "links.reviewed_at",
                        &old_link.reviewed_at,
                        &new_link.reviewed_at,
                    ),
                    (
                        "links.target_hash",
                        &old_link.target_hash,
                        &new_link.target_hash,
                    ),
                ] {
                    if old_val != new_val {
                        let msg = format!(
                            "unauthorized change to {field} on link {} -> {} ({})",
                            new_item.id, new_link.target, new_link.relation
                        );
                        self.push_violation(rule, file, commit_sha, field, msg);
                    }
                }
            } else {
                for (field, val) in [
                    ("links.reviewed_by", &new_link.reviewed_by),
                    ("links.reviewed_at", &new_link.reviewed_at),
                ] {
                    if val.is_some() {
                        let msg = format!(
                            "unauthorized {field} on newly added link {} -> {} ({})",
                            new_item.id, new_link.target, new_link.relation
                        );
                        self.push_violation(rule, file, commit_sha, field, msg);
                    }
                }
            }
        }
    }
}

/// Checks ratification integrity across `<base_ref>..HEAD`.
///
/// Flags unauthorized changes when:
/// - The active branch starts with `branch_prefix` and the net diff `<base_ref>..HEAD`
///   creates or modifies any protected field or link approval field;
/// - Any commit in `<base_ref>..HEAD` carrying a `Doctree-Agent-Session:` trailer
///   creates or modifies any protected field or link approval field;
/// - Any newly added item in `<base_ref>..HEAD` sets `authorship.source_system = "mcp"`
///   and already populates protected ratification fields (`review.reviewed_hash`,
///   `review.ratified_by`, `review.ratified_at`, or any entry in `forbidden_fields`)
///   or link approval fields (`reviewed_by`, `reviewed_at`).
///
/// Clean human-branch ratification commits without agent trailers are permitted.
///
/// # Errors
///
/// Returns [`GitError`] if no Git repository is found, `base_ref` cannot be resolved,
/// running read-only `git` commands fails, or a changed item TOML file fails to parse.
pub fn check_ratification_integrity(
    repo_root: &Path,
    base_ref: &str,
    branch_prefix: &str,
    forbidden_fields: &[String],
) -> Result<RatificationReport, GitError> {
    let (repo, _prefix) = discover_repo(repo_root)?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| GitError::NotARepository {
            path: repo_root.to_path_buf(),
        })?
        .to_path_buf();

    verify_ref_exists(&workdir, base_ref)?;
    verify_ref_exists(&workdir, "HEAD")?;

    let branch = run_git(&workdir, &["rev-parse", "--abbrev-ref", "HEAD"])?
        .trim()
        .to_owned();
    let is_agent_branch = !branch_prefix.is_empty() && branch.starts_with(branch_prefix);

    let protected_fields = collect_protected_fields(forbidden_fields);
    let parser_config =
        WorkspaceConfig::from_toml_str(MINIMAL_CONFIG_TOML, Path::new("doctree.toml"))?;

    let mut ctx = CheckContext {
        workdir: &workdir,
        protected_fields: &protected_fields,
        parser_config: &parser_config,
        seen_keys: BTreeSet::new(),
        violations: Vec::new(),
    };
    ctx.inspect_agent_commits(base_ref)?;
    ctx.inspect_net_diff(base_ref, is_agent_branch)?;

    let mut violations = ctx.violations;
    violations.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.field.cmp(&b.field))
            .then_with(|| a.rule.cmp(&b.rule))
            .then_with(|| a.commit_sha.cmp(&b.commit_sha))
    });

    Ok(RatificationReport {
        base_ref: base_ref.to_owned(),
        head_ref: "HEAD".to_owned(),
        branch,
        is_agent_branch,
        violations,
    })
}

fn collect_protected_fields(extra: &[String]) -> BTreeSet<String> {
    let mut fields = BTreeSet::new();
    for field in CORE_PROTECTED_FIELDS {
        fields.insert((*field).to_owned());
    }
    for field in extra {
        let trimmed = field.trim();
        if !trimmed.is_empty() {
            fields.insert(trimmed.to_owned());
        }
    }
    fields
}

fn verify_ref_exists(workdir: &Path, git_ref: &str) -> Result<(), GitError> {
    let spec = format!("{git_ref}^{{commit}}");
    let out = run_git_raw(workdir, &["rev-parse", "--verify", &spec])?;
    if !out.status.success() {
        return Err(GitError::RefNotFound {
            git_ref: git_ref.to_owned(),
            message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }
    Ok(())
}

/// Returns commit SHAs in `<base_ref>..HEAD` carrying a `Doctree-Agent-Session:` trailer.
fn find_agent_session_commits(workdir: &Path, base_ref: &str) -> Result<Vec<String>, GitError> {
    let range = format!("{base_ref}..HEAD");
    let format_arg =
        format!("--format=%x1e%H%x1f%(trailers:key={AGENT_SESSION_TRAILER},valueonly=true)");
    let raw = run_git(workdir, &["log", &range, &format_arg])?;

    let mut commits = Vec::new();
    for record in raw.split('\x1e') {
        let trimmed = record.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((sha, trailer_val)) = trimmed.split_once('\x1f') else {
            continue;
        };
        if !trailer_val.trim().is_empty() {
            commits.push(sha.trim().to_owned());
        }
    }
    Ok(commits)
}

#[derive(Debug)]
struct ChangedItem {
    old_path: Option<String>,
    new_path: String,
}

fn diff_refs_items(
    workdir: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<Vec<ChangedItem>, GitError> {
    let raw = run_git(
        workdir,
        &[
            "diff",
            "--name-status",
            "--find-renames",
            base_ref,
            head_ref,
        ],
    )?;
    Ok(parse_name_status(&raw))
}

fn diff_tree_items(workdir: &Path, commit_sha: &str) -> Result<Vec<ChangedItem>, GitError> {
    let raw = run_git(
        workdir,
        &[
            "diff-tree",
            "--no-commit-id",
            "--name-status",
            "--find-renames",
            "-r",
            "--root",
            commit_sha,
        ],
    )?;
    Ok(parse_name_status(&raw))
}

fn parse_name_status(raw: &str) -> Vec<ChangedItem> {
    let mut items = Vec::new();
    for line in raw.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 2 {
            continue;
        }
        let status = cols[0];
        if status.starts_with('R') && cols.len() >= 3 {
            let old_path = normalize_posix_path(cols[1]);
            let new_path = normalize_posix_path(cols[2]);
            if is_candidate_item_path(&new_path) {
                items.push(ChangedItem {
                    old_path: Some(old_path),
                    new_path,
                });
            }
        } else if status == "A" {
            let new_path = normalize_posix_path(cols[1]);
            if is_candidate_item_path(&new_path) {
                items.push(ChangedItem {
                    old_path: None,
                    new_path,
                });
            }
        } else if status == "M" || status.starts_with('C') {
            let path = normalize_posix_path(cols[cols.len() - 1]);
            if is_candidate_item_path(&path) {
                let old_path = if status == "M" {
                    Some(path.clone())
                } else {
                    None
                };
                items.push(ChangedItem {
                    old_path,
                    new_path: path,
                });
            }
        }
    }
    items
}

fn is_candidate_item_path(posix_path: &str) -> bool {
    if !Path::new(posix_path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
    {
        return false;
    }
    if let Some(file_name) = Path::new(posix_path).file_name().and_then(|n| n.to_str())
        && NON_ITEM_MANIFESTS.contains(&file_name)
    {
        return false;
    }
    posix_path.split('/').any(|seg| seg == "items")
}

fn read_item_at_ref(
    workdir: &Path,
    git_ref: &str,
    repo_rel_path: &str,
    parser_config: &WorkspaceConfig,
) -> Result<Option<Item>, GitError> {
    let spec = format!("{git_ref}:{repo_rel_path}");
    let out = run_git_raw(workdir, &["show", &spec])?;
    if !out.status.success() {
        return Ok(None);
    }
    let raw = String::from_utf8(out.stdout).map_err(|_| GitError::InvalidUtf8 {
        git_ref: git_ref.to_owned(),
        path: repo_rel_path.to_owned(),
    })?;
    let loaded = load_item_from_str("ratification", repo_rel_path, raw, parser_config)?;
    Ok(Some(loaded.item))
}

fn json_get_path<'a>(value: &'a Value, dotted_path: &str) -> Option<&'a Value> {
    let mut current = value;
    for segment in dotted_path.split('.') {
        if segment.is_empty() {
            return None;
        }
        current = current.get(segment)?;
    }
    Some(current)
}
