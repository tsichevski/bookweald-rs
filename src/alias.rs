use crate::person::{Person, person_create_exn};
use ahash::{HashMap, HashMapExt};
use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;
use tracing::info;

/// Author alias handling for book metadata normalization.
fn person_from_string_exn(s: &str) -> Person {
    let parts: Vec<&str> = s.trim().split_whitespace().collect();

    match parts.as_slice() {
        [last, first, middle] => person_create_exn(
            &Some(last.to_string()),
            &Some(first.to_string()),
            &Some(middle.to_string()),
        ),
        [last, first] => {
            person_create_exn(&Some(last.to_string()), &Some(first.to_string()), &None)
        }
        [last] => person_create_exn(&Some(last.to_string()), &None, &None),
        _ => panic!(
            "Cannot parse string to person: [{}]\n\
             Expected 1–3 parts: \"Last\", \"Last First\", or \"Last First Middle\"",
            s
        ),
    }
}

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
        if let serde_json::Value::Array(alias_list) = aliases_json {
            let canonical_person = person_from_string_exn(canonical.trim());
            for alias_val in alias_list {
                if let serde_json::Value::String(alias) = alias_val {
                    let trimmed = alias.trim().to_string();
                    if !trimmed.is_empty() {
                        table.insert(trimmed, canonical_person.clone());
                    }
                }
            }
        }
    }

    info!(
        "Loaded {} aliases from {}",
        table.len(),
        path.display()
    );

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

        let p3 = person_from_string_exn("Pushkin Alexander");
        assert_eq!(p3.id, "Pushkin Alexander");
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
        let dir = std::env::temp_dir().join(format!(
            "bookweald_aliases_test_{}",
            std::process::id()
        ));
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

}
