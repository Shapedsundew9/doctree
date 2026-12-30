//! Full-lifecycle document ingestion E2E test over stdio JSON-RPC (WP-5.4).
//!
//! Exercises the real `docs/git_backed_requirements_structured_document_architecture_specification.html`
//! end-to-end through `doctree-mcp` (capabilities, instructions, resources, prompts,
//! `prepare_source_document`, `read_source_section`, `propose_document`, `propose_batch`,
//! `validate_worktree`, `render_preview`) and the `doctree` CLI (`check-ratification`,
//! `validate --strict --check-coverage`, `render`, `render --check`, `gc-cache --all`).

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::OnceLock;
use std::thread::{self, JoinHandle};

use doctree_core::export_core_schemas;
use doctree_git::test_support::TempGitRepo;
use doctree_mcp::UNTRUSTED_DATA_NOTICE;
use serde_json::{Value, json};

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
const SPEC_REL_PATH: &str =
    "docs/git_backed_requirements_structured_document_architecture_specification.html";
const EXPECTED_SPEC_HASH: &str =
    "sha256:90ba22cd6ba156db683c945cfaae561a3af60aee50fc55a0ee217730f19385ec";
const SESSION_ID: &str = "ingest-arch-e2e";
const EXPECTED_BRANCH: &str = "doctree-agent/ingest-arch-e2e";

const MINIMAL_DOCTREE_TOML: &str = r#"#:schema .doctree/schemas/config.v1.schema.json

[project]
name = "doctree-ingestion-e2e"
schema_version = "1.0"

[id]
strategy = "crockford_base32"
length = 8

[storage]
shard_depth = 2
format_on_write = true
line_endings = "lf"

[hash]
algorithm = "sha256"
normative_fields = ["kind", "title", "statement", "normative_notes"]
unicode_normalization = "NFKC"

[database]
backend = "sqlite"
sqlite_path = ".cache/doctree.db"

[mcp]
read_only = false
worktree_root = ".worktrees"
branch_prefix = "doctree-agent/"
max_response_bytes = 65536
forbidden_fields = ["review.reviewed_hash", "review.ratified_by", "review.ratified_at"]

[render]
targets = ["markdown", "html"]
output_dir = "spec/generated"
forbid_volatile_fields = true

[validation]
reject_orphans = true
reject_cycles = true
require_verification_for = ["invariant"]
forbid_links_to_tombstones = true
"#;

const MERMAID_ARCH_DIAGRAM: &str = r#"```mermaid
flowchart LR
    GIT["Git TOML System of Record"] --> COMP["doctree-render Compiler"]
    GIT --> DB["Disposable SQLite + FTS5"]
    DB --> MCP["doctree-mcp Read Tools"]
    MCP --> WT["Isolated Agent Worktree"]
    WT --> CI["check-ratification Gate"]
```"#;

fn doctree_cli_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let mcp_bin = Path::new(env!("CARGO_BIN_EXE_doctree-mcp"));
        if let Some(dir) = mcp_bin.parent() {
            let candidate = dir.join(format!("doctree{}", std::env::consts::EXE_SUFFIX));
            if candidate.is_file() {
                return candidate;
            }
        }

        let status = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "-p", "doctree-cli", "--bin", "doctree"])
            .status()
            .expect("invoke cargo build for doctree-cli");
        assert!(status.success(), "cargo build -p doctree-cli failed");

        let built = mcp_bin
            .parent()
            .expect("binary parent dir")
            .join(format!("doctree{}", std::env::consts::EXE_SUFFIX));
        assert!(
            built.is_file(),
            "expected doctree binary at {}",
            built.display()
        );
        built
    })
    .as_path()
}

fn run_doctree(root: &Path, args: &[&str]) -> Output {
    Command::new(doctree_cli_bin())
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap_or_else(|err| panic!("failed to run doctree {args:?}: {err}"))
}

fn assert_doctree_ok(root: &Path, args: &[&str]) -> String {
    let output = run_doctree(root, args);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "doctree {args:?} failed ({}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    stdout
}

fn git_run(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap_or_else(|err| panic!("failed to run git {args:?}: {err}"));
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "git {args:?} failed ({}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    stdout
}

fn seed_repo_with_real_spec() -> (TempGitRepo, PathBuf, String) {
    let repo = TempGitRepo::new();
    repo.write_file("doctree.toml", MINIMAL_DOCTREE_TOML);
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");

    let schemas_dir = repo.path().join(".doctree/schemas");
    export_core_schemas(&schemas_dir).expect("export core schemas");

    let spec_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../docs/git_backed_requirements_structured_document_architecture_specification.html",
    );
    let spec_bytes = fs::read(&spec_src).expect("read real spec HTML");
    let spec_dst = repo.path().join(SPEC_REL_PATH);
    fs::create_dir_all(spec_dst.parent().expect("spec parent")).expect("create docs dir");
    fs::write(&spec_dst, spec_bytes).expect("copy spec HTML");

    let pre_merge_sha = repo.commit_all("chore: seed minimal doctree workspace and legacy spec");
    let root = repo.path().canonicalize().expect("canonicalize repo root");
    (repo, root, pre_merge_sha)
}

struct McpStdioClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr_handle: Option<JoinHandle<Vec<u8>>>,
    next_id: u64,
}

impl McpStdioClient {
    fn spawn(root: &Path, read_only: bool) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_doctree-mcp"));
        cmd.arg("--root").arg(root);
        if read_only {
            cmd.arg("--read-only");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn doctree-mcp binary");

        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let mut stderr = child.stderr.take().expect("piped stderr");
        let stderr_handle = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf);
            buf
        });

        Self {
            child,
            stdin: Some(stdin),
            stdout,
            stderr_handle: Some(stderr_handle),
            next_id: 1,
        }
    }

    fn send_json(&mut self, msg: &Value) {
        let line = serde_json::to_string(msg).expect("serialize JSON-RPC message");
        let stdin = self.stdin.as_mut().expect("stdin still open");
        writeln!(stdin, "{line}").expect("write JSON-RPC line");
        stdin.flush().expect("flush stdin");
    }

    fn read_json_rpc_line(&mut self) -> Value {
        let mut line = String::new();
        let bytes = self
            .stdout
            .read_line(&mut line)
            .expect("read line from stdout");
        assert!(bytes > 0, "unexpected EOF reading from doctree-mcp stdout");

        let parsed: Value = serde_json::from_str(&line).unwrap_or_else(|err| {
            panic!("stdout line was not valid JSON-RPC: {err}\nline: {line:?}")
        });
        assert_eq!(parsed["jsonrpc"].as_str(), Some("2.0"));
        parsed
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));

        let resp = self.read_json_rpc_line();
        assert_eq!(resp["id"].as_u64(), Some(id), "id mismatch for {method}");
        assert!(
            resp.get("error").is_none(),
            "unexpected JSON-RPC error for {method}: {resp}"
        );
        resp["result"].clone()
    }

    fn initialize(&mut self) -> Value {
        let init_result = self.request(
            "initialize",
            &json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "wp54-ingestion-e2e",
                    "version": "0.1.0",
                },
            }),
        );
        assert_eq!(
            init_result["serverInfo"]["name"].as_str(),
            Some("doctree-mcp")
        );
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        }));
        init_result
    }

    fn call_tool_ok(&mut self, name: &str, arguments: &Value) -> Value {
        let result = self.request(
            "tools/call",
            &json!({
                "name": name,
                "arguments": arguments,
            }),
        );
        assert_ne!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "tool '{name}' returned isError=true: {result}"
        );
        let envelope = result.get("structuredContent").cloned().unwrap_or_else(|| {
            let text = result["content"][0]["text"]
                .as_str()
                .expect("tool response text");
            serde_json::from_str(text).expect("valid JSON envelope")
        });
        assert_eq!(
            envelope["untrusted_data_notice"].as_str(),
            Some(UNTRUSTED_DATA_NOTICE),
            "tool '{name}' missing untrusted_data_notice"
        );
        envelope["data"].clone()
    }

    fn shutdown(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for doctree-mcp");
        let stderr_bytes = self
            .stderr_handle
            .take()
            .expect("stderr handle")
            .join()
            .expect("join stderr reader");
        assert!(
            status.success(),
            "doctree-mcp exited with {status}; stderr:\n{}",
            String::from_utf8_lossy(&stderr_bytes)
        );
    }
}

impl Drop for McpStdioClient {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn provenance_entry(locator: &str) -> Value {
    json!([{
        "source_type": "legacy_html",
        "ref": SPEC_REL_PATH,
        "source_hash": EXPECTED_SPEC_HASH,
        "excerpt_locator": locator,
    }])
}

#[test]
fn wp54_full_lifecycle_ingestion_e2e() {
    let (_repo, root, pre_merge_sha) = seed_repo_with_real_spec();
    let mut client = McpStdioClient::spawn(&root, false);

    let (svg_locator, table_locator) = verify_guidance_and_prepare(&mut client);
    let (worktree_path, note_id) =
        propose_and_validate_architecture(&mut client, &svg_locator, &table_locator);
    client.shutdown();

    verify_preview_merge_and_cli(&root, &worktree_path, &pre_merge_sha, &note_id);
}

fn verify_guidance_and_prepare(client: &mut McpStdioClient) -> (String, String) {
    verify_init_and_guidance(client);

    // Step 3: prepare_source_document against real HTML spec.
    let prep = client.call_tool_ok("prepare_source_document", &json!({ "path": SPEC_REL_PATH }));
    assert_eq!(prep["source_hash"].as_str(), Some(EXPECTED_SPEC_HASH));
    let stats = &prep["stats"];
    assert!(
        stats["reduction_pct"].as_f64().expect("reduction_pct") >= 50.0,
        "expected >=50% reduction, got {stats}"
    );
    assert_eq!(stats["section_count"].as_u64(), Some(35));
    assert_eq!(stats["table_count"].as_u64(), Some(8));
    assert_eq!(stats["code_block_count"].as_u64(), Some(12));
    assert_eq!(stats["diagram_count"].as_u64(), Some(3));

    let sections = prep["sections"].as_array().expect("sections array");
    assert_eq!(sections.len(), 35);
    for num in ["01", "02", "03", "04", "05", "06", "07", "08", "09", "10"] {
        assert!(
            sections.iter().any(|s| {
                s["level"].as_u64() == Some(2)
                    && s["heading"].as_str().is_some_and(|h| h.starts_with(num))
            }),
            "missing numbered h2 section {num}"
        );
    }

    // Step 4: read_source_section on at least 2 sections (including SVG diagram & table sections).
    let svg_sec = sections
        .iter()
        .find(|s| s["diagram_count"].as_u64().unwrap_or(0) > 0)
        .expect("section with inline SVG diagram");
    let table_sec = sections
        .iter()
        .find(|s| s["table_count"].as_u64().unwrap_or(0) > 0)
        .expect("section with table");
    assert_ne!(
        svg_sec["section_id"], table_sec["section_id"],
        "test expects two distinct sections"
    );

    let svg_read = client.call_tool_ok(
        "read_source_section",
        &json!({
            "path": SPEC_REL_PATH,
            "section_id": svg_sec["section_id"],
            "max_bytes": 16384,
        }),
    );
    let svg_locator = svg_read["excerpt_locator"]
        .as_str()
        .expect("svg excerpt_locator")
        .to_owned();
    assert_ne!(
        svg_read["diagrams"].as_array().expect("diagrams").len(),
        0,
        "expected inline SVG diagrams in section"
    );
    assert!(
        svg_read["content_markdown"]
            .as_str()
            .expect("svg markdown")
            .len()
            <= 16384
    );

    let table_read = client.call_tool_ok(
        "read_source_section",
        &json!({
            "path": SPEC_REL_PATH,
            "section_id": table_sec["section_id"],
            "max_bytes": 16384,
        }),
    );
    let table_locator = table_read["excerpt_locator"]
        .as_str()
        .expect("table excerpt_locator")
        .to_owned();
    assert!(table_read["table_count"].as_u64().unwrap_or(0) > 0);
    (svg_locator, table_locator)
}

fn verify_init_and_guidance(client: &mut McpStdioClient) {
    // Step 1: initialize -> verify tools, prompts, resources capabilities + instructions.
    let init = client.initialize();
    let caps = &init["capabilities"];
    assert!(caps.get("tools").is_some(), "missing tools capability");
    assert!(caps.get("prompts").is_some(), "missing prompts capability");
    assert!(
        caps.get("resources").is_some(),
        "missing resources capability"
    );
    let instructions = init["instructions"].as_str().expect("instructions string");
    assert!(instructions.contains("prepare_source_document"));
    assert!(instructions.contains("propose_batch"));
    assert!(instructions.contains(UNTRUSTED_DATA_NOTICE));

    // Step 2: resources/read("doctree://workspace/overview") & prompts/get("ingest_document").
    let overview_res = client.request(
        "resources/read",
        &json!({ "uri": "doctree://workspace/overview" }),
    );
    let overview_text = overview_res["contents"][0]["text"]
        .as_str()
        .expect("overview text");
    assert!(overview_text.contains("doctree-ingestion-e2e"));

    let prompt_res = client.request(
        "prompts/get",
        &json!({
            "name": "ingest_document",
            "arguments": {
                "source_path": SPEC_REL_PATH,
                "doc_slug": "architecture",
                "profile": "architecture",
            },
        }),
    );
    let prompt_text = prompt_res["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt message text");
    assert!(prompt_text.contains(SPEC_REL_PATH));
    assert!(prompt_text.contains("architecture"));
}

fn build_e2e_batch_payload(base_sha: &str, svg_locator: &str, table_locator: &str) -> Value {
    json!({
        "session_id": SESSION_ID,
        "doc": "architecture",
        "base_sha": base_sha,
        "commit_message": "spec(mcp): ingest sample architecture items with mermaid note",
        "outline_nodes": [
            {
                "id": "sec-01-foundations",
                "kind": "section",
                "title": "Foundations",
                "number": true,
                "items": ["$prob-1", "$prin-1", "$dec-1", "$inv-1", "$req-1", "$ver-1"]
            },
            {
                "id": "sec-02-diagrams",
                "kind": "section",
                "title": "Reference Diagrams",
                "number": true,
                "items": ["$note-mermaid"]
            }
        ],
        "items": [
            {
                "temp_id": "$prob-1",
                "kind": "problem",
                "title": "Monolithic Specification Drift",
                "statement": "Unstructured long-form documents drift silently from code and lack machine-verifiable traceability.",
                "provenance": provenance_entry("§01 Executive Summary")
            },
            {
                "temp_id": "$prin-1",
                "kind": "principle",
                "title": "Git-Backed Source of Truth",
                "statement": "Canonical specification state resides strictly in human-readable, diffable TOML files versioned in Git.",
                "provenance": provenance_entry(table_locator)
            },
            {
                "temp_id": "$dec-1",
                "kind": "decision",
                "title": "Disposable SQLite Read Model",
                "statement": "All MCP read queries are served from a rebuildable SQLite + FTS5 projection rather than live filesystem scans.",
                "provenance": provenance_entry(svg_locator)
            },
            {
                "temp_id": "$inv-1",
                "kind": "invariant",
                "title": "Ratification Isolation",
                "statement": "Automated MCP write tools shall never create or mutate human ratification or link sign-off fields.",
                "provenance": provenance_entry("§08 MCP Server Architecture")
            },
            {
                "temp_id": "$req-1",
                "kind": "requirement",
                "title": "Deterministic Compilation",
                "statement": "When compiling a validated workspace, doctree shall emit byte-identical Markdown and offline HTML artifacts.",
                "provenance": provenance_entry(table_locator)
            },
            {
                "temp_id": "$ver-1",
                "kind": "verification",
                "title": "Ratification Integrity Gate Test",
                "statement": "Verify that doctree check-ratification fails on any agent-session commit modifying review.reviewed_hash or link approvals.",
                "provenance": provenance_entry("§09 CI/CD & Governance")
            },
            {
                "temp_id": "$note-mermaid",
                "kind": "note",
                "title": "End-to-End Architecture Flow",
                "statement": "Distilled Mermaid representation of the inline SVG end-to-end architecture diagram.",
                "notes": MERMAID_ARCH_DIAGRAM,
                "provenance": provenance_entry(svg_locator)
            }
        ],
        "links": [
            { "src": "$dec-1", "relation": "justified_by", "dst": "$prin-1" },
            { "src": "$inv-1", "relation": "justified_by", "dst": "$prin-1" },
            { "src": "$inv-1", "relation": "verified_by", "dst": "$ver-1" },
            { "src": "$req-1", "relation": "justified_by", "dst": "$prob-1" }
        ]
    })
}

fn propose_and_validate_architecture(
    client: &mut McpStdioClient,
    svg_locator: &str,
    table_locator: &str,
) -> (PathBuf, String) {
    // Step 5: propose_document (architecture profile at spec/architecture).
    let doc_data = client.call_tool_ok(
        "propose_document",
        &json!({
            "session_id": SESSION_ID,
            "slug": "architecture",
            "prefix": "ARCH",
            "title": "Architecture Specification",
            "profile": "architecture",
            "path": "spec/architecture",
        }),
    );
    assert_eq!(doc_data["branch"].as_str(), Some(EXPECTED_BRANCH));
    let worktree_path = PathBuf::from(doc_data["worktree_path"].as_str().expect("worktree_path"));
    let base_sha = doc_data["new_sha"]
        .as_str()
        .expect("doc new_sha")
        .to_owned();

    // Step 6: propose_batch with outline nodes, all requested item kinds, mermaid note,
    // [[provenance]], and $temp_id cross-links.
    let batch_payload = build_e2e_batch_payload(&base_sha, svg_locator, table_locator);
    let batch_data = client.call_tool_ok("propose_batch", &batch_payload);
    let id_map = batch_data["id_map"].as_object().expect("id_map object");
    assert_eq!(id_map.len(), 7);
    let note_id = id_map["$note-mermaid"]
        .as_str()
        .expect("note ID")
        .to_owned();

    // Step 7: validate_worktree -> assert valid == true, zero errors.
    let val = client.call_tool_ok("validate_worktree", &json!({ "session_id": SESSION_ID }));
    assert_eq!(
        val["valid"].as_bool(),
        Some(true),
        "validation failed: {val}"
    );
    assert_eq!(
        val["validation_report"]["error_count"].as_u64(),
        Some(0),
        "expected zero errors: {val}"
    );
    (worktree_path, note_id)
}

fn verify_preview_merge_and_cli(
    root: &Path,
    worktree_path: &Path,
    pre_merge_sha: &str,
    note_id: &str,
) {
    // Step 8: render_preview against the worktree (note: render_preview does not yet accept
    // a session_id parameter, so previewing pre-merge spawns a read-only server at worktree_path).
    let mut preview_client = McpStdioClient::spawn(worktree_path, true);
    preview_client.initialize();
    let preview = preview_client.call_tool_ok(
        "render_preview",
        &json!({ "doc": "architecture", "include_drafts": true }),
    );
    let preview_md = preview["markdown"].as_str().expect("preview markdown");
    assert!(preview_md.contains(note_id), "preview missing note ID");
    assert!(
        preview_md.contains("```mermaid"),
        "preview missing fenced mermaid block:\n{preview_md}"
    );
    assert!(
        preview_md.contains("flowchart LR"),
        "preview missing mermaid body:\n{preview_md}"
    );
    preview_client.shutdown();

    // Step 9: Merge agent branch into main and run doctree check-ratification --base <pre-merge>.
    let main_branch = git_run(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_owned();
    assert_eq!(main_branch, "main");
    git_run(root, &["merge", "--ff-only", EXPECTED_BRANCH]);
    assert_doctree_ok(root, &["check-ratification", "--base", pre_merge_sha]);

    // Step 10: validate --strict, render, render --check, and gc-cache --all.
    assert_doctree_ok(root, &["validate", "--strict"]);
    assert_doctree_ok(root, &["render"]);
    assert_doctree_ok(root, &["render", "--check"]);

    let html_path = root.join("spec/generated/architecture.html");
    let html = fs::read_to_string(&html_path).expect("read rendered architecture.html");
    assert!(
        html.contains(r#"<figure class="diagram-block" data-diagram="mermaid">"#),
        "rendered HTML missing mermaid figure block"
    );

    assert_doctree_ok(root, &["gc-cache", "--all"]);
    assert!(
        !root.join(".cache").exists(),
        ".cache should be removed by gc-cache --all"
    );
    assert!(
        !root.join(".worktrees").exists(),
        ".worktrees should be removed by gc-cache --all"
    );
}
