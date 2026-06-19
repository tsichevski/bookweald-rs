//! Author alias tables for book metadata normalization.
//!
//! An aliases file maps variant author spellings found in FB2 metadata to a single
//! canonical [`Person`]. Keys in the file are the canonical name (surname first);
//! each value is a list of alias strings that should resolve to that person.
//!
//! The file is JSON5: standard JSON plus `//` line comments and `/* */` block
//! comments.
//!
//! # File format
//!
//! ```json
//! {
//!   "Толстой Лев Николаевич": ["Толстой", "Л. Н. Толстой", "Tolstoy Leo"],
//!   "Достоевский Фёдор Михайлович": ["Достоевский", "Dostoevsky F."]
//! }
//! ```
//!
//! Canonical keys use 1–3 whitespace-separated parts: `"Last"`, `"Last First"`,
//! or `"Last First Middle"`. Aliases may be any string that appears as an author
//! name in catalog data; they are looked up verbatim after trimming.
//!
//! # Public API
//!
//! - [`load_aliases`] — read an aliases file and build the alias → canonical map
//!   used by [`crate::fb2_parse::parse_book_info`] and indexing.

use crate::person::{Person, person_create_exn};
use ahash::{HashMap, HashMapExt};
use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;
use tracing::info;

/// Parse canonical alias name: surname first, 1–3 whitespace-separated parts.
fn person_from_string_exn(s: &str) -> Person {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if !(1..=3).contains(&parts.len()) {
        panic!(
            "Cannot parse string to person: [{}]\n\
             Expected 1–3 parts: \"Last\", \"Last First\", or \"Last First Middle\"",
            s
        );
    }
    let part = |i: usize| parts.get(i).map(|p| p.to_string());
    person_create_exn(&part(0), &part(1), &part(2))
}

/// Load an aliases file and return a lookup table from alias string to canonical [`Person`].
///
/// Each object key is parsed as the canonical author (surname-first, 1–3 name parts).
/// Every string in the corresponding array is inserted into the map. Duplicate alias
/// strings — within one array or across the whole file — are rejected.
///
/// Logs the number of aliases loaded at `info` level.
///
/// # Errors
///
/// - I/O failure reading `path`
/// - JSON5 parse error (line/column included in the message)
/// - Top-level value is not a JSON object
/// - Empty canonical key or alias string (after trimming)
/// - Empty alias array for a canonical entry
/// - Duplicate alias string (including repeats in a single array)
///
/// # Panics
///
/// Panics if a canonical key has the wrong number of name parts (not 1–3).
/// Alias strings are never parsed as canonical names.
pub fn load_aliases(path: &PathBuf) -> Result<HashMap<String, Person>> {
    let raw = fs::read_to_string(path).context("Cannot open aliases file")?;
    let json: serde_json::Value = json5::from_str(&raw).map_err(|e| {
        let (line, column) = match e.position() {
            Some(pos) => (pos.line, pos.column),
            None => (0, 0),
        };
        anyhow::anyhow!(
            "Invalid aliases JSON in {} (line {}, column {}): {}",
            path.display(),
            line,
            column,
            e
        )
    })?;
    let obj = match json {
        serde_json::Value::Object(obj) => obj,
        _ => anyhow::bail!(format!(
            "aliases.json must be a JSON object.\nFile: {:?}",
            path
        )),
    };

    let mut table = HashMap::with_capacity(512);

    for (canonical, aliases_json) in obj {
        let canonical_trimmed = canonical.trim();
        if canonical_trimmed.is_empty() {
            anyhow::bail!("empty canonical key in aliases file");
        }

        let alias_list = match aliases_json {
            serde_json::Value::Array(list) => list,
            _ => anyhow::bail!(
                "canonical {:?} must have a JSON array of alias strings",
                canonical_trimmed
            ),
        };

        if alias_list.is_empty() {
            anyhow::bail!("empty alias list for canonical {:?}", canonical_trimmed);
        }

        let canonical_person = person_from_string_exn(canonical_trimmed);
        for alias_val in alias_list {
            let alias = match alias_val {
                serde_json::Value::String(s) => s,
                _ => anyhow::bail!(
                    "non-string alias under canonical {:?}",
                    canonical_trimmed
                ),
            };
            let trimmed = alias.trim();
            if trimmed.is_empty() {
                anyhow::bail!("empty alias under canonical {:?}", canonical_trimmed);
            }
            if let Some(previous) = table.insert(trimmed.to_string(), canonical_person.clone()) {
                if previous.id == canonical_person.id {
                    anyhow::bail!(
                        "duplicate alias {:?} under canonical {:?}",
                        trimmed,
                        canonical_trimmed
                    );
                }
                anyhow::bail!(
                    "alias {:?} already maps to {:?}, cannot also map to {:?}",
                    trimmed,
                    previous.id,
                    canonical_person.id
                );
            }
        }
    }

    info!("Loaded {} aliases from {}", table.len(), path.display());

    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_person_from_string_exn() {
        let p1 = person_from_string_exn(" Толстой Лев Николаевич\t");
        assert_eq!(p1.id, "Толстой Лев Николаевич"); // ← now correct
        assert_eq!(p1.last_name, Some("Толстой".to_string()));
        assert_eq!(p1.first_name, Some("Лев".to_string()));
        assert_eq!(p1.middle_name, Some("Николаевич".to_string()));

        let p2 = person_from_string_exn("   Достоевский   ");
        assert_eq!(p2.id, "Достоевский");
        assert_eq!(p2.first_name, None);
        assert_eq!(p2.last_name, Some("Достоевский".to_string()));
        assert_eq!(p2.middle_name, None);

        let p3 = person_from_string_exn("Pushkin Alexander");
        assert_eq!(p3.id, "Pushkin Alexander");
        assert_eq!(p3.middle_name, None);
    }

    #[test]
    #[should_panic(expected = "Cannot parse string to person")]
    fn test_too_many_parts() {
        person_from_string_exn("Too Many Names Here");
    }

    #[test]
    #[should_panic(expected = "Cannot parse string to person")]
    fn test_empty() {
        person_from_string_exn("  \t\n");
    }

    #[test]
    fn test_load_aliases_with_jsonc_comments() {
        let dir =
            std::env::temp_dir().join(format!("bookweald_aliases_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("aliases.json");
        fs::write(
            &path,
            r#"{
  // surname-first canonical
  "Толстой Лев Николаевич": ["Толстой", "Л. Н. Толстой"]
}"#,
        )
        .expect("write temp aliases");

        let table = load_aliases(&path).expect("load JSONC aliases");
        let tolstoy = table.get("Толстой").expect("alias present");
        assert_eq!(tolstoy.id, "Толстой Лев Николаевич");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_aliases_rejects_duplicate_in_one_array() {
        let dir =
            std::env::temp_dir().join(format!("bookweald_aliases_dup_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("aliases.json");
        fs::write(
            &path,
            r#"{ "Абвов Алексей Сергеевич": ["Абвов Алексей", "Абвов Алексей"] }"#,
        )
        .expect("write temp aliases");

        let err = load_aliases(&path).unwrap_err();
        assert!(
            err.to_string().contains("duplicate alias"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_aliases_rejects_duplicate_across_canonicals() {
        let dir =
            std::env::temp_dir().join(format!("bookweald_aliases_dup2_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("aliases.json");
        fs::write(
            &path,
            r#"{
  "Толстой Лев Николаевич": ["Толстой"],
  "Толстой Лев": ["Толстой"]
}"#,
        )
        .expect("write temp aliases");

        let err = load_aliases(&path).unwrap_err();
        assert!(
            err.to_string().contains("already maps to"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_aliases_rejects_empty_canonical_key() {
        let dir =
            std::env::temp_dir().join(format!("bookweald_aliases_empty_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("aliases.json");
        fs::write(&path, r#"{ "": ["Толстой"] }"#).expect("write temp aliases");

        let err = load_aliases(&path).unwrap_err();
        assert!(
            err.to_string().contains("empty canonical key"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_aliases_rejects_empty_alias() {
        let dir =
            std::env::temp_dir().join(format!("bookweald_aliases_empty2_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("aliases.json");
        fs::write(&path, r#"{ "Толстой Лев": ["Толстой", "  "] }"#).expect("write temp aliases");

        let err = load_aliases(&path).unwrap_err();
        assert!(
            err.to_string().contains("empty alias"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_aliases_rejects_empty_alias_list() {
        let dir =
            std::env::temp_dir().join(format!("bookweald_aliases_empty3_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("aliases.json");
        fs::write(&path, r#"{ "Толстой Лев": [] }"#).expect("write temp aliases");

        let err = load_aliases(&path).unwrap_err();
        assert!(
            err.to_string().contains("empty alias list"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
