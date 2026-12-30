//! Crockford Base32 ID generation, validation, and prefix-sharded path calculation.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::error::DoctreeError;

/// Genuine 32-character Crockford Base32 alphabet (excludes `I`, `L`, `O`, `U`).
pub const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Default ID suffix length (40 bits entropy, ~1.1T namespace).
pub const DEFAULT_ID_LENGTH: usize = 8;

/// Minimum supported ID suffix length.
pub const MIN_ID_LENGTH: usize = 6;

/// Maximum supported ID suffix length.
pub const MAX_ID_LENGTH: usize = 12;

/// Maximum random generation retries when minting a unique ID.
const MAX_MINT_ATTEMPTS: usize = 64;

static PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{1,5}$").expect("valid prefix regex"));

static ANY_LEN_ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{6,12}$").expect("valid general ID regex")
});

/// Validates a document prefix against `^[A-Z][A-Z0-9]{1,5}$`.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidPrefix`] if `prefix` does not match the grammar.
pub fn validate_prefix(prefix: &str) -> Result<(), DoctreeError> {
    if PREFIX_RE.is_match(prefix) {
        Ok(())
    } else {
        Err(DoctreeError::InvalidPrefix {
            prefix: prefix.to_owned(),
        })
    }
}

/// Validates a configured ID suffix length is in `6..=12`.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidIdLength`] if `length` is outside `MIN_ID_LENGTH..=MAX_ID_LENGTH`.
pub fn validate_id_length(length: usize) -> Result<(), DoctreeError> {
    if (MIN_ID_LENGTH..=MAX_ID_LENGTH).contains(&length) {
        Ok(())
    } else {
        Err(DoctreeError::InvalidIdLength { length })
    }
}

/// Validates a configured sharding depth (`0`, `2`, or `3`).
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidShardDepth`] for any depth other than `0`, `2`, or `3`.
pub fn validate_shard_depth(depth: usize) -> Result<(), DoctreeError> {
    if matches!(depth, 0 | 2 | 3) {
        Ok(())
    } else {
        Err(DoctreeError::InvalidShardDepth { depth })
    }
}

/// Compiles (and caches) the validation regex for IDs with a specific suffix length.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidIdLength`] if `length` is outside `6..=12`.
pub fn id_regex(length: usize) -> Result<Regex, DoctreeError> {
    static RE_6: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{6}$").expect("valid"));
    static RE_7: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{7}$").expect("valid"));
    static RE_8: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{8}$").expect("valid"));
    static RE_9: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{9}$").expect("valid"));
    static RE_10: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{10}$").expect("valid")
    });
    static RE_11: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{11}$").expect("valid")
    });
    static RE_12: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{12}$").expect("valid")
    });

    let re = match length {
        6 => &*RE_6,
        7 => &*RE_7,
        8 => &*RE_8,
        9 => &*RE_9,
        10 => &*RE_10,
        11 => &*RE_11,
        12 => &*RE_12,
        _ => return Err(DoctreeError::InvalidIdLength { length }),
    };
    Ok(re.clone())
}

/// Validates an item ID against `^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{<length>}$`.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidIdLength`] if `length` is out of range, or
/// [`DoctreeError::InvalidId`] if `id` does not match.
pub fn validate_id(id: &str, length: usize) -> Result<(), DoctreeError> {
    let re = id_regex(length)?;
    if re.is_match(id) {
        Ok(())
    } else {
        Err(DoctreeError::InvalidId {
            id: id.to_owned(),
            expected_length: length,
        })
    }
}

/// Returns `true` if `id` matches the Crockford Base32 ID grammar for any supported length (`6..=12`).
#[must_use]
pub fn is_valid_id_any_length(id: &str) -> bool {
    ANY_LEN_ID_RE.is_match(id)
}

/// Returns the document prefix portion of `id` (before `-`), if present.
#[must_use]
pub fn prefix_of(id: &str) -> Option<&str> {
    id.split_once('-').map(|(prefix, _)| prefix)
}

/// Returns the Crockford Base32 suffix portion of `id` (after `-`), if present.
#[must_use]
pub fn suffix_of(id: &str) -> Option<&str> {
    id.split_once('-').map(|(_, suffix)| suffix)
}

/// Generates a new random Crockford Base32 item ID using `rand`'s CSPRNG.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidPrefix`] or [`DoctreeError::InvalidIdLength`]
/// if inputs are invalid.
pub fn generate_id(prefix: &str, length: usize) -> Result<String, DoctreeError> {
    validate_prefix(prefix)?;
    validate_id_length(length)?;

    let mut random_bytes = vec![0u8; length];
    rand::fill(&mut random_bytes[..]);

    let mut out = String::with_capacity(prefix.len() + 1 + length);
    out.push_str(prefix);
    out.push('-');
    for byte in random_bytes {
        let ch = CROCKFORD_ALPHABET[(byte & 0x1F) as usize];
        out.push(char::from(ch));
    }
    Ok(out)
}

/// Generates a new Crockford Base32 ID guaranteed not to collide with `existing`.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidPrefix`] or [`DoctreeError::InvalidIdLength`]
/// for invalid inputs, or [`DoctreeError::IdMintExhausted`] if collisions persist
/// across all retry attempts.
pub fn mint_unique_id(
    prefix: &str,
    length: usize,
    existing: &BTreeSet<String>,
) -> Result<String, DoctreeError> {
    for _ in 0..MAX_MINT_ATTEMPTS {
        let candidate = generate_id(prefix, length)?;
        if !existing.contains(&candidate) {
            return Ok(candidate);
        }
    }
    Err(DoctreeError::IdMintExhausted {
        prefix: prefix.to_owned(),
        length,
        attempts: MAX_MINT_ATTEMPTS,
    })
}

/// Computes the optional shard directory name for `id` at `shard_depth` (`0`, `2`, or `3`).
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidShardDepth`] if `shard_depth` is not `0 | 2 | 3`,
/// or [`DoctreeError::InvalidId`] if `id` is malformed.
pub fn shard_bucket(id: &str, shard_depth: usize) -> Result<Option<String>, DoctreeError> {
    validate_shard_depth(shard_depth)?;
    if !is_valid_id_any_length(id) {
        return Err(DoctreeError::InvalidId {
            id: id.to_owned(),
            expected_length: DEFAULT_ID_LENGTH,
        });
    }
    if shard_depth == 0 {
        return Ok(None);
    }
    let Some(suffix) = suffix_of(id) else {
        return Err(DoctreeError::InvalidId {
            id: id.to_owned(),
            expected_length: DEFAULT_ID_LENGTH,
        });
    };
    Ok(Some(suffix[..shard_depth].to_owned()))
}

/// Computes the repository-relative path for an item TOML file.
///
/// - `shard_depth = 0`: `<doc_path>/items/<ID>.toml`
/// - `shard_depth = 2`: `<doc_path>/items/<first-2>/<ID>.toml`
/// - `shard_depth = 3`: `<doc_path>/items/<first-3>/<ID>.toml`
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidShardDepth`] if `shard_depth` is not `0 | 2 | 3`,
/// or [`DoctreeError::InvalidId`] if `id` is malformed.
pub fn item_relative_path(
    doc_path: impl AsRef<Path>,
    id: &str,
    shard_depth: usize,
) -> Result<PathBuf, DoctreeError> {
    let mut path = doc_path.as_ref().join("items");
    if let Some(bucket) = shard_bucket(id, shard_depth)? {
        path.push(bucket);
    }
    path.push(format!("{id}.toml"));
    Ok(path)
}
