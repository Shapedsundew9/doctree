//! Canonical normative SHA-256 hashing (`doctree-normative-v1`).
//!
//! Normalizes normative fields using Unicode NFKC, LF line endings, trailing
//! per-line horizontal whitespace trimming, and leading/trailing blank-line
//! stripping before hashing a canonically ordered JSON preimage prefixed with
//! `"doctree-normative-v1\n"`.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::config::WorkspaceConfig;
use crate::model::Item;

/// Domain separation prefix prepended to the canonical JSON preimage (`doctree-normative-v1\n`).
pub const NORMATIVE_HASH_DOMAIN: &str = "doctree-normative-v1";

/// Prefix applied to formatted SHA-256 normative digests.
pub const NORMATIVE_HASH_PREFIX: &str = "sha256:";

/// Normalizes a normative string per `doctree-normative-v1`:
///
/// 1. Applies Unicode NFKC normalization.
/// 2. Converts CRLF (`\r\n`) and lone CR (`\r`) to LF (`\n`).
/// 3. Trims trailing horizontal whitespace from every line.
/// 4. Strips leading and trailing blank lines.
#[must_use]
pub fn normalize_normative_string(input: &str) -> String {
    let nfkc: String = input.nfkc().collect();
    let lf = normalize_line_endings(&nfkc);
    let trimmed_lines: Vec<&str> = lf.split('\n').map(str::trim_end).collect();

    let Some(first) = trimmed_lines.iter().position(|line| !line.is_empty()) else {
        return String::new();
    };
    let last = trimmed_lines
        .iter()
        .rposition(|line| !line.is_empty())
        .unwrap_or(first);

    trimmed_lines[first..=last].join("\n")
}

/// Converts `\r\n` and lone `\r` line endings into `\n`.
pub(crate) fn normalize_line_endings(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

fn normalize_json_value(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(normalize_normative_string(s)),
        Value::Array(items) => Value::Array(items.iter().map(normalize_json_value).collect()),
        Value::Object(map) => {
            let mut normalized = Map::new();
            for (k, v) in map {
                normalized.insert(k.clone(), normalize_json_value(v));
            }
            Value::Object(normalized)
        }
        other => other.clone(),
    }
}

fn resolve_dotted_value<'a>(root: &'a Value, field_path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in field_path.split('.') {
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

/// Constructs the canonical sorted preimage map for `item` under `config`.
///
/// Includes `kind`, `title`, `statement`, optional `normative_notes` (when
/// configured in `config.hash.normative_fields` and present/non-empty), plus
/// any registered normative extension fields under `"ext.<domain>.<field_path>"`.
/// Missing optional fields and `null` values are omitted.
#[must_use]
pub fn normative_preimage(item: &Item, config: &WorkspaceConfig) -> BTreeMap<String, Value> {
    let mut preimage = BTreeMap::new();

    for field in &config.hash.normative_fields {
        match field.as_str() {
            "kind" => {
                preimage.insert(
                    "kind".to_owned(),
                    Value::String(item.kind.as_str().to_owned()),
                );
            }
            "title" => {
                preimage.insert(
                    "title".to_owned(),
                    Value::String(normalize_normative_string(&item.title)),
                );
            }
            "statement" => {
                preimage.insert(
                    "statement".to_owned(),
                    Value::String(normalize_normative_string(&item.statement)),
                );
            }
            "normative_notes" => {
                if let Some(notes) = &item.normative_notes {
                    let normalized = normalize_normative_string(notes);
                    if !normalized.is_empty() {
                        preimage.insert("normative_notes".to_owned(), Value::String(normalized));
                    }
                }
            }
            _ => {}
        }
    }

    for (domain, ext_cfg) in &config.extensions {
        let Some(payload) = item.ext.get(domain) else {
            continue;
        };
        for field_path in &ext_cfg.normative_fields {
            if let Some(val) = resolve_dotted_value(payload, field_path)
                && !val.is_null()
            {
                preimage.insert(
                    format!("ext.{domain}.{field_path}"),
                    normalize_json_value(val),
                );
            }
        }
    }

    preimage
}

/// Computes the canonical normative SHA-256 hash formatted as `sha256:<64-lowercase-hex>`.
///
/// # Panics
///
/// Panics only if `serde_json::to_vec` fails on a `BTreeMap<String, serde_json::Value>`,
/// which cannot happen for valid JSON values.
#[must_use]
pub fn compute_normative_hash(item: &Item, config: &WorkspaceConfig) -> String {
    let preimage = normative_preimage(item, config);
    let canonical_json =
        serde_json::to_vec(&preimage).expect("canonical preimage map always serializes to JSON");

    let mut hasher = Sha256::new();
    hasher.update(NORMATIVE_HASH_DOMAIN.as_bytes());
    hasher.update(b"\n");
    hasher.update(&canonical_json);
    let digest = hasher.finalize();

    let mut out = String::with_capacity(NORMATIVE_HASH_PREFIX.len() + digest.len() * 2);
    out.push_str(NORMATIVE_HASH_PREFIX);
    encode_lower_hex(&digest, &mut out);
    out
}

fn encode_lower_hex(bytes: &[u8], out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
}
