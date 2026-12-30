//! Stdio JSON-RPC protocol tests for WP-5.3 layered AI guidance:
//! `initialize` capabilities & instructions, `prompts/list`, `prompts/get`,
//! `resources/list`, `resources/read`, and unknown-URI / invalid-arg errors.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread::{self, JoinHandle};

use doctree_git::test_support::TempGitRepo;
use doctree_mcp::UNTRUSTED_DATA_NOTICE;
use doctree_mcp::prompts::{PROMPT_DECOMPOSE_VISION, PROMPT_INGEST_DOCUMENT};
use doctree_mcp::resources::{
    ALL_RESOURCE_URIS, URI_GUIDANCE_ARCHITECTURE, URI_GUIDANCE_INGESTION,
    URI_GUIDANCE_REQUIREMENTS, URI_GUIDANCE_VISION, URI_WORKSPACE_OVERVIEW,
};
use serde_json::{Value, json};

fn build_vision_repo() -> (TempGitRepo, PathBuf) {
    let repo = TempGitRepo::new();
    let vision_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    repo.copy_dir(&vision_src, "");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    let _sha = repo.commit_all("chore: seed vision fixture");
    let root = repo.path().canonicalize().expect("canonicalize repo root");
    (repo, root)
}

struct StdioClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr_handle: Option<JoinHandle<Vec<u8>>>,
    next_id: u64,
}

impl StdioClient {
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
            .expect("spawn doctree-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut stderr = child.stderr.take().expect("stderr");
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

    fn send_raw(&mut self, method: &str, params: &Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let line = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .expect("serialize request");
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{line}").expect("write request");
        stdin.flush().expect("flush");

        let mut resp_line = String::new();
        let n = self
            .stdout
            .read_line(&mut resp_line)
            .expect("read response");
        assert!(n > 0, "unexpected EOF");
        serde_json::from_str(&resp_line).expect("parse response")
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        let parsed = self.send_raw(method, params);
        assert!(
            parsed.get("error").is_none(),
            "unexpected rpc error: {parsed}"
        );
        parsed["result"].clone()
    }

    fn request_expect_error(&mut self, method: &str, params: &Value) -> Value {
        let parsed = self.send_raw(method, params);
        assert!(
            parsed.get("error").is_some(),
            "expected rpc error, got: {parsed}"
        );
        parsed["error"].clone()
    }

    fn notify(&mut self, method: &str) {
        let line = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "method": method,
        }))
        .expect("serialize notify");
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{line}").expect("write notify");
        stdin.flush().expect("flush");
    }

    fn shutdown(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait");
        let stderr = self
            .stderr_handle
            .take()
            .expect("stderr")
            .join()
            .expect("join stderr");
        assert!(
            status.success(),
            "exit {status}; stderr: {}",
            String::from_utf8_lossy(&stderr)
        );
    }
}

fn initialize(client: &mut StdioClient) -> Value {
    let init = client.request(
        "initialize",
        &json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "wp53-test", "version": "0.1.0" },
        }),
    );
    client.notify("notifications/initialized");
    init
}

#[test]
fn stdio_initialize_prompts_and_resources_contract() {
    let (_repo, root) = build_vision_repo();
    let mut client = StdioClient::spawn(&root, true);

    verify_initialize(&mut client);
    verify_prompts(&mut client);
    verify_resources(&mut client);

    client.shutdown();
}

fn verify_initialize(client: &mut StdioClient) {
    let init = initialize(client);
    let caps = &init["capabilities"];
    assert!(
        caps.get("tools").is_some(),
        "missing tools capability: {init}"
    );
    assert!(
        caps.get("prompts").is_some(),
        "missing prompts capability: {init}"
    );
    assert!(
        caps.get("resources").is_some(),
        "missing resources capability: {init}"
    );

    let instructions = init["instructions"]
        .as_str()
        .expect("initialize instructions string");
    assert!(
        instructions.contains("doctree://workspace/overview"),
        "missing workspace overview instruction: {instructions}"
    );
    assert!(
        instructions.contains("prepare_source_document"),
        "missing prepare_source_document instruction: {instructions}"
    );
    assert!(
        instructions.contains("propose_batch"),
        "missing propose_batch instruction: {instructions}"
    );
    assert!(
        instructions.contains(UNTRUSTED_DATA_NOTICE),
        "missing untrusted data notice in instructions: {instructions}"
    );
    assert!(
        instructions.contains("read-only"),
        "expected read-only mode note in instructions: {instructions}"
    );
}

fn verify_prompts(client: &mut StdioClient) {
    let prompts_res = client.request("prompts/list", &json!({}));
    let prompts = prompts_res["prompts"].as_array().expect("prompts array");
    assert_eq!(prompts.len(), 2, "expected 2 prompts: {prompts_res}");
    let prompt_names: Vec<&str> = prompts
        .iter()
        .map(|p| p["name"].as_str().expect("prompt name"))
        .collect();
    assert!(prompt_names.contains(&PROMPT_INGEST_DOCUMENT));
    assert!(prompt_names.contains(&PROMPT_DECOMPOSE_VISION));

    let vision_prompt = client.request(
        "prompts/get",
        &json!({
            "name": PROMPT_INGEST_DOCUMENT,
            "arguments": {
                "source_path": "docs/product-vision.md",
                "doc_slug": "vision",
                "profile": "vision",
            },
        }),
    );
    let vision_text = vision_prompt["messages"][0]["content"]["text"]
        .as_str()
        .expect("vision prompt text");
    assert!(vision_text.contains("docs/product-vision.md"));
    assert!(vision_text.contains("prepare_source_document"));
    assert!(vision_text.contains("propose_batch"));
    assert!(vision_text.contains("Profile Guide: `vision`"));
    assert!(
        vision_text.contains("Do **not** force artificial `The system shall ...` EARS wording")
    );
    assert!(vision_text.contains("Doctree Workspace Overview"));
    assert!(vision_text.contains("`vision`"));
    assert!(vision_text.contains("`PV`"));

    let req_prompt = client.request(
        "prompts/get",
        &json!({
            "name": PROMPT_INGEST_DOCUMENT,
            "arguments": {
                "source_path": "docs/sys-reqs.html",
                "profile": "requirements",
            },
        }),
    );
    let req_text = req_prompt["messages"][0]["content"]["text"]
        .as_str()
        .expect("requirements prompt text");
    assert!(req_text.contains("docs/sys-reqs.html"));
    assert!(req_text.contains("EARS Patterns"));
    assert!(req_text.contains("Ubiquitous"));
    assert!(req_text.contains("Event-driven"));
    assert!(req_text.contains("State-driven"));
    assert!(req_text.contains("Optional feature"));
    assert!(req_text.contains("Unwanted behavior"));
    assert!(req_text.contains("Doctree Workspace Overview"));

    let decomp_prompt = client.request(
        "prompts/get",
        &json!({
            "name": PROMPT_DECOMPOSE_VISION,
            "arguments": {
                "source_doc": "vision",
                "target_doc": "requirements",
                "section_node_id": "sec-01-goals",
            },
        }),
    );
    let decomp_text = decomp_prompt["messages"][0]["content"]["text"]
        .as_str()
        .expect("decompose prompt text");
    assert!(decomp_text.contains("`vision`"));
    assert!(decomp_text.contains("`requirements`"));
    assert!(decomp_text.contains("sec-01-goals"));
    assert!(decomp_text.contains("refines"));
    assert!(decomp_text.contains("EARS Patterns"));
    assert!(decomp_text.contains("Doctree Workspace Overview"));

    let missing_arg_err = client.request_expect_error(
        "prompts/get",
        &json!({
            "name": PROMPT_INGEST_DOCUMENT,
            "arguments": { "profile": "vision" },
        }),
    );
    assert_eq!(missing_arg_err["code"].as_i64(), Some(-32602));

    let bad_profile_err = client.request_expect_error(
        "prompts/get",
        &json!({
            "name": PROMPT_INGEST_DOCUMENT,
            "arguments": { "source_path": "docs/a.md", "profile": "bogus" },
        }),
    );
    assert_eq!(bad_profile_err["code"].as_i64(), Some(-32602));

    let unknown_prompt_err = client.request_expect_error(
        "prompts/get",
        &json!({
            "name": "does_not_exist",
            "arguments": {},
        }),
    );
    assert_eq!(unknown_prompt_err["code"].as_i64(), Some(-32602));
}

fn verify_resources(client: &mut StdioClient) {
    let resources_res = client.request("resources/list", &json!({}));
    let resources = resources_res["resources"]
        .as_array()
        .expect("resources array");
    let uris: Vec<&str> = resources
        .iter()
        .map(|r| r["uri"].as_str().expect("resource uri"))
        .collect();
    assert_eq!(uris.len(), ALL_RESOURCE_URIS.len());
    for expected in ALL_RESOURCE_URIS {
        assert!(uris.contains(expected), "missing URI {expected}: {uris:?}");
    }

    let overview = read_resource_text(client, URI_WORKSPACE_OVERVIEW);
    assert!(overview.contains("Doctree Workspace Overview"));
    assert!(overview.contains("`vision`"));
    assert!(overview.contains("`PV`"));
    assert!(overview.contains(UNTRUSTED_DATA_NOTICE));

    let ingestion = read_resource_text(client, URI_GUIDANCE_INGESTION);
    assert!(ingestion.contains("Plan-First Interactive Workflow"));
    assert!(ingestion.contains("legacy_html"));
    assert!(ingestion.contains("propose_batch"));

    let vision = read_resource_text(client, URI_GUIDANCE_VISION);
    assert!(vision.contains("Profile Guide: `vision`"));
    assert!(vision.contains("problem"));

    let reqs = read_resource_text(client, URI_GUIDANCE_REQUIREMENTS);
    assert!(reqs.contains("EARS Patterns"));
    assert!(reqs.contains("verified_by"));

    let arch = read_resource_text(client, URI_GUIDANCE_ARCHITECTURE);
    assert!(arch.contains("Profile Guide: `architecture`"));
    assert!(arch.contains("mermaid"));

    let err = client.request_expect_error(
        "resources/read",
        &json!({ "uri": "doctree://does/not/exist" }),
    );
    let code = err["code"].as_i64().expect("error code");
    assert!(
        code == -32002 || code == -32602,
        "expected resource_not_found (-32002) or invalid_params (-32602), got: {err}"
    );
    assert!(
        err["message"]
            .as_str()
            .unwrap_or_default()
            .contains("doctree://does/not/exist"),
        "unexpected error message: {err}"
    );
}

fn read_resource_text(client: &mut StdioClient, uri: &str) -> String {
    let res = client.request("resources/read", &json!({ "uri": uri }));
    let contents = res["contents"].as_array().expect("contents array");
    assert_eq!(contents.len(), 1, "expected 1 content item for {uri}");
    assert_eq!(contents[0]["uri"].as_str(), Some(uri));
    assert_eq!(contents[0]["mimeType"].as_str(), Some("text/markdown"));
    contents[0]["text"]
        .as_str()
        .expect("resource text")
        .to_owned()
}
