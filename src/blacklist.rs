//! FB2 filename blacklist for validation and indexing.
//!
//! A blacklist file lists FB2 files to skip during [`crate::validate`] and
//! [`crate::index`]. Matching uses the file **basename** only (not the full path).
//! The path comes from config [`crate::config::BookwealdConfig::blacklist`].
//!
//! # File format
//!
//! Plain text, one entry per line:
//!
//! ```text
//! broken.fb2|Failed to parse XML document — not well-formed
//! no_title.fb2|Missing book title
//! skip_me.fb2
//! # lines starting with # are comments
//! ```
//!
//! Each line is `filename` or `filename|reason`. The reason is optional; when
//! omitted the entry is stored with an empty reason string. The reason is not
//! consulted when filtering — only the filename is used for lookup. Extra `|`
//! characters in the reason are allowed (only the first `|` splits fields).
//!
//! A missing blacklist file is not an error: [`load`] returns an empty table and
//! logs at `info` level. [`blacklisted`] then treats every path as not blacklisted.
//!
//! # Public API
//!
//! - [`load`] — read a blacklist file into a basename → reason map
//! - [`append`] — add one `basename|reason` line (creates parent dirs and file)
//! - [`blacklisted`] — build a closure used to partition input file lists

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_blacklist(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "bookweald_blacklist_{}_{}",
            name,
            std::process::id()
        ))
    }

    #[test]
    fn test_load_with_optional_comment() {
        let path = temp_blacklist("optional");
        let mut f = File::create(&path).expect("create temp blacklist");
        writeln!(f, "with_reason.fb2|broken XML").expect("write");
        writeln!(f, "no_reason.fb2").expect("write");
        writeln!(f, "empty_reason.fb2|").expect("write");
        drop(f);

        let table = load(&path).expect("load blacklist");
        assert_eq!(
            table.get("with_reason.fb2").map(String::as_str),
            Some("broken XML")
        );
        assert_eq!(table.get("no_reason.fb2").map(String::as_str), Some(""));
        assert_eq!(table.get("empty_reason.fb2").map(String::as_str), Some(""));

        let blacklist_path = Some(path.clone());
        let pred = blacklisted(&blacklist_path).expect("predicate");
        assert!(pred(Path::new("/books/with_reason.fb2")));
        assert!(pred(Path::new("/books/no_reason.fb2")));
        assert!(!pred(Path::new("/books/other.fb2")));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn test_load_rejects_filename_only_pipe() {
        let path = temp_blacklist("bad");
        fs::write(&path, "|no filename\n").expect("write temp blacklist");

        let err = load(&path).unwrap_err();
        assert!(
            err.to_string().contains("Invalid blacklist line"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn test_append_omits_empty_comment() {
        let path = temp_blacklist("append");
        append(&path, Path::new("/x/listed.fb2"), "").expect("append");
        append(&path, Path::new("/x/noted.fb2"), "bad XML").expect("append");

        let content = fs::read_to_string(&path).expect("read blacklist");
        assert!(content.lines().any(|l| l == "listed.fb2"));
        assert!(content.lines().any(|l| l == "noted.fb2|bad XML"));

        let _ = fs::remove_file(path);
    }
}

use ahash::{HashMap, HashMapExt};
use anyhow::{Context, Result};
use std::fs;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Append one blacklist entry: `basename(path)` or `basename(path)|comment`.
///
/// Omits the `|comment` suffix when `comment` is empty. Creates the parent
/// directory and the file if they do not exist.
pub fn append(file: &Path, path: &Path, comment: &str) -> Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create directory: {}", parent.display()))?;
    }
    let mut ch: File = OpenOptions::new().append(true).create(true).open(file)?;

    let basename = path
        .file_name()
        .and_then(|s| s.to_str())
        .with_context(|| format!("Invalid path {}", path.display()))?;
    if comment.is_empty() {
        writeln!(ch, "{basename}")?;
    } else {
        writeln!(ch, "{basename}|{comment}")?;
    }
    Ok(())
}

/// Load a blacklist file into a map from filename to reason string.
///
/// Lines starting with `#` are ignored. If `file` does not exist, returns an empty
/// map and logs at `info` level.
///
/// # Errors
///
/// - I/O failure opening or reading `file`
/// - Non-comment line with an empty filename, or only `|reason` with no filename
pub fn load(file: &Path) -> Result<HashMap<String, String>> {
    let mut table: HashMap<String, String> = HashMap::with_capacity(512);
    if file.exists() {
        let input_file = File::open(file)?;
        let mut reader = BufReader::new(input_file);

        let mut line = String::new();

        while reader.read_line(&mut line)? != 0 {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                line.clear();
                continue;
            }

            let (file, msg) = match trimmed.splitn(2, '|').collect::<Vec<_>>().as_slice() {
                [file] => (file.trim(), ""),
                [file, msg] => (file.trim(), msg.trim()),
                _ => anyhow::bail!("Invalid blacklist line: {}", trimmed),
            };

            if file.is_empty() {
                anyhow::bail!("Invalid blacklist line: {}", trimmed);
            }

            table.insert(file.to_string(), msg.to_string());

            line.clear();
        }
    } else {
        tracing::info!(
            "Blacklist file does not exist and will be created on demand: {}",
            file.display(),
        );
    }
    Ok(table)
}

/// Build a predicate that tests whether a path's basename is blacklisted.
///
/// When `blacklist_file` is `None`, logs that no blacklist is configured and
/// returns a closure that always returns `false`. When the file exists but is
/// empty (or contains only comments), behaves the same as no blacklist.
///
/// # Errors
///
/// Returns an error if [`load`] fails on the configured path.
pub fn blacklisted(blacklist_file: &Option<PathBuf>) -> anyhow::Result<impl Fn(&Path) -> bool> {
    let table: Option<HashMap<String, String>> = match blacklist_file {
        None => {
            tracing::info!("No black list file will be used");
            None
        }
        Some(path) => {
            let table = load(path)?;
            let length = table.len();
            if length > 0 {
                tracing::info!("Blacklist table has {length} unique filenames");
                Some(table)
            } else {
                None
            }
        }
    };

    let table = Arc::new(table);

    Ok(move |path: &Path| match &*table {
        None => false,
        Some(table) => path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|basename| table.contains_key(basename)),
    })
}
