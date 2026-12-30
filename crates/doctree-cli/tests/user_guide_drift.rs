//! Drift check ensuring `docs/user-guide.html` stays aligned with the `doctree` CLI
//! surface and remains 100% offline with zero external asset references.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

fn doctree_bin() -> &'static str {
    env!("CARGO_BIN_EXE_doctree")
}

fn read_user_guide() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/user-guide.html");
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

fn extract_attr_values(html: &str, attr: &str) -> BTreeSet<String> {
    let needle = format!("{attr}=\"");
    let mut values = BTreeSet::new();
    let mut rest = html;
    while let Some(pos) = rest.find(&needle) {
        let after = &rest[pos + needle.len()..];
        let Some(end) = after.find('"') else {
            break;
        };
        values.insert(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    values
}

fn parse_help_subcommands(help_output: &str) -> BTreeSet<String> {
    let mut commands = BTreeSet::new();
    let mut in_commands = false;
    for line in help_output.lines() {
        let trimmed = line.trim();
        if trimmed == "Commands:" {
            in_commands = true;
            continue;
        }
        if !in_commands {
            continue;
        }
        if trimmed.is_empty() {
            break;
        }
        if let Some(cmd) = trimmed.split_whitespace().next()
            && cmd != "help"
        {
            commands.insert(cmd.to_owned());
        }
    }
    commands
}

#[test]
fn user_guide_cli_commands_match_binary_help() {
    let output = Command::new(doctree_bin())
        .arg("--help")
        .output()
        .expect("run doctree --help");
    assert!(
        output.status.success(),
        "doctree --help failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let help = String::from_utf8(output.stdout).expect("utf8 help output");

    let actual = parse_help_subcommands(&help);
    let documented = extract_attr_values(&read_user_guide(), "data-cli-cmd");

    let missing_in_guide: Vec<_> = actual.difference(&documented).collect();
    let unknown_in_guide: Vec<_> = documented.difference(&actual).collect();

    assert!(
        missing_in_guide.is_empty() && unknown_in_guide.is_empty(),
        "docs/user-guide.html CLI command drift detected!\n  missing from guide: {missing_in_guide:?}\n  unknown/stale in guide: {unknown_in_guide:?}"
    );
}

#[test]
fn user_guide_has_no_external_asset_references() {
    let html = read_user_guide();
    let lower = html.to_ascii_lowercase();
    for forbidden in [
        "src=\"http://",
        "src=\"https://",
        "src='http://",
        "src='https://",
        "href=\"http://",
        "href=\"https://",
        "href='http://",
        "href='https://",
        "url(http://",
        "url(https://",
        "url(\"http://",
        "url(\"https://",
        "url('http://",
        "url('https://",
    ] {
        assert!(
            !lower.contains(forbidden),
            "docs/user-guide.html must stay 100% offline; found external reference '{forbidden}'"
        );
    }
}

#[test]
fn user_guide_html_has_no_unclosed_command_template_attrs_or_mismatched_tags() {
    let html = read_user_guide();
    let lower = html.to_ascii_lowercase();

    // Reject quoted `data-cmd-template="..."` or multiline broken attribute values
    // (this catches the exact bug that caused raw closing tags to leak in rendering).
    assert!(
        !lower.contains("data-cmd-template=\""),
        "use valueless `data-cmd-template` on <code> elements instead of quoted attributes"
    );
    assert!(
        !lower.contains("data-cmd-template='"),
        "use valueless `data-cmd-template` on <code> elements instead of quoted attributes"
    );

    let cmd_open_count = html.matches("<code data-cmd-template>").count();
    assert_eq!(
        cmd_open_count, 9,
        "expected 9 `<code data-cmd-template>` blocks in docs/user-guide.html"
    );

    // Lightweight structural balance check for major container/code tags.
    for tag in ["section", "div", "pre", "code", "table", "script", "style"] {
        let open_exact = format!("<{tag}>");
        let open_attr = format!("<{tag} ");
        let open_count = html.matches(&open_exact).count() + html.matches(&open_attr).count();
        let close_count = html.matches(&format!("</{tag}>")).count();
        assert_eq!(
            open_count, close_count,
            "mismatched <{tag}> tags in docs/user-guide.html: {open_count} opened vs {close_count} closed"
        );
    }
}
