#[cfg(test)]
mod tests {
    use super::*;
    use crate::person::person_create_exn;

    #[test]
    fn test_book_digest_is_stable_binary_md5() {
        let author = person_create_exn(
            &Some("Аркадий".to_string()),
            &None,
            &Some("Стругацкий".to_string()),
        );
        let book = Book {
            ext_id: Some("12345".to_string()),
            version: None,
            title: "Book Title".to_string(),
            authors: vec![author],
            lang: Some("ru".to_string()),
            genre: Some("sf".to_string()),
            filename: "bla-bla".to_string(),
            encoding: "utf8".to_string(),
        };
        let d = book_digest(&book);
        assert_eq!(d.len(), 16);
        assert_eq!(d, book_digest(&book));
        assert_eq!(
            d,
            [
                0x72, 0xb2, 0x39, 0xea, 0xfe, 0xc7, 0xb2, 0x12, 0xa4, 0x08, 0xd3, 0x0a, 0x11, 0xa1,
                0x0e, 0xf1
            ]
        );
    }
}

use crate::person::Person;
use md5;

/// Book record and creation utilities.
#[derive(Debug)] // For tests
pub struct Book {
    /// External ID (e.g. from the FB2 `id` element). Defined for most books.
    pub ext_id: Option<String>,

    /// Optional version of the book (e.g. "1.1", "1.2", ...).
    /// The tuple (version, ext_id) should be unique, but this is not enforced.
    pub version: Option<String>,

    /// Book title — this field is required and must not be empty after normalization.
    pub title: String,

    /// List of authors. May be empty (e.g. for magazines or anonymous works).
    pub authors: Vec<Person>,

    /// Book language as specified in the FB2 metadata (not validated).
    pub lang: Option<String>,

    /// Book genre as specified in the FB2 metadata (not validated).
    pub genre: Option<String>,

    /// Original filename without the .fb2 extension.
    pub filename: String,

    /// Original character encoding of the file (e.g. "utf8", "windows-1251").
    pub encoding: String,
}

/// Computes a binary MD5 digest for a book (stored as `md5_hash BYTEA` in PostgreSQL).
///
/// Concatenates: alphanumeric-only title, `ext_id`, `version`, then each author's
/// normalized `id`, and returns the raw 16-byte MD5.
pub fn book_digest(
    Book {
        ext_id,
        version,
        title,
        authors,
        ..
    }: &Book,
) -> [u8; 16] {
    let ext_id = ext_id.as_deref().unwrap_or("");
    let version = version.as_deref().unwrap_or("");
    let norm_title = normalize_title(title);

    let mut s = String::new();
    s.push_str(&norm_title);
    s.push_str(ext_id);
    s.push_str(version);
    for a in authors {
        s.push_str(&a.id);
    }
    md5::compute(s).0
}

fn normalize_title(title: &str) -> String {
    title.chars().filter(|c| c.is_alphanumeric()).collect()
}
