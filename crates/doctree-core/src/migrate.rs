//! Idempotent item schema migration framework (`doctree migrate`).
//!
//! Version `"1.0"` is the baseline schema version and validates all workspace
//! files as a canonical no-op. Future schema upgrades (e.g., `"1.0" -> "1.1"`
//! or `"1.1" -> "2.0"`) register [`MigrationStep`] transforms in
//! [`MIGRATION_STEPS`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::DoctreeError;
use crate::format::format_item_toml;
use crate::model::Item;
use crate::workspace::load_workspace;

/// Baseline item schema version supported without transformation.
pub const BASE_SCHEMA_VERSION: &str = "1.0";

/// Function signature for a single-step item schema migration transform.
///
/// Implementations mutate `item` in place and return `Ok(true)` if any field
/// was changed (the caller always updates `item.schema_version` to the step's
/// `to_version`).
pub type MigrationStepFn = fn(&mut Item) -> Result<bool, DoctreeError>;

/// Registered single-step migration between adjacent schema versions.
#[derive(Debug, Clone, Copy)]
pub struct MigrationStep {
    /// Source schema version matched by this step (e.g., `"1.0"`).
    pub from_version: &'static str,
    /// Target schema version produced by this step (e.g., `"1.1"`).
    pub to_version: &'static str,
    /// Transform applied to each item being upgraded.
    pub apply: MigrationStepFn,
}

/// Ordered registry of built-in schema migration steps.
///
/// Add future `"1.0" -> "1.1"` or `"1.0" -> "2.0"` transforms here to extend
/// `doctree migrate` without changing CLI or orchestration code.
pub const MIGRATION_STEPS: &[MigrationStep] = &[];

/// Summary report returned by [`migrate_workspace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    /// Target schema version requested for migration.
    pub target_version: String,
    /// Total number of item files checked across the workspace.
    pub items_checked: usize,
    /// Number of items migrated to `target_version`.
    pub items_migrated: usize,
    /// Workspace-relative POSIX paths of files changed (or that would change under `dry_run`).
    pub files_changed: Vec<String>,
    /// Whether filesystem writes were skipped.
    pub dry_run: bool,
}

/// Validates and migrates a workspace rooted at `root` to `target_version`.
///
/// Migration is strictly idempotent: running against a workspace already at
/// `target_version` validates all files and reports zero migrations and zero
/// changed files. When `dry_run` is `true`, no files are written to disk.
///
/// # Errors
///
/// Returns [`DoctreeError`] if `target_version` is unsupported, the workspace
/// fails strict loading/validation, no migration path exists from an item's
/// `schema_version` to `target_version`, a migration transform fails, or
/// writing a migrated file fails.
pub fn migrate_workspace(
    root: impl AsRef<Path>,
    target_version: &str,
    dry_run: bool,
) -> Result<MigrationReport, DoctreeError> {
    migrate_workspace_with_steps(root.as_ref(), target_version, dry_run, MIGRATION_STEPS)
}

fn migrate_workspace_with_steps(
    root: &Path,
    target_version: &str,
    dry_run: bool,
    steps: &[MigrationStep],
) -> Result<MigrationReport, DoctreeError> {
    let supported = supported_versions(steps);
    if !supported.contains(target_version) {
        let allowed: Vec<&str> = supported.iter().map(String::as_str).collect();
        return Err(DoctreeError::InvalidConfig {
            message: format!(
                "unsupported migration target version '{target_version}'; supported versions: {}",
                allowed.join(", ")
            ),
        });
    }

    let ws = load_workspace(root)?;

    // Ensure workspace-level schema version is already at target or reachable.
    if ws.config.project.schema_version != target_version
        && find_migration_path(&ws.config.project.schema_version, target_version, steps).is_none()
    {
        return Err(DoctreeError::InvalidConfig {
            message: format!(
                "no migration path from workspace schema_version '{}' to '{target_version}'",
                ws.config.project.schema_version
            ),
        });
    }

    let mut items_checked = 0usize;
    let mut items_migrated = 0usize;
    let mut files_changed = Vec::new();

    for doc in ws.documents.values() {
        for loaded in &doc.items {
            items_checked += 1;

            if loaded.item.schema_version == target_version {
                continue;
            }

            let Some(path) =
                find_migration_path(&loaded.item.schema_version, target_version, steps)
            else {
                return Err(DoctreeError::InvalidConfig {
                    message: format!(
                        "no migration path from schema_version '{}' to '{target_version}' for item '{}' ({})",
                        loaded.item.schema_version,
                        loaded.item.id,
                        loaded.source_path_posix()
                    ),
                });
            };

            let mut item = loaded.item.clone();
            for step in path {
                let _ = (step.apply)(&mut item)?;
                step.to_version.clone_into(&mut item.schema_version);
            }

            items_migrated += 1;
            let formatted = format_item_toml(&item, loaded.schema_directive.as_deref());
            if formatted != loaded.raw {
                let rel = loaded.source_path_posix();
                files_changed.push(rel);
                if !dry_run {
                    let abs_path = ws.root.join(&loaded.source_path);
                    fs::write(&abs_path, formatted).map_err(|source| DoctreeError::Io {
                        path: abs_path,
                        source,
                    })?;
                }
            }
        }
    }

    files_changed.sort();

    Ok(MigrationReport {
        target_version: target_version.to_owned(),
        items_checked,
        items_migrated,
        files_changed,
        dry_run,
    })
}

fn supported_versions(steps: &[MigrationStep]) -> BTreeSet<String> {
    let mut versions = BTreeSet::new();
    versions.insert(BASE_SCHEMA_VERSION.to_owned());
    for step in steps {
        versions.insert(step.from_version.to_owned());
        versions.insert(step.to_version.to_owned());
    }
    versions
}

/// Computes the shortest ordered chain of migration steps from `from` to `to`.
fn find_migration_path<'a>(
    from: &str,
    to: &str,
    steps: &'a [MigrationStep],
) -> Option<Vec<&'a MigrationStep>> {
    if from == to {
        return Some(Vec::new());
    }

    let mut adjacency: BTreeMap<&str, Vec<&'a MigrationStep>> = BTreeMap::new();
    for step in steps {
        adjacency.entry(step.from_version).or_default().push(step);
    }

    let mut queue: VecDeque<(&str, Vec<&'a MigrationStep>)> = VecDeque::new();
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    queue.push_back((from, Vec::new()));
    visited.insert(from);

    while let Some((current, path)) = queue.pop_front() {
        let Some(edges) = adjacency.get(current) else {
            continue;
        };
        for step in edges {
            if !visited.insert(step.to_version) {
                continue;
            }
            let mut next_path = path.clone();
            next_path.push(*step);
            if step.to_version == to {
                return Some(next_path);
            }
            queue.push_back((step.to_version, next_path));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Authorship, ItemKind, ItemStatus};

    fn make_item(schema_version: &str, id: &str) -> Item {
        Item {
            schema_version: schema_version.to_owned(),
            id: id.to_owned(),
            doc: "spec".to_owned(),
            kind: ItemKind::Requirement,
            status: ItemStatus::Draft,
            title: "Sample".to_owned(),
            statement: "The system shall behave deterministically.".to_owned(),
            normative_notes: None,
            rationale: None,
            notes: None,
            tags: Vec::new(),
            review: None,
            authorship: Authorship {
                origin_author: "@alice".to_owned(),
                contributors: Vec::new(),
                source_system: Some("human".to_owned()),
            },
            provenance: Vec::new(),
            links: Vec::new(),
            lifecycle: None,
            meta: None,
            ext: BTreeMap::new(),
        }
    }

    fn write_minimal_workspace(dir: &Path, item_version: &str) -> std::path::PathBuf {
        let config = r#"[project]
name = "migrate-test"
schema_version = "1.0"

[documents.spec]
path = "docs/spec"
prefix = "SP"
"#;
        let outline = r#"schema_version = "1.0"
doc = "spec"
title = "Spec"

[[nodes]]
id = "sec-1"
kind = "section"
title = "Core"
items = ["SP-3F9A2K7M"]
"#;
        let item_path = dir.join("docs/spec/items/3F/SP-3F9A2K7M.toml");
        fs::create_dir_all(item_path.parent().unwrap()).unwrap();
        fs::write(dir.join("doctree.toml"), config).unwrap();
        fs::write(dir.join("docs/spec/outline.toml"), outline).unwrap();
        let raw_item = format_item_toml(
            &make_item(item_version, "SP-3F9A2K7M"),
            Some("#:schema ../../../../.doctree/schemas/core-item.v1.schema.json"),
        );
        fs::write(&item_path, raw_item).unwrap();
        item_path
    }

    #[allow(clippy::unnecessary_wraps)]
    fn step_1_0_to_1_1(item: &mut Item) -> Result<bool, DoctreeError> {
        if !item.tags.iter().any(|t| t == "migrated-1.1") {
            item.tags.push("migrated-1.1".to_owned());
            return Ok(true);
        }
        Ok(false)
    }

    #[allow(clippy::unnecessary_wraps)]
    fn step_1_1_to_2_0(item: &mut Item) -> Result<bool, DoctreeError> {
        if item.notes.is_none() {
            item.notes = Some("upgraded to v2.0".to_owned());
            return Ok(true);
        }
        Ok(false)
    }

    #[test]
    fn migrate_v1_0_is_idempotent_noop() {
        let tmp = tempfile::tempdir().unwrap();
        let item_path = write_minimal_workspace(tmp.path(), "1.0");
        let before = fs::read_to_string(&item_path).unwrap();

        let report_dry = migrate_workspace(tmp.path(), "1.0", true).unwrap();
        assert_eq!(report_dry.target_version, "1.0");
        assert_eq!(report_dry.items_checked, 1);
        assert_eq!(report_dry.items_migrated, 0);
        assert_eq!(report_dry.files_changed, Vec::<String>::new());
        assert!(report_dry.dry_run);

        let report = migrate_workspace(tmp.path(), "1.0", false).unwrap();
        assert_eq!(report.items_checked, 1);
        assert_eq!(report.items_migrated, 0);
        assert_eq!(report.files_changed, Vec::<String>::new());
        assert!(!report.dry_run);

        let after = fs::read_to_string(&item_path).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn migrate_rejects_unsupported_target_version() {
        let tmp = tempfile::tempdir().unwrap();
        write_minimal_workspace(tmp.path(), "1.0");

        let err = migrate_workspace(tmp.path(), "9.9", false).unwrap_err();
        assert!(
            err.to_string().contains("unsupported migration target"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn migrate_multi_step_registry_hook_and_dry_run() {
        let tmp = tempfile::tempdir().unwrap();
        let item_path = write_minimal_workspace(tmp.path(), "1.0");
        let original = fs::read_to_string(&item_path).unwrap();

        let steps = [
            MigrationStep {
                from_version: "1.0",
                to_version: "1.1",
                apply: step_1_0_to_1_1,
            },
            MigrationStep {
                from_version: "1.1",
                to_version: "2.0",
                apply: step_1_1_to_2_0,
            },
        ];

        // Dry run reports change without modifying disk.
        let dry = migrate_workspace_with_steps(tmp.path(), "2.0", true, &steps).unwrap();
        assert_eq!(dry.items_checked, 1);
        assert_eq!(dry.items_migrated, 1);
        assert_eq!(
            dry.files_changed,
            vec!["docs/spec/items/3F/SP-3F9A2K7M.toml"]
        );
        assert!(dry.dry_run);
        assert_eq!(fs::read_to_string(&item_path).unwrap(), original);

        // Actual run migrates through 1.0 -> 1.1 -> 2.0 and preserves #:schema directive.
        let applied = migrate_workspace_with_steps(tmp.path(), "2.0", false, &steps).unwrap();
        assert_eq!(applied.items_migrated, 1);
        assert_eq!(
            applied.files_changed,
            vec!["docs/spec/items/3F/SP-3F9A2K7M.toml"]
        );
        let updated = fs::read_to_string(&item_path).unwrap();
        assert!(
            updated.starts_with("#:schema ../../../../.doctree/schemas/core-item.v1.schema.json")
        );
        assert!(updated.contains("schema_version = \"2.0\""));
        assert!(updated.contains("migrated-1.1"));
        assert!(updated.contains("upgraded to v2.0"));

        // Second run is strictly idempotent.
        let second = migrate_workspace_with_steps(tmp.path(), "2.0", false, &steps).unwrap();
        assert_eq!(second.items_migrated, 0);
        assert_eq!(second.files_changed, Vec::<String>::new());
        assert_eq!(fs::read_to_string(&item_path).unwrap(), updated);
    }

    #[test]
    fn find_migration_path_returns_none_when_disconnected() {
        let steps = [MigrationStep {
            from_version: "1.0",
            to_version: "1.1",
            apply: step_1_0_to_1_1,
        }];
        assert!(find_migration_path("1.0", "2.0", &steps).is_none());
        assert!(find_migration_path("1.1", "1.0", &steps).is_none());
    }
}
