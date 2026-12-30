//! Drift check ensuring `docs/user-guide.html` matches the live `doctree-mcp`
//! read-only (12) and read-write (19) tool routers.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use doctree_mcp::DoctreeMcpServer;

fn read_user_guide() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/user-guide.html");
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

fn extract_mcp_tools(html: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut read_tools = BTreeSet::new();
    let mut write_tools = BTreeSet::new();
    let marker = "data-mcp-tool=\"";
    let mode_marker = "data-mcp-mode=\"";

    for line in html.lines() {
        let Some(pos) = line.find(marker) else {
            continue;
        };
        let after_name = &line[pos + marker.len()..];
        let Some(name_end) = after_name.find('"') else {
            continue;
        };
        let tool_name = after_name[..name_end].to_owned();

        let mode_pos = line
            .find(mode_marker)
            .unwrap_or_else(|| panic!("missing data-mcp-mode for tool '{tool_name}'"));
        let after_mode = &line[mode_pos + mode_marker.len()..];
        let mode_end = after_mode
            .find('"')
            .unwrap_or_else(|| panic!("unterminated data-mcp-mode for tool '{tool_name}'"));
        let mode = &after_mode[..mode_end];

        match mode {
            "read" => {
                read_tools.insert(tool_name);
            }
            "write" => {
                write_tools.insert(tool_name);
            }
            other => panic!("unexpected data-mcp-mode='{other}' for tool '{tool_name}'"),
        }
    }

    (read_tools, write_tools)
}

fn router_tool_names(read_only: bool) -> BTreeSet<String> {
    DoctreeMcpServer::build_tool_router(read_only)
        .list_all()
        .into_iter()
        .map(|tool| tool.name.into_owned())
        .collect()
}

#[test]
fn user_guide_mcp_tools_match_server_routers() {
    let html = read_user_guide();
    let (doc_read, doc_write) = extract_mcp_tools(&html);
    let mut doc_all = doc_read.clone();
    doc_all.extend(doc_write.iter().cloned());

    let actual_read = router_tool_names(true);
    let actual_all = router_tool_names(false);

    assert_eq!(
        doc_read, actual_read,
        "docs/user-guide.html read-only MCP tool list drifted from DoctreeMcpServer::build_tool_router(true)"
    );
    assert_eq!(
        doc_all, actual_all,
        "docs/user-guide.html full MCP tool list drifted from DoctreeMcpServer::build_tool_router(false)"
    );
    assert_eq!(doc_read.len(), 12, "expected 12 read tools");
    assert_eq!(doc_write.len(), 7, "expected 7 write tools");
}
