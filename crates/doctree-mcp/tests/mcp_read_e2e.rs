//! End-to-end stdio JSON-RPC, cache-disposability, and atomic-swap concurrency
//! integration tests for `doctree-mcp` (WP-2.6).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread::{self, JoinHandle};

use doctree_git::test_support::TempGitRepo;
use doctree_mcp::UNTRUSTED_DATA_NOTICE;
use doctree_store::{SearchQuery, StorageBackend};
use doctree_store_sqlite::{SqliteBackend, rebuild_db};
use serde_json::{Value, json};

const EXPECTED_READ_TOOLS: &[&str] = &[
    "coverage_report",
    "diff_refs",
    "get_item",
    "get_outline",
    "get_provenance",
    "get_subtree",
    "impact_analysis",
    "list_suspect_links",
    "prepare_source_document",
    "read_source_section",
    "render_preview",
    "search_items",
    "trace_downstream",
    "trace_upstream",
];

const FORBIDDEN_WRITE_TOOLS: &[&str] = &[
    "propose_batch",
    "propose_deprecate_or_split",
    "propose_document",
    "propose_item_edit",
    "propose_link",
    "propose_new_item",
    "propose_outline_reorder",
    "remove_link",
    "validate_worktree",
];

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

struct VisionFixture {
    repo: TempGitRepo,
    root: PathBuf,
    v1_sha: String,
    head_sha: String,
}

fn build_multi_commit_vision_repo() -> VisionFixture {
    let repo = TempGitRepo::new();
    let vision_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    repo.copy_dir(&vision_src, "");
    // Mirror the repository root .gitignore so transient `.cache/` DB state
    // never dirties `git status --porcelain`.
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");

    let v1_sha = repo.commit_all("chore: initial vision specification");
    repo.tag("v1.0");

    // Edit a normative statement on PV-7K2M9P4X without updating PV-9R4T6W1N's
    // recorded target_hash so diff_refs, get_provenance, list_suspect_links, and
    // coverage_report all observe rich real history and drift.
    let inv_rel = "docs/vision/items/7K/PV-7K2M9P4X.toml";
    let inv_original =
        std::fs::read_to_string(repo.path().join(inv_rel)).expect("read PV-7K2M9P4X.toml");
    let inv_updated = inv_original.replace(
        "The core must operate indefinitely within a fixed memory and compute envelope—",
        "The core must operate indefinitely within a fixed, bounded memory and compute envelope—",
    );
    assert_ne!(
        inv_original, inv_updated,
        "expected normative statement edit"
    );
    repo.write_file(inv_rel, &inv_updated);
    let _normative_sha = repo.commit_all("spec: tighten homeostasis normative wording");

    // Edit a non-normative field (rationale) on PV-5M8P2R6C so diff_refs also
    // reports a cosmetic-only change.
    let prin_rel = "docs/vision/items/5M/PV-5M8P2R6C.toml";
    let prin_original =
        std::fs::read_to_string(repo.path().join(prin_rel)).expect("read PV-5M8P2R6C.toml");
    let prin_updated = prin_original.replace(
        "Provides the architectural justification for bounded resource homeostasis.",
        "Provides the architectural justification for bounded resource homeostasis on commodity hardware.",
    );
    assert_ne!(
        prin_original, prin_updated,
        "expected cosmetic rationale edit"
    );
    repo.write_file(prin_rel, &prin_updated);
    let head_sha = repo.commit_all("docs: clarify principle rationale");

    let root = repo
        .path()
        .canonicalize()
        .expect("canonicalize fixture root");
    VisionFixture {
        repo,
        root,
        v1_sha,
        head_sha,
    }
}

fn assert_git_clean(repo: &TempGitRepo) {
    let status = repo.git(&["status", "--porcelain"]);
    assert!(
        status.trim().is_empty(),
        "expected clean git working tree, got:\n{status}"
    );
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

        // Drain stderr continuously so tracing output can never fill the pipe buffer.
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
        writeln!(stdin, "{line}").expect("write JSON-RPC line to stdin");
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
            panic!(
                "stdout line was not valid JSON-RPC (possible stderr leak): {err}\nline: {line:?}"
            )
        });
        assert_eq!(
            parsed["jsonrpc"].as_str(),
            Some("2.0"),
            "stdout line missing jsonrpc 2.0 envelope: {parsed}"
        );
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
        assert_eq!(
            resp["id"].as_u64(),
            Some(id),
            "JSON-RPC response id mismatch for {method}: {resp}"
        );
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
                    "name": "doctree-mcp-e2e-test",
                    "version": "0.1.0",
                },
            }),
        );
        assert_eq!(
            init_result["serverInfo"]["name"].as_str(),
            Some("doctree-mcp"),
            "unexpected serverInfo: {init_result}"
        );
        assert!(
            init_result["capabilities"].get("tools").is_some(),
            "server should advertise tools capability: {init_result}"
        );

        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        }));

        init_result
    }

    fn list_tools(&mut self) -> Vec<String> {
        let result = self.request("tools/list", &json!({}));
        let tools = result["tools"].as_array().expect("tools array");
        let mut names: Vec<String> = tools
            .iter()
            .map(|t| t["name"].as_str().expect("tool name string").to_owned())
            .collect();
        names.sort();
        names
    }

    fn call_tool(&mut self, name: &str, arguments: &Value) -> Value {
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
            let text = result["content"][0]["text"].as_str().unwrap_or_else(|| {
                panic!(
                    "tool '{name}' returned neither structuredContent nor text content: {result}"
                )
            });
            serde_json::from_str(text).unwrap_or_else(|err| {
                panic!("tool '{name}' text content was not valid JSON: {err}\ntext: {text}")
            })
        });

        assert_eq!(
            envelope["untrusted_data_notice"].as_str(),
            Some(UNTRUSTED_DATA_NOTICE),
            "tool '{name}' missing untrusted_data_notice: {envelope}"
        );
        assert_eq!(
            envelope["truncated"].as_bool(),
            Some(false),
            "tool '{name}' unexpectedly truncated: {envelope}"
        );

        let serialized_len = serde_json::to_vec(&envelope)
            .expect("serialize envelope")
            .len() as u64;
        assert_eq!(
            envelope["bytes_returned"].as_u64(),
            Some(serialized_len),
            "tool '{name}' bytes_returned mismatch: {envelope}"
        );

        envelope["data"].clone()
    }

    fn shutdown(mut self) -> String {
        drop(self.stdin.take());

        // Ensure no trailing non-JSON-RPC garbage appears on stdout before EOF.
        let mut trailing = String::new();
        let bytes = self
            .stdout
            .read_to_string(&mut trailing)
            .expect("drain remaining stdout");
        assert!(
            bytes == 0,
            "unexpected trailing stdout output after stdin close: {trailing:?}"
        );

        let status = self.child.wait().expect("wait for doctree-mcp exit");
        let stderr_bytes = self
            .stderr_handle
            .take()
            .expect("stderr handle")
            .join()
            .expect("join stderr reader");
        let stderr_text = String::from_utf8_lossy(&stderr_bytes).into_owned();
        assert!(
            status.success(),
            "doctree-mcp exited with {status}; stderr:\n{stderr_text}"
        );
        stderr_text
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

fn assert_core_read_tools(client: &mut McpStdioClient, fixture: &VisionFixture) {
    // 1. get_item
    let item = client.call_tool(
        "get_item",
        &json!({"id": "PV-7K2M9P4X", "include_ext": true}),
    );
    assert_eq!(item["id"].as_str(), Some("PV-7K2M9P4X"));
    assert_eq!(item["doc"].as_str(), Some("vision"));
    assert_eq!(item["kind"].as_str(), Some("invariant"));
    assert!(
        item["ext"]["hardware"].is_object(),
        "expected ext.hardware: {item}"
    );
    assert_ne!(
        item["last_commit_sha"].as_str(),
        Some(fixture.v1_sha.as_str()),
        "PV-7K2M9P4X last_commit_sha should reflect the post-v1.0 normative edit"
    );

    // 2. get_subtree
    let subtree = client.call_tool(
        "get_subtree",
        &json!({"node_id": "sec-dod", "depth": 2, "limit": 10, "offset": 0}),
    );
    assert_eq!(subtree["node_id"].as_str(), Some("sec-dod"));
    let subtree_items = subtree["items"].as_array().expect("subtree items array");
    assert!(
        subtree_items
            .iter()
            .any(|it| it["id"].as_str() == Some("PV-9R4T6W1N")),
        "expected PV-9R4T6W1N in sec-dod subtree: {subtree}"
    );

    // 3. get_outline
    let outline = client.call_tool("get_outline", &json!({"doc": "vision"}));
    assert_eq!(outline["doc"].as_str(), Some("vision"));
    let outline_nodes = outline["nodes"].as_array().expect("outline nodes array");
    for expected_node in [
        "sec-problem",
        "sec-principles",
        "sec-invariants",
        "sec-dod",
        "sec-dod-matrix",
    ] {
        assert!(
            outline_nodes
                .iter()
                .any(|n| n["node_id"].as_str() == Some(expected_node)),
            "missing outline node '{expected_node}' in {outline}"
        );
    }

    // 4. search_items
    let search = client.call_tool(
        "search_items",
        &json!({"query": "homeostasis", "limit": 10, "offset": 0}),
    );
    let hits = search["hits"].as_array().expect("search hits array");
    assert!(
        hits.iter().any(|h| h["id"].as_str() == Some("PV-7K2M9P4X")),
        "expected PV-7K2M9P4X in search results: {search}"
    );

    // 5. trace_upstream
    let upstream = client.call_tool(
        "trace_upstream",
        &json!({"id": "PV-7K2M9P4X", "max_depth": 3}),
    );
    let up_nodes = upstream["nodes"].as_array().expect("upstream nodes array");
    assert!(
        up_nodes
            .iter()
            .any(|n| n["id"].as_str() == Some("PV-9R4T6W1N")
                && n["relation"].as_str() == Some("verifies")),
        "expected PV-9R4T6W1N verifies PV-7K2M9P4X upstream: {upstream}"
    );

    // 6. trace_downstream
    let downstream = client.call_tool(
        "trace_downstream",
        &json!({"id": "PV-7K2M9P4X", "max_depth": 3}),
    );
    let down_nodes = downstream["nodes"]
        .as_array()
        .expect("downstream nodes array");
    assert!(
        down_nodes
            .iter()
            .any(|n| n["id"].as_str() == Some("PV-5M8P2R6C")
                && n["relation"].as_str() == Some("justified_by")),
        "expected PV-5M8P2R6C justified_by downstream: {downstream}"
    );
    assert!(
        down_nodes
            .iter()
            .any(|n| n["id"].as_str() == Some("PV-9R4T6W1N")
                && n["relation"].as_str() == Some("verified_by")),
        "expected PV-9R4T6W1N verified_by downstream: {downstream}"
    );
}

fn assert_analysis_tools(client: &mut McpStdioClient) {
    // 7. impact_analysis
    let impact = client.call_tool(
        "impact_analysis",
        &json!({
            "id": "PV-7K2M9P4X",
            "proposed_statement": "The core must enforce a strict 128 MiB memory ceiling.",
            "max_depth": 3,
        }),
    );
    assert_eq!(impact["item"]["id"].as_str(), Some("PV-7K2M9P4X"));
    assert_eq!(
        impact["item"]["normative_hash_changed"].as_bool(),
        Some(true)
    );
    assert!(
        impact["item"]["proposed_normative_hash"].is_string(),
        "expected proposed_normative_hash: {impact}"
    );
    assert!(
        !impact["affected_edges"]
            .as_array()
            .expect("affected_edges")
            .is_empty(),
        "expected affected_edges: {impact}"
    );
    assert!(
        !impact["affected_sections"]
            .as_array()
            .expect("affected_sections")
            .is_empty(),
        "expected affected_sections: {impact}"
    );

    // 8. list_suspect_links
    let suspects = client.call_tool(
        "list_suspect_links",
        &json!({"doc": "vision", "limit": 10, "offset": 0}),
    );
    let suspect_links = suspects["suspect_links"]
        .as_array()
        .expect("suspect_links array");
    assert!(
        suspect_links.iter().any(|l| {
            l["src_id"].as_str() == Some("PV-9R4T6W1N")
                && l["relation"].as_str() == Some("verifies")
                && l["dst_id"].as_str() == Some("PV-7K2M9P4X")
        }),
        "expected suspect edge PV-9R4T6W1N --verifies--> PV-7K2M9P4X: {suspects}"
    );

    // 9. coverage_report
    let coverage = client.call_tool("coverage_report", &json!({"doc": "vision"}));
    assert_eq!(coverage["total_items"].as_u64(), Some(5));
    assert_eq!(coverage["suspect_link_count"].as_u64(), Some(1));
    assert!(
        coverage["unratified_count"].as_u64().unwrap_or(0) >= 1,
        "expected unratified PV-7K2M9P4X after normative edit: {coverage}"
    );
}

fn assert_git_and_render_tools(client: &mut McpStdioClient, fixture: &VisionFixture) {
    // 10. diff_refs
    let diff = client.call_tool(
        "diff_refs",
        &json!({"base_ref": "v1.0", "head_ref": "HEAD"}),
    );
    assert_eq!(diff["base_ref"].as_str(), Some("v1.0"));
    assert_eq!(diff["head_ref"].as_str(), Some("HEAD"));
    assert!(
        diff["modified_normative"]
            .as_array()
            .expect("modified_normative")
            .iter()
            .any(|c| c["id"].as_str() == Some("PV-7K2M9P4X")),
        "expected PV-7K2M9P4X in modified_normative: {diff}"
    );
    assert!(
        diff["modified_cosmetic"]
            .as_array()
            .expect("modified_cosmetic")
            .iter()
            .any(|c| c["id"].as_str() == Some("PV-5M8P2R6C")),
        "expected PV-5M8P2R6C in modified_cosmetic: {diff}"
    );

    // 11. get_provenance
    let prov = client.call_tool("get_provenance", &json!({"id": "PV-7K2M9P4X"}));
    assert_eq!(prov["id"].as_str(), Some("PV-7K2M9P4X"));
    assert_eq!(
        prov["first_commit_sha"].as_str(),
        Some(fixture.v1_sha.as_str())
    );
    assert_ne!(
        prov["last_commit_sha"].as_str(),
        prov["first_commit_sha"].as_str(),
        "expected distinct first/last commit SHAs after edit: {prov}"
    );
    assert_eq!(prov["origin_author"].as_str(), Some("@lead-architect"));

    let prin_prov = client.call_tool("get_provenance", &json!({"id": "PV-5M8P2R6C"}));
    assert_eq!(
        prin_prov["last_commit_sha"].as_str(),
        Some(fixture.head_sha.as_str()),
        "expected PV-5M8P2R6C last_commit_sha to match HEAD: {prin_prov}"
    );

    // 12. render_preview
    let preview = client.call_tool(
        "render_preview",
        &json!({
            "doc": "vision",
            "node_id": "sec-invariants",
            "include_drafts": false,
        }),
    );
    let md = preview["markdown"].as_str().expect("markdown string");
    assert!(md.contains("PV-7K2M9P4X"), "preview missing item ID:\n{md}");
    assert!(
        md.contains("Bounded Resource Homeostasis"),
        "preview missing item title:\n{md}"
    );
}

#[test]
fn stdio_e2e_all_twelve_read_tools_and_clean_git_status() {
    let fixture = build_multi_commit_vision_repo();
    let mut client = McpStdioClient::spawn(&fixture.root, true);

    let init = client.initialize();
    assert!(
        init["instructions"]
            .as_str()
            .is_some_and(|s| s.contains(UNTRUSTED_DATA_NOTICE)),
        "initialize instructions should include untrusted data notice: {init}"
    );

    let tool_names = client.list_tools();
    let expected: Vec<String> = EXPECTED_READ_TOOLS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(tool_names, expected, "expected exact 14 read tools");
    for write_tool in FORBIDDEN_WRITE_TOOLS {
        assert!(
            !tool_names.iter().any(|t| t == write_tool),
            "write tool '{write_tool}' must not be exposed in --read-only mode"
        );
    }

    assert_core_read_tools(&mut client, &fixture);
    assert_analysis_tools(&mut client);
    assert_git_and_render_tools(&mut client, &fixture);

    let stderr_text = client.shutdown();
    assert!(
        stderr_text.contains("Starting doctree-mcp"),
        "expected structured startup log on stderr, got:\n{stderr_text}"
    );
    assert_git_clean(&fixture.repo);
}

#[test]
fn cache_deletion_and_restart_produces_identical_outputs() {
    let fixture = build_multi_commit_vision_repo();
    let db_path = fixture.root.join(".cache/doctree.db");

    let run_queries = |root: &Path| {
        let mut client = McpStdioClient::spawn(root, true);
        client.initialize();
        let get_item = client.call_tool(
            "get_item",
            &json!({"id": "PV-7K2M9P4X", "include_ext": true}),
        );
        let search = client.call_tool(
            "search_items",
            &json!({"query": "homeostasis", "limit": 20, "offset": 0}),
        );
        let impact = client.call_tool(
            "impact_analysis",
            &json!({
                "id": "PV-7K2M9P4X",
                "proposed_statement": "The core must stay within a strict 128 MiB budget.",
                "max_depth": 3,
            }),
        );
        let coverage = client.call_tool("coverage_report", &json!({"doc": "vision"}));
        client.shutdown();
        (get_item, search, impact, coverage)
    };

    let first = run_queries(&fixture.root);
    assert!(
        db_path.is_file(),
        "expected .cache/doctree.db to be created"
    );

    std::fs::remove_file(&db_path).expect("delete .cache/doctree.db");
    assert!(
        !db_path.exists(),
        "cache DB should be deleted before restart"
    );

    let second = run_queries(&fixture.root);
    assert!(
        db_path.is_file(),
        "expected .cache/doctree.db to be rebuilt"
    );

    assert_eq!(first.0, second.0, "get_item mismatch after cache rebuild");
    assert_eq!(
        first.1, second.1,
        "search_items mismatch after cache rebuild"
    );
    assert_eq!(
        first.2, second.2,
        "impact_analysis mismatch after cache rebuild"
    );
    assert_eq!(
        first.3, second.3,
        "coverage_report mismatch after cache rebuild"
    );
    assert_git_clean(&fixture.repo);
}

struct ReaderExpectations {
    normative_hash: String,
    outline_len: usize,
    downstream_len: usize,
    coverage: doctree_store::CoverageReport,
}

fn run_reader_loop(
    reader_idx: usize,
    db_path: &Path,
    stop: &AtomicBool,
    barrier: &Barrier,
    expected: &ReaderExpectations,
) -> usize {
    let backend = SqliteBackend::open(db_path)
        .unwrap_or_else(|e| panic!("reader {reader_idx} initial open failed: {e}"));
    barrier.wait();

    let mut iterations = 0usize;
    while !stop.load(Ordering::Acquire) || iterations < 10 {
        // Mix inode-pinned reads, periodic reload(), and fresh open() calls
        // to exercise both old-inode stability and post-rename opens.
        if iterations % 7 == 0 {
            backend
                .reload()
                .unwrap_or_else(|e| panic!("reader {reader_idx} reload failed: {e}"));
        }

        let reopened = if iterations % 2 == 1 {
            Some(
                SqliteBackend::open(db_path)
                    .unwrap_or_else(|e| panic!("reader {reader_idx} reopen failed: {e}")),
            )
        } else {
            None
        };
        let target = reopened.as_ref().unwrap_or(&backend);

        let item = target
            .get_item("PV-7K2M9P4X", true)
            .unwrap_or_else(|e| panic!("reader {reader_idx} get_item error: {e}"))
            .unwrap_or_else(|| panic!("reader {reader_idx} saw missing PV-7K2M9P4X"));
        assert_eq!(
            item.normative_hash, expected.normative_hash,
            "torn item read"
        );

        let search = target
            .search_items(&SearchQuery {
                query: "homeostasis".to_owned(),
                doc: Some("vision".to_owned()),
                kind: None,
                status: None,
                tags: Vec::new(),
                limit: 20,
                offset: 0,
            })
            .unwrap_or_else(|e| panic!("reader {reader_idx} search_items error: {e}"));
        assert!(search.total >= 2, "torn search read: {search:?}");

        let outline = target
            .get_outline("vision")
            .unwrap_or_else(|e| panic!("reader {reader_idx} get_outline error: {e}"));
        assert_eq!(outline.len(), expected.outline_len, "torn outline read");

        let downstream = target
            .trace_downstream("PV-7K2M9P4X", None, 3)
            .unwrap_or_else(|e| panic!("reader {reader_idx} trace_downstream error: {e}"));
        assert_eq!(
            downstream.len(),
            expected.downstream_len,
            "torn trace_downstream read"
        );

        let cov = target
            .coverage_report(Some("vision"))
            .unwrap_or_else(|e| panic!("reader {reader_idx} coverage_report error: {e}"));
        assert_eq!(cov, expected.coverage, "torn coverage_report read");

        iterations += 1;
    }
    iterations
}

#[test]
fn concurrent_readers_during_atomic_rebuild_swaps() {
    let fixture = build_multi_commit_vision_repo();
    let db_path = fixture.root.join(".cache/doctree.db");
    rebuild_db(&fixture.root, &db_path).expect("initial rebuild_db");

    let baseline = SqliteBackend::open(&db_path).expect("open baseline sqlite backend");
    let expected_item = baseline
        .get_item("PV-7K2M9P4X", true)
        .expect("baseline get_item")
        .expect("PV-7K2M9P4X exists");
    let expected = Arc::new(ReaderExpectations {
        normative_hash: expected_item.normative_hash,
        outline_len: baseline
            .get_outline("vision")
            .expect("baseline outline")
            .len(),
        downstream_len: baseline
            .trace_downstream("PV-7K2M9P4X", None, 3)
            .expect("baseline trace_downstream")
            .len(),
        coverage: baseline
            .coverage_report(Some("vision"))
            .expect("baseline coverage"),
    });
    assert_eq!(expected.coverage.total_items, 5);
    assert_eq!(expected.coverage.suspect_link_count, 1);

    let reader_count = 6usize;
    let rebuild_iterations = 15usize;
    let stop = Arc::new(AtomicBool::new(false));
    let start_barrier = Arc::new(Barrier::new(reader_count + 1));

    let handles: Vec<JoinHandle<usize>> = (0..reader_count)
        .map(|reader_idx| {
            let db_path = db_path.clone();
            let stop = Arc::clone(&stop);
            let barrier = Arc::clone(&start_barrier);
            let expected = Arc::clone(&expected);
            thread::spawn(move || run_reader_loop(reader_idx, &db_path, &stop, &barrier, &expected))
        })
        .collect();

    let root = fixture.root.clone();
    let writer_db_path = db_path.clone();
    let writer_stop = Arc::clone(&stop);
    let writer_barrier = Arc::clone(&start_barrier);
    let writer = thread::spawn(move || {
        writer_barrier.wait();
        for iter in 0..rebuild_iterations {
            let summary = rebuild_db(&root, &writer_db_path)
                .unwrap_or_else(|e| panic!("rebuild_db iteration {iter} failed: {e}"));
            assert_eq!(
                summary.items_total, 5,
                "unexpected item count in rebuild {iter}"
            );
            assert_eq!(
                summary.suspect_links, 1,
                "unexpected suspect_links count in rebuild {iter}"
            );
        }
        writer_stop.store(true, Ordering::Release);
    });

    writer.join().expect("writer thread panicked");
    for (idx, handle) in handles.into_iter().enumerate() {
        let count = handle
            .join()
            .unwrap_or_else(|_| panic!("reader thread {idx} panicked"));
        assert!(count >= 10, "reader {idx} ran too few iterations: {count}");
    }

    assert_git_clean(&fixture.repo);
}
