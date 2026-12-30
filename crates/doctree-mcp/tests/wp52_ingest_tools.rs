//! Integration tests for WP-5.2 read-only source extraction MCP tools
//! (`prepare_source_document` and `read_source_section`).

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread::{self, JoinHandle};

use doctree_git::test_support::TempGitRepo;
use doctree_ingest::{SourceFormat, extract_file};
use doctree_mcp::tools::ingest::{
    MAX_SOURCE_BYTES, PrepareSourceDocumentParams, ReadSourceSectionParams, SourceFormatParam,
    resolve_workspace_source_path,
};
use doctree_mcp::{DoctreeMcpServer, UNTRUSTED_DATA_NOTICE};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};
use tempfile::TempDir;

const SPEC_REL_PATH: &str =
    "docs/git_backed_requirements_structured_document_architecture_specification.html";
const SPEC_EXPECTED_HASH: &str =
    "sha256:90ba22cd6ba156db683c945cfaae561a3af60aee50fc55a0ee217730f19385ec";

fn real_spec_html_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../")
        .join(SPEC_REL_PATH)
}

fn build_repo_with_spec(max_response_bytes: Option<usize>) -> (TempGitRepo, PathBuf) {
    let repo = TempGitRepo::new();
    let vision_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    repo.copy_dir(&vision_src, "");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");

    if let Some(cap) = max_response_bytes {
        let cfg_path = repo.path().join("doctree.toml");
        let cfg = fs::read_to_string(&cfg_path).expect("read doctree.toml");
        let updated = cfg.replace(
            "max_response_bytes = 65536",
            &format!("max_response_bytes = {cap}"),
        );
        assert_ne!(
            cfg, updated,
            "expected max_response_bytes setting in fixture"
        );
        repo.write_file("doctree.toml", &updated);
    }

    let spec_bytes = fs::read(real_spec_html_path()).expect("read real spec html");
    let dst_spec = repo.path().join(SPEC_REL_PATH);
    fs::create_dir_all(dst_spec.parent().expect("spec parent")).expect("create docs dir");
    fs::write(&dst_spec, spec_bytes).expect("write spec html");

    let _sha = repo.commit_all("chore: seed vision fixture and spec html");
    let root = repo.path().canonicalize().expect("canonicalize repo root");
    (repo, root)
}

fn result_json(res: &CallToolResult) -> Value {
    res.structured_content
        .clone()
        .expect("expected structured_content")
}

fn assert_ok_envelope(res: &CallToolResult, max_response_bytes: usize) -> Value {
    assert_ne!(
        res.is_error,
        Some(true),
        "expected success, got error: {:?}",
        res.structured_content
    );
    let env = result_json(res);
    let raw = serde_json::to_vec(&env).expect("serialize envelope");
    assert_eq!(env["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    assert_eq!(env["bytes_returned"].as_u64(), Some(raw.len() as u64));
    assert!(
        raw.len() <= max_response_bytes,
        "envelope exceeded max_response_bytes: {} > {max_response_bytes}",
        raw.len()
    );
    env
}

fn assert_err_envelope(res: &CallToolResult) -> String {
    assert_eq!(
        res.is_error,
        Some(true),
        "expected error, got success: {:?}",
        res.structured_content
    );
    let payload = result_json(res);
    assert_eq!(payload["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    payload["error"].as_str().expect("error string").to_owned()
}

#[tokio::test]
async fn path_confinement_rejects_traversal_symlinks_internal_dirs_and_oversized_files() {
    let (_repo, root) = build_repo_with_spec(None);
    let outside = TempDir::new().expect("outside tempdir");
    let outside_secret = outside.path().join("secret.md");
    fs::write(&outside_secret, "# Top Secret\n").expect("write secret");

    // Create workspace internal artifacts and symlinks.
    fs::create_dir_all(root.join(".cache")).expect("create .cache");
    fs::write(root.join(".cache/doctree.db"), b"fake db").expect("write fake db");
    fs::create_dir_all(root.join(".worktrees/agent-test")).expect("create .worktrees");
    fs::write(root.join(".worktrees/agent-test/note.md"), "# Wt\n").expect("write wt note");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside_secret, root.join("docs/escape.md")).expect("create file symlink");
        symlink(outside.path(), root.join("docs/ext_dir")).expect("create dir symlink");
        symlink(root.join(".git/config"), root.join("docs/git_link")).expect("create git symlink");
    }

    // Create a sparse file strictly larger than MAX_SOURCE_BYTES (16 MiB + 1 byte).
    let huge_path = root.join("docs/huge.md");
    let huge_file = File::create(&huge_path).expect("create huge file");
    huge_file
        .set_len(MAX_SOURCE_BYTES as u64 + 1)
        .expect("set sparse length");
    drop(huge_file);

    let srv = DoctreeMcpServer::new(&root, true).expect("create read-only server");

    let mut invalid_cases = vec![
        "",
        "   ",
        "docs/a\0b.md",
        "/etc/passwd",
        "\\etc\\passwd",
        "C:/Windows/System32/drivers/etc/hosts",
        "c:\\foo.md",
        "../Cargo.toml",
        "docs/../../Cargo.toml",
        "docs\\..\\..\\Cargo.toml",
        ".git/config",
        ".cache/doctree.db",
        ".worktrees/agent-test/note.md",
        "docs",
        "docs/huge.md",
    ];
    #[cfg(unix)]
    {
        invalid_cases.extend(["docs/escape.md", "docs/ext_dir/secret.md", "docs/git_link"]);
    }

    for bad_path in invalid_cases {
        let direct = resolve_workspace_source_path(&root, bad_path);
        assert!(
            matches!(direct, Err(doctree_mcp::McpServerError::InvalidInput(_))),
            "expected InvalidInput for '{bad_path}', got: {direct:?}"
        );

        let prep_res = srv
            .prepare_source_document(Parameters(PrepareSourceDocumentParams {
                path: bad_path.to_owned(),
                format: None,
            }))
            .await
            .expect("rpc ok");
        let _err = assert_err_envelope(&prep_res);

        let read_res = srv
            .read_source_section(Parameters(ReadSourceSectionParams {
                path: bad_path.to_owned(),
                section_id: "sec-00-preamble".to_owned(),
                format: None,
                offset: None,
                max_bytes: None,
            }))
            .await
            .expect("rpc ok");
        let _err = assert_err_envelope(&read_res);
    }

    // Missing file returns NotFound error message cleanly.
    let missing_res = srv
        .prepare_source_document(Parameters(PrepareSourceDocumentParams {
            path: "docs/does_not_exist.md".to_owned(),
            format: None,
        }))
        .await
        .expect("rpc ok");
    let err_msg = assert_err_envelope(&missing_res);
    assert!(
        err_msg.contains("not found"),
        "expected 'not found' message, got: {err_msg}"
    );
}

#[tokio::test]
async fn prepare_and_read_work_in_both_read_only_and_read_write_modes() {
    let (_repo, root) = build_repo_with_spec(None);
    let expected_doc =
        extract_file(&root.join(SPEC_REL_PATH), SourceFormat::Auto).expect("reference extract");

    for read_only in [true, false] {
        let srv = DoctreeMcpServer::new(&root, read_only).expect("create server");
        let cap = srv.max_response_bytes();

        let prep_res = srv
            .prepare_source_document(Parameters(PrepareSourceDocumentParams {
                path: SPEC_REL_PATH.to_owned(),
                format: Some(SourceFormatParam::Auto),
            }))
            .await
            .expect("prepare rpc ok");
        let prep_env = assert_ok_envelope(&prep_res, cap);
        let data = &prep_env["data"];

        assert_eq!(data["source_path"].as_str(), Some(SPEC_REL_PATH));
        assert_eq!(data["format"].as_str(), Some("html"));
        assert_eq!(data["source_hash"].as_str(), Some(SPEC_EXPECTED_HASH));
        assert_eq!(data["title"].as_str(), expected_doc.title.as_deref());

        let stats = &data["stats"];
        assert_eq!(stats["raw_bytes"].as_u64(), Some(140_025));
        assert_eq!(stats["extracted_bytes"].as_u64(), Some(41_669));
        assert!(stats["reduction_pct"].as_f64().unwrap() >= 70.0);
        assert_eq!(stats["section_count"].as_u64(), Some(35));
        assert_eq!(stats["table_count"].as_u64(), Some(8));
        assert_eq!(stats["code_block_count"].as_u64(), Some(12));
        assert_eq!(stats["diagram_count"].as_u64(), Some(3));

        let sections = data["sections"].as_array().expect("sections array");
        assert_eq!(sections.len(), 35);

        // Pick the first section with an inline SVG diagram.
        let diagram_sec_id = expected_doc
            .sections
            .iter()
            .find(|s| s.diagram_count > 0)
            .expect("at least one diagram section")
            .section_id
            .clone();

        let read_res = srv
            .read_source_section(Parameters(ReadSourceSectionParams {
                path: SPEC_REL_PATH.to_owned(),
                section_id: diagram_sec_id.clone(),
                format: None,
                offset: None,
                max_bytes: None,
            }))
            .await
            .expect("read rpc ok");
        let read_env = assert_ok_envelope(&read_res, cap);
        let sec_data = &read_env["data"];

        assert_eq!(sec_data["source_path"].as_str(), Some(SPEC_REL_PATH));
        assert_eq!(sec_data["source_hash"].as_str(), Some(SPEC_EXPECTED_HASH));
        assert_eq!(
            sec_data["section_id"].as_str(),
            Some(diagram_sec_id.as_str())
        );
        assert_eq!(sec_data["truncated"].as_bool(), Some(false));
        assert!(sec_data["next_offset"].is_null());

        let diagrams = sec_data["diagrams"].as_array().expect("diagrams array");
        assert!(!diagrams.is_empty(), "expected extracted diagram metadata");
        assert_eq!(diagrams[0]["format"].as_str(), Some("svg"));
        assert!(diagrams[0]["raw_bytes_omitted"].as_u64().unwrap() > 1000);
        assert_ne!(
            diagrams[0]["extracted_texts"],
            json!([]),
            "expected non-empty extracted_texts"
        );

        let expected_section = expected_doc.find_section(&diagram_sec_id).expect("section");
        assert_eq!(
            sec_data["content_markdown"].as_str(),
            Some(expected_section.rendered_markdown.as_str())
        );

        // Missing section_id includes available section_ids hint.
        let missing_sec_res = srv
            .read_source_section(Parameters(ReadSourceSectionParams {
                path: SPEC_REL_PATH.to_owned(),
                section_id: "sec-nonexistent".to_owned(),
                format: None,
                offset: None,
                max_bytes: None,
            }))
            .await
            .expect("missing section rpc ok");
        let err_msg = assert_err_envelope(&missing_sec_res);
        assert!(err_msg.contains("Available section_ids"));
        assert!(err_msg.contains(&diagram_sec_id));
    }
}

#[tokio::test]
async fn read_source_section_paginates_byte_for_byte_within_max_response_bytes() {
    let tight_cap = 1400usize;
    let (repo, root) = build_repo_with_spec(Some(tight_cap));

    // Also add a Markdown file packed with JSON-escaped quotes, backslashes, and Unicode
    // so that raw bytes fit inside `tight_cap` minus framing while JSON-escaped bytes exceed it.
    let mut tricky_md = String::from("## 01 Escaped \"Unicode\" \\ Test\n\n");
    for i in 1..=35 {
        use std::fmt::Write as _;
        let _ = writeln!(
            tricky_md,
            "Line {i:02}: \"quoted\" \\\\ path \"C:\\dir\\sub\" — check ✓ §{i} \"alpha\" \"beta\" \"gamma\"."
        );
    }
    repo.write_file("docs/escaped.md", &tricky_md);

    let srv = DoctreeMcpServer::new(&root, true).expect("create tight-cap server");
    assert_eq!(srv.max_response_bytes(), tight_cap);

    // 1. Paginate through the escaped Unicode Markdown file.
    let escaped_doc = extract_file(&root.join("docs/escaped.md"), SourceFormat::Markdown)
        .expect("extract escaped.md");
    let escaped_sec = &escaped_doc.sections[0];
    let rebuilt_escaped = paginate_section_all(
        &srv,
        "docs/escaped.md",
        &escaped_sec.section_id,
        None,
        tight_cap,
    )
    .await;
    assert_eq!(rebuilt_escaped, escaped_sec.rendered_markdown);

    // 2. Paginate through the largest section of the real HTML spec with tight cap.
    let spec_doc =
        extract_file(&root.join(SPEC_REL_PATH), SourceFormat::Html).expect("extract spec html");
    let largest_sec = spec_doc
        .sections
        .iter()
        .max_by_key(|s| s.rendered_markdown.len())
        .expect("largest section");
    assert!(largest_sec.rendered_markdown.len() > tight_cap * 2);

    let rebuilt_spec = paginate_section_all(
        &srv,
        SPEC_REL_PATH,
        &largest_sec.section_id,
        Some(50_000),
        tight_cap,
    )
    .await;
    assert_eq!(rebuilt_spec, largest_sec.rendered_markdown);

    // 3. Explicit small `max_bytes` smaller than tight_cap is honored.
    let small_res = srv
        .read_source_section(Parameters(ReadSourceSectionParams {
            path: "docs/escaped.md".to_owned(),
            section_id: escaped_sec.section_id.clone(),
            format: Some(SourceFormatParam::Markdown),
            offset: Some(0),
            max_bytes: Some(120),
        }))
        .await
        .expect("small slice rpc ok");
    let small_env = assert_ok_envelope(&small_res, tight_cap);
    let chunk = small_env["data"]["content_markdown"]
        .as_str()
        .expect("content_markdown");
    assert!(chunk.len() <= 120);
    assert_eq!(small_env["data"]["truncated"].as_bool(), Some(true));
    assert_eq!(
        small_env["next_offset"].as_u64(),
        small_env["data"]["next_offset"].as_u64()
    );
}

async fn paginate_section_all(
    srv: &DoctreeMcpServer,
    rel_path: &str,
    section_id: &str,
    max_bytes: Option<usize>,
    cap: usize,
) -> String {
    let mut rebuilt = String::new();
    let mut offset = 0usize;
    let mut pages = 0usize;

    loop {
        let res = srv
            .read_source_section(Parameters(ReadSourceSectionParams {
                path: rel_path.to_owned(),
                section_id: section_id.to_owned(),
                format: None,
                offset: Some(offset),
                max_bytes,
            }))
            .await
            .expect("paginate rpc ok");
        let env = assert_ok_envelope(&res, cap);
        let data = &env["data"];

        let chunk = data["content_markdown"].as_str().expect("content_markdown");
        rebuilt.push_str(chunk);
        pages += 1;

        let truncated = data["truncated"].as_bool().expect("truncated bool");
        let next_offset = data["next_offset"]
            .as_u64()
            .map(|n| usize::try_from(n).expect("offset fits usize"));
        assert_eq!(
            env.get("next_offset")
                .and_then(Value::as_u64)
                .map(|n| usize::try_from(n).expect("offset fits usize")),
            next_offset,
            "envelope next_offset must match data.next_offset"
        );

        if let Some(next) = next_offset {
            assert!(truncated);
            assert!(next > offset, "pagination must advance past {offset}");
            offset = next;
        } else {
            assert!(!truncated);
            break;
        }
        assert!(pages < 200, "too many pages ({pages})");
    }

    assert!(pages >= 2, "expected multi-page result for {section_id}");
    rebuilt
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

    fn request(&mut self, method: &str, params: &Value) -> Value {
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
        let parsed: Value = serde_json::from_str(&resp_line).expect("parse response");
        assert!(parsed.get("error").is_none(), "rpc error: {parsed}");
        parsed["result"].clone()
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

#[test]
fn stdio_exposes_ingest_tools_in_read_only_mode() {
    let (_repo, root) = build_repo_with_spec(None);
    let mut client = StdioClient::spawn(&root, true);
    let _init = client.request(
        "initialize",
        &json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "wp52-test", "version": "0.1.0" },
        }),
    );
    client.notify("notifications/initialized");

    let list_res = client.request("tools/list", &json!({}));
    let tools: Vec<String> = list_res["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|t| t["name"].as_str().expect("name").to_owned())
        .collect();
    assert_eq!(tools.len(), 14);
    assert!(tools.iter().any(|t| t == "prepare_source_document"));
    assert!(tools.iter().any(|t| t == "read_source_section"));

    let call_res = client.request(
        "tools/call",
        &json!({
            "name": "prepare_source_document",
            "arguments": { "path": SPEC_REL_PATH },
        }),
    );
    assert_ne!(call_res.get("isError").and_then(Value::as_bool), Some(true));
    let env = &call_res["structuredContent"];
    assert_eq!(env["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    assert_eq!(
        env["data"]["source_hash"].as_str(),
        Some(SPEC_EXPECTED_HASH)
    );

    client.shutdown();
}
