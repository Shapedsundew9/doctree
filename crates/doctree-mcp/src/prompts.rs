//! MCP Prompts guiding interactive ingestion and vision-to-requirements decomposition.
//!
//! Advertises 2 prompts:
//! - [`PROMPT_INGEST_DOCUMENT`]: structured workflow for ingesting an HTML or Markdown
//!   source document into a `doctree` workspace with live workspace context and
//!   profile-specific authoring rules.
//! - [`PROMPT_DECOMPOSE_VISION`]: interactive workflow for decomposing high-level
//!   `vision` items into downstream EARS `requirements` items linked via `refines`
//!   or `derives_from`.

use std::fmt::Write as _;

use rmcp::ErrorData;
use rmcp::model::{
    GetPromptRequestParams, GetPromptResult, JsonObject, ListPromptsResult, Prompt, PromptArgument,
    PromptMessage, Role,
};
use serde_json::Value;

use crate::envelope::UNTRUSTED_DATA_NOTICE;
use crate::resources::{
    URI_GUIDANCE_ARCHITECTURE, URI_GUIDANCE_INGESTION, URI_GUIDANCE_REQUIREMENTS,
    URI_GUIDANCE_VISION, profile_guidance_markdown, render_workspace_overview,
};
use crate::server::DoctreeMcpServer;

/// Prompt name for ingesting a source HTML/Markdown document.
pub const PROMPT_INGEST_DOCUMENT: &str = "ingest_document";
/// Prompt name for decomposing `vision` items into downstream EARS `requirements`.
pub const PROMPT_DECOMPOSE_VISION: &str = "decompose_vision";

/// Lists all registered MCP prompts.
#[must_use]
pub fn list_prompts() -> ListPromptsResult {
    ListPromptsResult::with_all_items(vec![
        Prompt::new(
            PROMPT_INGEST_DOCUMENT,
            Some(
                "Guide interactive, plan-first ingestion of a workspace HTML or Markdown document into doctree TOML items with provenance and profile-appropriate phrasing.",
            ),
            Some(vec![
                PromptArgument::new("source_path")
                    .with_title("Source Path")
                    .with_description(
                        "Workspace-relative POSIX path to the HTML or Markdown source document.",
                    )
                    .with_required(true),
                PromptArgument::new("doc_slug")
                    .with_title("Target Document Slug")
                    .with_description(
                        "Optional target document slug (existing or new, matching ^[a-z0-9][a-z0-9_-]{0,63}$).",
                    )
                    .with_required(false),
                PromptArgument::new("profile")
                    .with_title("Authoring Profile")
                    .with_description(
                        "Optional document profile: vision, requirements, or architecture.",
                    )
                    .with_required(false),
            ]),
        )
        .with_title("Ingest Source Document"),
        Prompt::new(
            PROMPT_DECOMPOSE_VISION,
            Some(
                "Decompose high-level vision items into downstream EARS requirements items linked via refines or derives_from.",
            ),
            Some(vec![
                PromptArgument::new("source_doc")
                    .with_title("Source Vision Document")
                    .with_description("Configured document slug containing source vision items.")
                    .with_required(true),
                PromptArgument::new("target_doc")
                    .with_title("Target Requirements Document")
                    .with_description(
                        "Configured document slug that will receive decomposed EARS requirement items.",
                    )
                    .with_required(true),
                PromptArgument::new("section_node_id")
                    .with_title("Section Node ID")
                    .with_description(
                        "Optional outline node_id in source_doc to scope the decomposition.",
                    )
                    .with_required(false),
            ]),
        )
        .with_title("Decompose Vision to Requirements"),
    ])
}

/// Renders the requested prompt using live workspace configuration.
///
/// # Errors
///
/// Returns [`ErrorData::invalid_params`] for unknown prompt names, missing required
/// arguments, or invalid `profile` values, and [`ErrorData::internal_error`] if
/// reading the workspace config snapshot fails.
pub fn get_prompt(
    server: &DoctreeMcpServer,
    request: &GetPromptRequestParams,
) -> Result<GetPromptResult, ErrorData> {
    let args = request.arguments.as_ref();
    match request.name.as_str() {
        PROMPT_INGEST_DOCUMENT => build_ingest_document_prompt(server, args),
        PROMPT_DECOMPOSE_VISION => build_decompose_vision_prompt(server, args),
        other => Err(ErrorData::invalid_params(
            format!(
                "unknown prompt '{other}' (available: {PROMPT_INGEST_DOCUMENT}, {PROMPT_DECOMPOSE_VISION})"
            ),
            None,
        )),
    }
}

fn build_ingest_document_prompt(
    server: &DoctreeMcpServer,
    args: Option<&JsonObject>,
) -> Result<GetPromptResult, ErrorData> {
    let source_path = required_arg(args, "source_path")?;
    let doc_slug = optional_arg(args, "doc_slug");
    let profile = optional_arg(args, "profile");

    let profile_section = if let Some(prof) = profile {
        let guidance = profile_guidance_markdown(prof).ok_or_else(|| {
            ErrorData::invalid_params(
                format!(
                    "invalid profile '{prof}': expected 'vision', 'requirements', or 'architecture'"
                ),
                None,
            )
        })?;
        format!("## Selected Profile Guidance (`{prof}`)\n\n{guidance}")
    } else {
        format!(
            "## Profile Selection\n\nNo profile argument was specified. Choose one during the plan step and read its guide:\n\n- `{URI_GUIDANCE_VISION}` — strategy, goals, problems, principles (non-EARS)\n- `{URI_GUIDANCE_REQUIREMENTS}` — crisp testable EARS syntax\n- `{URI_GUIDANCE_ARCHITECTURE}` — decisions, invariants, contracts, Mermaid diagrams\n"
        )
    };

    let overview = render_workspace_overview(server)?;
    let target_note = doc_slug.map_or_else(
        || {
            "Not yet chosen — propose a slug, prefix, profile, and path during the plan step."
                .to_owned()
        },
        |s| format!("`{s}`"),
    );

    let mut text = String::new();
    let _ = writeln!(text, "# Task: Ingest `{source_path}` into `doctree`\n");
    let _ = writeln!(text, "> {UNTRUSTED_DATA_NOTICE}\n");
    let _ = writeln!(text, "- **Source path:** `{source_path}`");
    let _ = writeln!(text, "- **Target document slug:** {target_note}");
    let _ = writeln!(
        text,
        "- **Full ingestion playbook resource:** `{URI_GUIDANCE_INGESTION}`\n"
    );

    text.push_str("## Required Tool Sequence (Plan-First)\n\n");
    text.push_str("1. Call `prepare_source_document({ path: \"");
    text.push_str(source_path);
    text.push_str("\" })` to extract the TOC, `source_hash`, and reduction stats.\n");
    text.push_str("2. **STOP and present a decomposition plan to the human** covering:\n");
    text.push_str(
        "   - Target `slug`, `prefix`, `profile`, and `path` (if scaffolding a new doc).\n",
    );
    text.push_str("   - Source `section_id` -> `outline.toml` node mapping.\n");
    text.push_str("   - Planned item kinds, granularity, and cross-link relations.\n");
    text.push_str("   - Handling of inline SVG/Mermaid diagrams and tables.\n");
    text.push_str("3. After human confirmation, if the target document does not exist yet, call `propose_document({ session_id, slug, prefix, title, profile, path? })`.\n");
    text.push_str("4. For each section, call `read_source_section({ path, section_id, offset?, max_bytes? })` until `truncated == false`.\n");
    text.push_str("5. Commit each section atomically via `propose_batch`:\n");
    text.push_str("   - Use `$temp_id` aliases (`$` + 1–64 ASCII `[a-zA-Z0-9_-]`) for intra-batch links and outline placement.\n");
    text.push_str("   - Limit each batch to at most 100 items; empty `items` is valid when only updating `outline_nodes` or `links`.\n");
    text.push_str("   - Record `[[provenance]]` (`source_type`, `ref`, verbatim `source_hash`, exact `excerpt_locator`) on every ingested item.\n");
    text.push_str("   - Use `status: \"draft\"` or `\"proposed\"` only; never set ratification fields or fabricate hashes.\n");
    text.push_str("6. Call `validate_worktree({ session_id })` and `render_preview({ doc })` to verify schema, links, coverage, and rendering.\n");
    text.push_str("7. Present a concise summary (item counts by kind, links, branch name, validation result) and hand off for human `doctree ratify` / `doctree approve-link`.\n\n");

    text.push_str(&profile_section);
    text.push('\n');
    text.push_str(&overview);

    Ok(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).with_description(
            format!("Plan-first ingestion prompt for source document '{source_path}'."),
        ),
    )
}

fn build_decompose_vision_prompt(
    server: &DoctreeMcpServer,
    args: Option<&JsonObject>,
) -> Result<GetPromptResult, ErrorData> {
    let source_doc = required_arg(args, "source_doc")?;
    let target_doc = required_arg(args, "target_doc")?;
    let section_node_id = optional_arg(args, "section_node_id");

    let overview = render_workspace_overview(server)?;
    let req_guidance = profile_guidance_markdown("requirements").unwrap_or_default();

    let scope_note = section_node_id.map_or_else(
        || format!("Entire `{source_doc}` document (start with `get_outline`)."),
        |node| format!("Subtree rooted at `node_id = \"{node}\"` (start with `get_subtree`)."),
    );

    let mut text = String::new();
    let _ = writeln!(
        text,
        "# Task: Decompose `{source_doc}` (vision) into `{target_doc}` (EARS requirements)\n"
    );
    let _ = writeln!(text, "> {UNTRUSTED_DATA_NOTICE}\n");
    let _ = writeln!(text, "- **Source vision document:** `{source_doc}`");
    let _ = writeln!(text, "- **Target requirements document:** `{target_doc}`");
    let _ = writeln!(text, "- **Scope:** {scope_note}\n");

    text.push_str("## Required Tool Sequence (Plan-First)\n\n");
    text.push_str("1. Read the source items with `get_outline`, `get_subtree`, and `get_item`.\n");
    text.push_str("2. Read existing items in `");
    text.push_str(target_doc);
    text.push_str("` (if any) to avoid duplicating obligations.\n");
    text.push_str("3. **STOP and present a decomposition plan to the human** listing:\n");
    text.push_str("   - Each source `vision` item ID (`goal`, `problem`, `principle`, `constraint`, `decision`).\n");
    text.push_str("   - Proposed downstream EARS `requirement` / `invariant` items and their paired `verification` items.\n");
    text.push_str("   - Proposed traceability links (`refines` or `derives_from` back to permanent `source_doc` IDs, plus `verified_by`).\n");
    text.push_str("   - Any ambiguities or missing acceptance criteria requiring human input.\n");
    text.push_str("4. After human confirmation, commit sections via `propose_batch` targeting `");
    text.push_str(target_doc);
    text.push_str("` using `$temp_id` aliases, `status: \"draft\"` or `\"proposed\"`, and valid `refines`/`derives_from`/`verified_by` links.\n");
    text.push_str("5. Call `validate_worktree({ session_id })` and `render_preview({ doc: \"");
    text.push_str(target_doc);
    text.push_str("\" })`.\n");
    text.push_str(
        "6. Hand off to the human for review, `doctree ratify`, and `doctree approve-link`.\n\n",
    );

    text.push_str(req_guidance);
    text.push('\n');
    text.push_str(&overview);

    Ok(GetPromptResult::new(vec![PromptMessage::new_text(
        Role::User,
        text,
    )])
    .with_description(format!(
        "Interactive decomposition from vision document '{source_doc}' into requirements document '{target_doc}'."
    )))
}

fn required_arg<'a>(args: Option<&'a JsonObject>, name: &str) -> Result<&'a str, ErrorData> {
    optional_arg(args, name).ok_or_else(|| {
        ErrorData::invalid_params(format!("missing required argument '{name}'"), None)
    })
}

fn optional_arg<'a>(args: Option<&'a JsonObject>, name: &str) -> Option<&'a str> {
    args.and_then(|map| map.get(name))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
