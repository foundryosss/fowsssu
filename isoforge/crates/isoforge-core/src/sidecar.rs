//! Finding the published SHA-256 for an image so it can be checked before writing.
//!
//! Looks for, in order, `<image>.sha256`, `<image>.sha256sum`, then a
//! `SHA256SUMS` style listing in the same folder.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validate and lower-case a user-supplied SHA-256 hex string.
pub fn normalize_sha256(s: &str) -> Result<String> {
    let s = s.trim().to_ascii_lowercase();
    if is_sha256(&s) {
        Ok(s)
    } else {
        Err(Error::Invalid(format!(
            "not a SHA-256 hash (expected 64 hex characters): {s}"
        )))
    }
}

/// Per-image checksum file: first hash in the file wins, whatever its file name says.
pub fn parse_single(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_whitespace().next())
        .find(|t| is_sha256(t))
        .map(|t| t.to_ascii_lowercase())
}

/// `sha256sum`-style listing ("<hash>  <name>"). Returns the hash for `file_name`.
pub fn parse_listing(text: &str, file_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !is_sha256(hash) {
            continue;
        }
        let name = name.trim_start_matches('*').trim_start_matches("./");
        let base = name.rsplit('/').next().unwrap_or(name);
        if base == file_name {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn read_small(path: &Path) -> Option<String> {
    match fs::metadata(path) {
        // Checksum files are tiny; refuse anything large rather than slurp it.
        Ok(m) if m.is_file() && m.len() <= 1 << 20 => fs::read_to_string(path).ok(),
        _ => None,
    }
}

/// Returns the expected hash and the file it came from, if one exists.
pub fn find_for_image(image: &Path) -> Result<Option<(String, PathBuf)>> {
    let name = image
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::Invalid("image has no usable file name".into()))?;

    for suffix in [".sha256", ".sha256sum"] {
        let mut p = image.as_os_str().to_owned();
        p.push(suffix);
        let p = PathBuf::from(p);
        if let Some(h) = read_small(&p).and_then(|t| parse_single(&t)) {
            return Ok(Some((h, p)));
        }
    }

    let dir = image
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    for listing in ["SHA256SUMS", "SHA256SUMS.txt", "sha256sum.txt"] {
        let p = dir.join(listing);
        if let Some(h) = read_small(&p).and_then(|t| parse_listing(&t, name)) {
            return Ok(Some((h, p)));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn single_file_accepts_bare_and_annotated_hashes() {
        assert_eq!(parse_single(H).as_deref(), Some(H));
        let line = format!("{}  ubuntu.iso\n", H.to_uppercase());
        assert_eq!(parse_single(&line).as_deref(), Some(H));
        assert_eq!(parse_single("not a hash"), None);
    }

    #[test]
    fn listing_matches_by_base_name() {
        let text = format!("{H}  ./dist/ubuntu.iso\n{}  *other.iso\n", "0".repeat(64));
        assert_eq!(parse_listing(&text, "ubuntu.iso").as_deref(), Some(H));
        assert_eq!(parse_listing(&text, "missing.iso"), None);
    }

    #[test]
    fn normalize_rejects_garbage() {
        assert_eq!(normalize_sha256(&H.to_uppercase()).unwrap(), H);
        assert!(normalize_sha256("abc").is_err());
        assert!(normalize_sha256(&"z".repeat(64)).is_err());
    }
}
