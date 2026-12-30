//! Strict TOML data model for items, outlines, links, provenance, and extensions.
//!
//! All core structs enforce `#[serde(deny_unknown_fields)]` and use [`BTreeMap`]
//! for deterministic ordering.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Map of registered extension domain names to their JSON-backed payloads.
///
/// Using `serde_json::Value` keeps extension data directly compatible with
/// `schemars`, `jsonschema` runtime validation (WP-1.3), canonical normative
/// hashing, and Milestone 2 SQLite `item_extensions.payload` serialization.
/// Because `serde_json`'s default `Map` uses `BTreeMap`, nested object keys
/// remain deterministically sorted.
pub type ExtMap = BTreeMap<String, serde_json::Value>;

/// Semantic classification of an atomic item.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// Problem statement motivating the architecture or requirement.
    Problem,
    /// High-level objective or desired outcome.
    Goal,
    /// Guiding architectural principle.
    Principle,
    /// Normative invariant that must hold continuously.
    Invariant,
    /// Normative functional or non-functional requirement.
    Requirement,
    /// External or physical constraint.
    Constraint,
    /// Justification supporting a decision or invariant.
    Rationale,
    /// Architectural or design decision.
    Decision,
    /// Black-box or formal verification scenario (e.g., Definition of Done).
    Verification,
    /// Informative non-normative note.
    Note,
}

impl ItemKind {
    /// Canonical lowercase string form used in TOML and JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Problem => "problem",
            Self::Goal => "goal",
            Self::Principle => "principle",
            Self::Invariant => "invariant",
            Self::Requirement => "requirement",
            Self::Constraint => "constraint",
            Self::Rationale => "rationale",
            Self::Decision => "decision",
            Self::Verification => "verification",
            Self::Note => "note",
        }
    }
}

impl fmt::Display for ItemKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ItemKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "problem" => Ok(Self::Problem),
            "goal" => Ok(Self::Goal),
            "principle" => Ok(Self::Principle),
            "invariant" => Ok(Self::Invariant),
            "requirement" => Ok(Self::Requirement),
            "constraint" => Ok(Self::Constraint),
            "rationale" => Ok(Self::Rationale),
            "decision" => Ok(Self::Decision),
            "verification" => Ok(Self::Verification),
            "note" => Ok(Self::Note),
            other => Err(format!("unknown item kind '{other}'")),
        }
    }
}

/// Lifecycle status of an atomic item (Spec §3).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    /// Work-in-progress; hidden from default renders.
    Draft,
    /// Under review; rendered with `[Proposed]` badge.
    Proposed,
    /// Normative and active.
    Active,
    /// Retained with deprecation notice; should link `superseded_by`.
    Deprecated,
    /// Terminal tombstone: item was split into multiple replacement items.
    Split,
    /// Terminal tombstone: item was merged into replacement item(s).
    Merged,
    /// Terminal tombstone: item was retired with a documented reason.
    Retired,
}

impl ItemStatus {
    /// Canonical lowercase string form used in TOML and JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Proposed => "proposed",
            Self::Active => "active",
            Self::Deprecated => "deprecated",
            Self::Split => "split",
            Self::Merged => "merged",
            Self::Retired => "retired",
        }
    }

    /// Returns `true` for terminal tombstone statuses (`split`, `merged`, `retired`).
    #[must_use]
    pub const fn is_tombstone(self) -> bool {
        matches!(self, Self::Split | Self::Merged | Self::Retired)
    }
}

impl fmt::Display for ItemStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ItemStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "draft" => Ok(Self::Draft),
            "proposed" => Ok(Self::Proposed),
            "active" => Ok(Self::Active),
            "deprecated" => Ok(Self::Deprecated),
            "split" => Ok(Self::Split),
            "merged" => Ok(Self::Merged),
            "retired" => Ok(Self::Retired),
            other => Err(format!("unknown item status '{other}'")),
        }
    }
}

/// Canonical atomic specification item stored in `<doc>/items/.../<ID>.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// Semver schema version (e.g., `"1.0"`).
    pub schema_version: String,
    /// Permanent Crockford Base32 identifier (e.g., `"PV-7K2M9P4X"`).
    pub id: String,
    /// Document slug owning this item (e.g., `"vision"`).
    pub doc: String,
    /// Semantic item classification (included in normative hash).
    pub kind: ItemKind,
    /// Lifecycle status.
    pub status: ItemStatus,
    /// Concise item title (included in normative hash).
    pub title: String,
    /// Atomic normative claim text (included in normative hash).
    pub statement: String,
    /// Optional additional normative notes (included in normative hash if present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normative_notes: Option<String>,
    /// Optional non-normative rationale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    /// Optional non-normative notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Sorted, non-normative tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Optional review and ratification metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewInfo>,
    /// Immutable origin authorship and contributor attribution.
    pub authorship: Authorship,
    /// Source provenance records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provenance: Vec<Provenance>,
    /// Typed traceability links to other items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// Optional lifecycle lineage and tombstone metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<Lifecycle>,
    /// Optional lightweight repository metadata facets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
    /// Domain extension payloads under `[ext.<domain>]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ext: ExtMap,
}

/// Normative hash and human ratification metadata (`[review]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewInfo {
    /// Canonical SHA-256 hash of normative fields (`sha256:<64-hex>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normative_hash: Option<String>,
    /// Hash last ratified by a human reviewer (protected by CI gate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_hash: Option<String>,
    /// Identity of the human who ratified `reviewed_hash`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratified_by: Option<String>,
    /// ISO-8601 / RFC 3339 date or timestamp of ratification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratified_at: Option<String>,
}

/// Authorship attribution (`[authorship]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Authorship {
    /// Immutable creator identity.
    pub origin_author: String,
    /// Optional list of additional contributors.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributors: Vec<String>,
    /// Optional originating system (e.g., `"human"`, `"mcp"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
}

/// External source provenance entry (`[[provenance]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    /// Source category (e.g., `"legacy_markdown"`, `"adr"`, `"paper"`).
    pub source_type: String,
    /// Reference identifier, path, or URL of the source.
    #[serde(rename = "ref")]
    pub source_ref: String,
    /// Optional digest of the source document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_hash: Option<String>,
    /// Optional location inside the source (e.g., `"§3 / Bullet 3"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt_locator: Option<String>,
    /// Optional capture date (ISO-8601 / RFC 3339 string).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
}

/// Typed directed traceability edge (`[[links]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Link {
    /// Relation name declared in `doctree.toml` (e.g., `"verified_by"`, `"justified_by"`).
    pub relation: String,
    /// Permanent ID of the target item.
    pub target: String,
    /// Normative hash of the target when this link was last reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_hash: Option<String>,
    /// Human reviewer who approved this link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_by: Option<String>,
    /// Date or timestamp when this link was approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
    /// Optional explanatory note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Lineage and tombstone metadata (`[lifecycle]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lifecycle {
    /// IDs of older items superseded by this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supersedes: Vec<String>,
    /// IDs of replacement items that supersede this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_by: Vec<String>,
    /// ID of the source item from which this item was split.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split_from: Vec<String>,
    /// IDs of replacement items created when splitting this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split_into: Vec<String>,
    /// Documented rationale when retired, split, or merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_reason: Option<String>,
}

/// Optional lightweight repository metadata (`[meta]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    /// Sorted key-value labels.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

/// Pure hierarchy manifest stored at `<doc>/outline.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    /// Semver schema version (e.g., `"1.0"`).
    pub schema_version: String,
    /// Document slug owning this outline.
    pub doc: String,
    /// Human-readable document title.
    pub title: String,
    /// Ordered top-level section nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<OutlineNode>,
}

/// Structural node inside [`Outline`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutlineNode {
    /// Stable node identifier within the document (e.g., `"sec-invariants"`).
    pub id: String,
    /// Structural kind (e.g., `"section"`, `"subsection"`).
    pub kind: OutlineNodeKind,
    /// Section heading text.
    pub title: String,
    /// Whether this node participates in hierarchical numbering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<bool>,
    /// Optional rendering instructions for items inside this node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderHint>,
    /// Ordered permanent item IDs placed directly under this node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
    /// Nested child nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<OutlineNode>,
}

/// Structural node classification inside `outline.toml`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum OutlineNodeKind {
    /// Top-level section.
    Section,
    /// Nested subsection.
    Subsection,
}

impl OutlineNodeKind {
    /// Canonical lowercase string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Section => "section",
            Self::Subsection => "subsection",
        }
    }
}

impl fmt::Display for OutlineNodeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Presentation hint for rendering an [`OutlineNode`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderHint {
    /// Layout style for items in the section.
    pub style: RenderStyle,
    /// Optional column field paths (e.g., `["title", "ext.verification.protocol"]`) for tables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
}

/// Supported rendering styles for outline nodes.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RenderStyle {
    /// Render items as a bulleted prose list.
    BulletList,
    /// Render items as a structured table using `columns`.
    Table,
}

impl RenderStyle {
    /// Canonical lowercase string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BulletList => "bullet_list",
            Self::Table => "table",
        }
    }
}

impl fmt::Display for RenderStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
