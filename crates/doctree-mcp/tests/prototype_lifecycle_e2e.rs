//! Full 10-step human + agent prototype lifecycle end-to-end test (WP-3.5).
//!
//! Exercises the complete Phases 1–3 workflow over stdio JSON-RPC (`doctree-mcp`
//! in read-write mode) and CLI commands (`doctree`) on a fresh temporary Git
//! repository seeded from `examples/vision/`.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::OnceLock;
use std::thread::{self, JoinHandle};

use doctree_git::test_support::TempGitRepo;
use doctree_mcp::UNTRUSTED_DATA_NOTICE;
use serde_json::{Value, json};

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
const SESSION_ID: &str = "agent-demo";
const EXPECTED_BRANCH: &str = "doctree-agent/agent-demo";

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

const EXPECTED_WRITE_TOOLS: &[&str] = &[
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

fn seed_vision_repo() -> (TempGitRepo, PathBuf, String) {
    let repo = TempGitRepo::new();
    let vision_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    repo.copy_dir(&vision_src, "");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    let initial_sha = repo.commit_all("chore: initial vision specification");
    let root = repo.path().canonicalize().expect("canonicalize repo root");
    (repo, root, initial_sha)
}

struct McpStdioClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr_handle: Option<JoinHandle<Vec<u8>>>,
    next_id: u64,
}

impl McpStdioClient {
    fn spawn_read_write(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_doctree-mcp"))
            .arg("--root")
            .arg(root)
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
                    "name": "prototype-lifecycle-e2e",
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

    fn list_tools(&mut self) -> Vec<String> {
        let result = self.request("tools/list", &json!({}));
        let tools = result["tools"].as_array().expect("tools array");
        let mut names: Vec<String> = tools
            .iter()
            .map(|t| t["name"].as_str().expect("tool name").to_owned())
            .collect();
        names.sort();
        names
    }

    fn call_tool_raw(&mut self, name: &str, arguments: &Value) -> Value {
        self.request(
            "tools/call",
            &json!({
                "name": name,
                "arguments": arguments,
            }),
        )
    }

    fn call_tool_ok(&mut self, name: &str, arguments: &Value) -> Value {
        let result = self.call_tool_raw(name, arguments);
        assert_ne!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "tool '{name}' returned isError=true: {result}"
        );

        let envelope = result.get("structuredContent").cloned().unwrap_or_else(|| {
            let text = result["content"][0]["text"]
                .as_str()
                .expect("tool response content");
            serde_json::from_str(text).expect("valid JSON envelope")
        });
        assert_eq!(
            envelope["untrusted_data_notice"].as_str(),
            Some(UNTRUSTED_DATA_NOTICE),
            "tool '{name}' missing untrusted_data_notice"
        );
        envelope["data"].clone()
    }

    fn call_tool_err(&mut self, name: &str, arguments: &Value) -> Value {
        let result = self.call_tool_raw(name, arguments);
        assert_eq!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "expected tool '{name}' to return isError=true, got: {result}"
        );
        result.get("structuredContent").cloned().unwrap_or_else(|| {
            let text = result["content"][0]["text"]
                .as_str()
                .expect("tool error text");
            serde_json::from_str(text).unwrap_or_else(|_| json!({ "error": text }))
        })
    }

    fn shutdown(mut self) -> String {
        drop(self.stdin.take());
        let mut trailing = String::new();
        let bytes = self
            .stdout
            .read_to_string(&mut trailing)
            .expect("drain stdout");
        assert_eq!(bytes, 0, "unexpected trailing stdout: {trailing:?}");

        let status = self.child.wait().expect("wait for doctree-mcp");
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

fn assert_has_suspect_verifies_edge(suspects: &Value) {
    let arr = suspects.as_array().expect("suspect_links array");
    assert!(
        arr.iter().any(|l| {
            l["src_id"].as_str() == Some("PV-9R4T6W1N")
                && l["relation"].as_str() == Some("verifies")
                && l["dst_id"].as_str() == Some("PV-7K2M9P4X")
        }),
        "expected suspect link PV-9R4T6W1N --verifies--> PV-7K2M9P4X, got: {suspects}"
    );
}

fn run_steps_1_and_2(
    client: &mut McpStdioClient,
    root: &Path,
    proposed_stmt: &str,
) -> (String, String) {
    // Step 1: Initialize read-write doctree-mcp and assert all 23 tools are exposed.
    let init = client.initialize();
    assert!(
        init["instructions"]
            .as_str()
            .is_some_and(|s| s.contains(UNTRUSTED_DATA_NOTICE))
    );

    let mut expected_tools: Vec<String> = EXPECTED_READ_TOOLS
        .iter()
        .chain(EXPECTED_WRITE_TOOLS.iter())
        .map(|s| (*s).to_owned())
        .collect();
    expected_tools.sort();
    let listed_tools = client.list_tools();
    assert_eq!(listed_tools.len(), 23, "expected 14 read + 9 write tools");
    assert_eq!(listed_tools, expected_tools);

    // Step 2: Agent reads PV-7K2M9P4X, searches, and previews impact.
    let item = client.call_tool_ok(
        "get_item",
        &json!({ "id": "PV-7K2M9P4X", "include_ext": true }),
    );
    assert_eq!(item["id"].as_str(), Some("PV-7K2M9P4X"));
    assert_eq!(item["doc"].as_str(), Some("vision"));
    let original_main_toml = fs::read_to_string(root.join("docs/vision/items/7K/PV-7K2M9P4X.toml"))
        .expect("read original PV-7K2M9P4X.toml");

    let search = client.call_tool_ok(
        "search_items",
        &json!({ "query": "homeostasis", "limit": 10, "offset": 0 }),
    );
    assert!(
        search["hits"]
            .as_array()
            .is_some_and(|hits| hits.iter().any(|h| h["id"] == "PV-7K2M9P4X")),
        "expected PV-7K2M9P4X in search results: {search}"
    );

    let impact = client.call_tool_ok(
        "impact_analysis",
        &json!({
            "id": "PV-7K2M9P4X",
            "proposed_statement": proposed_stmt,
            "max_depth": 3,
        }),
    );
    assert_eq!(impact["item"]["normative_hash_changed"], true);
    let predicted_hash = impact["item"]["proposed_normative_hash"]
        .as_str()
        .expect("proposed_normative_hash")
        .to_owned();
    assert!(
        impact["newly_suspect_links"]
            .as_array()
            .is_some_and(|edges| edges.iter().any(|e| {
                e["src_id"] == "PV-9R4T6W1N"
                    && e["relation"] == "verifies"
                    && e["dst_id"] == "PV-7K2M9P4X"
            })),
        "expected impact_analysis to predict newly suspect link: {impact}"
    );

    (original_main_toml, predicted_hash)
}

fn run_steps_3_to_5(
    client: &mut McpStdioClient,
    repo: &TempGitRepo,
    root: &Path,
    initial_sha: &str,
    proposed_stmt: &str,
    original_main_toml: &str,
    predicted_hash: &str,
) {
    // Step 3: Agent proposes normative statement edit inside isolated worktree.
    let edit = client.call_tool_ok(
        "propose_item_edit",
        &json!({
            "session_id": SESSION_ID,
            "id": "PV-7K2M9P4X",
            "base_sha": initial_sha,
            "patch": { "statement": proposed_stmt },
            "dry_run": false,
        }),
    );
    assert_eq!(edit["branch"].as_str(), Some(EXPECTED_BRANCH));
    assert_eq!(edit["base_sha"].as_str(), Some(initial_sha));
    assert_eq!(edit["normative_hash"].as_str(), Some(predicted_hash));
    assert_eq!(edit["normative_hash_changed"], true);
    let edit_sha = edit["new_sha"].as_str().expect("new_sha").to_owned();
    let diff = edit["diff"].as_str().expect("unified diff");
    assert!(
        diff.contains("docs/vision/items/7K/PV-7K2M9P4X.toml"),
        "diff should reference PV-7K2M9P4X.toml:\n{diff}"
    );
    assert!(
        diff.contains("strict 256 MiB memory ceiling"),
        "diff should include proposed statement edit:\n{diff}"
    );

    // Verify `main` is completely untouched by the agent's worktree commit.
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), initial_sha);
    let main_toml_after_agent =
        fs::read_to_string(root.join("docs/vision/items/7K/PV-7K2M9P4X.toml"))
            .expect("re-read main PV-7K2M9P4X.toml");
    assert_eq!(main_toml_after_agent, original_main_toml);

    // Step 4: Agent attempts to self-approve `review.reviewed_hash` -> rejected.
    let rejected = client.call_tool_err(
        "propose_item_edit",
        &json!({
            "session_id": SESSION_ID,
            "id": "PV-7K2M9P4X",
            "base_sha": edit_sha,
            "patch": { "review": { "reviewed_hash": predicted_hash } },
            "dry_run": false,
        }),
    );
    let err_msg = rejected["error"].as_str().unwrap_or_default().to_owned();
    assert!(
        err_msg.contains("forbidden") && err_msg.contains("review.reviewed_hash"),
        "expected forbidden field rejection for review.reviewed_hash, got: {rejected}"
    );

    // Step 5: Agent runs `validate_worktree`.
    let validation = client.call_tool_ok("validate_worktree", &json!({ "session_id": SESSION_ID }));
    assert_eq!(
        validation["valid"], true,
        "expected valid schema/render/fmt: {validation}"
    );
    assert_eq!(validation["validation_report"]["render_ok"], true);
    assert_eq!(validation["validation_report"]["format_ok"], true);
    assert!(
        validation["unratified_items"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|u| u["id"] == "PV-7K2M9P4X")),
        "expected PV-7K2M9P4X to be unratified in worktree: {validation}"
    );
    assert_has_suspect_verifies_edge(&validation["suspect_links"]);
}

#[test]
fn full_ten_step_prototype_human_agent_lifecycle() {
    let (repo, root, initial_sha) = seed_vision_repo();
    let proposed_stmt = "The core must enforce a strict 256 MiB memory ceiling while consolidating or pruning redundant structure.";

    // Step 1 (part A): Index repository via `doctree index --rebuild`.
    assert_doctree_ok(&root, &["index", "--rebuild"]);
    assert!(root.join(".cache/doctree.db").is_file());

    // Step 1 (part B): Spawn read-write `doctree-mcp --root <repo>` over stdio.
    let mut client = McpStdioClient::spawn_read_write(&root);

    let (original_main_toml, predicted_hash) = run_steps_1_and_2(&mut client, &root, proposed_stmt);
    run_steps_3_to_5(
        &mut client,
        &repo,
        &root,
        &initial_sha,
        proposed_stmt,
        &original_main_toml,
        &predicted_hash,
    );

    // Step 6: Record pre_merge_sha, merge `doctree-agent/agent-demo` into `main`,
    // and verify `doctree check-ratification --base <pre_merge_sha>` exits 0.
    let pre_merge_sha = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(pre_merge_sha, initial_sha);
    repo.git(&[
        "merge",
        "--no-ff",
        EXPECTED_BRANCH,
        "-m",
        "Merge agent-demo proposal",
    ]);
    assert_doctree_ok(&root, &["check-ratification", "--base", &pre_merge_sha]);

    // Step 7: Re-index and confirm `list_suspect_links` flags PV-9R4T6W1N -> PV-7K2M9P4X.
    assert_doctree_ok(&root, &["index", "--rebuild"]);
    let suspects_after_merge = client.call_tool_ok(
        "list_suspect_links",
        &json!({ "doc": "vision", "limit": 20, "offset": 0 }),
    );
    assert_has_suspect_verifies_edge(&suspects_after_merge["suspect_links"]);

    // Step 8: Human ratifies the item, approves the link, renders, and strictly validates.
    assert_doctree_ok(
        &root,
        &["ratify", "PV-7K2M9P4X", "--signer", "@lead-architect"],
    );
    assert_doctree_ok(
        &root,
        &[
            "approve-link",
            "PV-9R4T6W1N",
            "verifies",
            "PV-7K2M9P4X",
            "--signer",
            "@qa-lead",
        ],
    );
    assert_doctree_ok(&root, &["render"]);
    assert_doctree_ok(&root, &["validate", "--strict", "--check-coverage"]);

    // Step 9: Re-index; suspect links empty, unratified_count == 0, `render --check` exits 0.
    assert_doctree_ok(&root, &["index", "--rebuild"]);
    let suspects_after_ratify = client.call_tool_ok(
        "list_suspect_links",
        &json!({ "doc": "vision", "limit": 20, "offset": 0 }),
    );
    assert_eq!(
        suspects_after_ratify["suspect_links"]
            .as_array()
            .expect("suspect_links array")
            .len(),
        0,
        "expected no suspect links after human approval: {suspects_after_ratify}"
    );
    let coverage = client.call_tool_ok("coverage_report", &json!({ "doc": "vision" }));
    assert_eq!(
        coverage["unratified_count"].as_u64(),
        Some(0),
        "expected unratified_count == 0: {coverage}"
    );
    assert_eq!(
        coverage["suspect_link_count"].as_u64(),
        Some(0),
        "expected suspect_link_count == 0: {coverage}"
    );
    assert_doctree_ok(&root, &["render", "--check"]);

    // Shut down MCP server cleanly before removing cache and worktrees.
    let stderr_text = client.shutdown();
    assert!(
        stderr_text.contains("Starting doctree-mcp"),
        "expected startup tracing log on stderr, got:\n{stderr_text}"
    );

    // Step 10: Run `doctree gc-cache --all` and verify `.worktrees/` and `.cache/` are clean.
    assert_doctree_ok(&root, &["gc-cache", "--all"]);
    assert!(
        !root.join(".worktrees").exists(),
        "expected .worktrees/ to be cleaned by gc-cache --all"
    );
    assert!(
        !root.join(".cache").exists(),
        "expected .cache/ to be cleaned by gc-cache --all"
    );
}
