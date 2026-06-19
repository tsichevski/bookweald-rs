use bookweald_rs::alias::load_aliases;
use std::path::{Path, PathBuf};

#[test]
fn test_load_aliases_from_sample_fixture() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let fixture_path = Path::new(manifest_dir)
        .join("tests")
        .join("fixtures")
        .join("aliases.json");

    let aliases = load_aliases(&fixture_path).expect("Cannot load aliases");

    // Basic presence checks
    assert!(aliases.contains_key("Толстой"));
    assert!(aliases.contains_key("Л. Н. Толстой"));
    assert!(aliases.contains_key("Dostoevsky F."));

    // Canonical person correctness
    let tolstoy = aliases.get("Толстой").unwrap();
    assert_eq!(tolstoy.id, "Толстой Лев Николаевич");
    assert_eq!(tolstoy.last_name, Some("Толстой".to_string()));
    assert_eq!(tolstoy.first_name, Some("Лев".to_string()));
    assert_eq!(tolstoy.middle_name, Some("Николаевич".to_string()));

    let dost = aliases.get("Достоевский").unwrap();
    assert_eq!(dost.id, "Достоевский Федор Михайлович");
}

#[test]
fn test_load_aliases_with_line_comments() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let fixture_path = Path::new(manifest_dir)
        .join("tests")
        .join("fixtures")
        .join("aliases_with_comments.json");

    let aliases = load_aliases(&fixture_path).expect("Cannot load aliases with // comments");

    let dumas = aliases.get("Александр Дюма").expect("Western-order alias");
    assert_eq!(dumas.id, "Дюма Александр");
    assert_eq!(dumas.last_name, Some("Дюма".to_string()));
    assert_eq!(dumas.first_name, Some("Александр".to_string()));

    let kobo = aliases.get("Abe Cobo").expect("typo alias");
    assert_eq!(kobo.id, "Abe Kobo");
}

#[test]
#[should_panic(expected = "Cannot open aliases file")]
fn test_load_aliases_missing_file() {
    load_aliases(&PathBuf::from("/non/existent/aliases.json")).expect("Canno load aliases");
}

#[test]
fn test_load_aliases_rejects_empty_alias() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let bad_path = Path::new(manifest_dir)
        .join("tests")
        .join("bads")
        .join("aliases_empty.json");

    let err = load_aliases(&bad_path).unwrap_err();
    assert!(
        err.to_string().contains("empty alias"),
        "unexpected error: {err}"
    );
}

#[test]
fn test_load_aliases_rejects_duplicate_alias() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let bad_path = Path::new(manifest_dir)
        .join("tests")
        .join("bads")
        .join("aliases_duplicate.json");

    let err = load_aliases(&bad_path).unwrap_err();
    assert!(
        err.to_string().contains("duplicate alias"),
        "unexpected error: {err}"
    );
}

#[test]
#[should_panic(expected = "Invalid aliases JSON")]
fn test_load_aliases_invalid_json() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let bad_path = Path::new(manifest_dir)
        .join("tests")
        .join("bads")
        .join("aliases.json");

    // For simplicity we can also just pass a non-JSON path, but a dedicated fixture is cleaner
    load_aliases(&bad_path).expect("Invalid JSON");
}
