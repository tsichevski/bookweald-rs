use crate::book::Book;
use crate::person::Person;
use ahash::{HashMap, HashMapExt, HashSet, HashSetExt};
use anyhow::{Context, Result};
use futures_util::TryStreamExt;
use sqlx::PgPool;
use sqlx::Row;
use std::sync::OnceLock;
use tracing::*;

pub type DbPool = sqlx::PgPool;

/// Maximum rows per `ensure_persons` UNNEST insert (keeps statements under ~1s).
pub const PERSON_INSERT_CHUNK: usize = 8192;

static DB_POOL: OnceLock<PgPool> = OnceLock::new();

pub async fn connect_async(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    dbname: &str,
) -> Result<PgPool> {
    let url = format!(
        "postgres://{}:{}@{}:{}/{}",
        user, password, host, port, dbname
    );
    let pool = PgPool::connect(&url)
        .await
        .context("Failed to connect (R/W user)")?;
    info!("DB pool created");
    Ok(pool)
}

pub fn store_pool(pool: PgPool) {
    DB_POOL.set(pool).expect("Pool already stored");
}

/// Initialize `books`, `persons`, and `book_authors` tables.
pub async fn init_schema(admin_pool: &PgPool, overwrite: bool) -> Result<(), sqlx::Error> {
    let mut tx = admin_pool.begin().await?;

    if overwrite {
        sqlx::query("DROP TABLE IF EXISTS book_authors CASCADE")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DROP TABLE IF EXISTS books CASCADE")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DROP TABLE IF EXISTS persons CASCADE")
            .execute(&mut *tx)
            .await?;
    }

    let if_not_exists = if overwrite { "" } else { "IF NOT EXISTS" };

    sqlx::query(&format!(
        r#"
CREATE TABLE {if_not_exists} books (
    id          SERIAL PRIMARY KEY,
    md5_hash    BYTEA NOT NULL UNIQUE,
    ext_id      TEXT,
    version     TEXT,
    title       TEXT NOT NULL,
    encoding    TEXT NOT NULL,
    lang        TEXT,
    genre       TEXT,
    filename    TEXT NOT NULL,
    CHECK (octet_length(md5_hash) = 16)
)"#
    ))
    .execute(&mut *tx)
    .await?;

    sqlx::query("ALTER TABLE books OWNER TO books")
        .execute(&mut *tx)
        .await?;

    sqlx::query(&format!(
        r#"
CREATE TABLE {if_not_exists} persons (
    id               SERIAL PRIMARY KEY,
    first_name       TEXT,
    middle_name      TEXT,
    last_name        TEXT,
    normalized_name  TEXT NOT NULL UNIQUE
)"#
    ))
    .execute(&mut *tx)
    .await?;

    sqlx::query("ALTER TABLE persons OWNER TO books")
        .execute(&mut *tx)
        .await?;

    sqlx::query(&format!(
        r#"
CREATE TABLE {if_not_exists} book_authors (
    book_id    INTEGER REFERENCES books(id) ON DELETE CASCADE,
    person_id  INTEGER REFERENCES persons(id) ON DELETE CASCADE,
    PRIMARY KEY (book_id, person_id)
)"#
    ))
    .execute(&mut *tx)
    .await?;

    sqlx::query("ALTER TABLE book_authors OWNER TO books")
        .execute(&mut *tx)
        .await?;

    sqlx::query(&format!(
        "CREATE INDEX {if_not_exists} idx_books_md5_hash ON books(md5_hash)"
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "CREATE INDEX {if_not_exists} idx_persons_normalized_name ON persons(normalized_name)"
    ))
    .execute(&mut *tx)
    .await?;

    tx.commit().await
}

/// Load all existing MD5 fingerprints from the books table.
pub async fn load_existing_md5s(pool: &DbPool) -> Result<HashSet<[u8; 16]>> {
    let mut md5s = HashSet::new();

    let mut rows = sqlx::query("SELECT md5_hash FROM books").fetch(pool);

    while let Some(row) = rows.try_next().await? {
        let md5_bytes: Vec<u8> = row.try_get("md5_hash")?;
        if md5_bytes.len() == 16 {
            let mut arr = [0u8; 16];
            arr.copy_from_slice(&md5_bytes);
            md5s.insert(arr);
        }
    }

    info!("Loaded {} existing MD5 fingerprints from DB", md5s.len());
    Ok(md5s)
}

/// Preload normalized_name → id for all persons (speeds re-indexing).
pub async fn load_person_cache(pool: &DbPool) -> Result<HashMap<String, i32>> {
    let mut cache = HashMap::new();
    let mut rows = sqlx::query("SELECT id, normalized_name FROM persons").fetch(pool);

    while let Some(row) = rows.try_next().await? {
        let pid: i32 = row.try_get("id")?;
        let name: String = row.try_get("normalized_name")?;
        cache.insert(name, pid);
    }

    info!("Loaded {} persons into cache", cache.len());
    Ok(cache)
}

pub async fn insert_batch(
    pool: &PgPool,
    batch: &[(Book, [u8; 16])],
) -> Result<HashMap<[u8; 16], i32>> {
    let n = batch.len();
    let mut md5_hashs: Vec<&[u8]> = Vec::with_capacity(n);
    let mut ext_ids: Vec<Option<&str>> = Vec::with_capacity(n);
    let mut versions: Vec<Option<&str>> = Vec::with_capacity(n);
    let mut titles: Vec<&str> = Vec::with_capacity(n);
    let mut langs: Vec<Option<&str>> = Vec::with_capacity(n);
    let mut genres: Vec<Option<&str>> = Vec::with_capacity(n);
    let mut filenames: Vec<&str> = Vec::with_capacity(n);
    let mut encodings: Vec<&str> = Vec::with_capacity(n);

    for (b, md5) in batch {
        md5_hashs.push(md5.as_slice());
        ext_ids.push(b.ext_id.as_deref());
        versions.push(b.version.as_deref());
        titles.push(&b.title);
        langs.push(b.lang.as_deref());
        genres.push(b.genre.as_deref());
        filenames.push(&b.filename);
        encodings.push(&b.encoding);
    }

    let book_rows = sqlx::query(
        "INSERT INTO books (md5_hash, ext_id, version, title, lang, genre, filename, encoding)
         SELECT * FROM UNNEST($1::bytea[], $2::text[], $3::text[], $4::text[], $5::text[], $6::text[], $7::text[], $8::text[])
         RETURNING id, md5_hash",
    )
    .bind(md5_hashs)
    .bind(ext_ids)
    .bind(versions)
    .bind(titles)
    .bind(langs)
    .bind(genres)
    .bind(filenames)
    .bind(encodings)
    .fetch_all(pool)
    .await?;

    let mut book_map: HashMap<[u8; 16], i32> = HashMap::new();
    for row in book_rows {
        let bid: i32 = row.try_get("id")?;
        let md5v: Vec<u8> = row.try_get("md5_hash")?;
        if md5v.len() == 16 {
            let mut arr = [0u8; 16];
            arr.copy_from_slice(&md5v);
            book_map.insert(arr, bid);
        }
    }

    Ok(book_map)
}

/// Look up database ids for books that already exist (by md5_hash).
pub async fn lookup_book_ids_by_md5(
    pool: &PgPool,
    md5s: &[&[u8]],
) -> Result<HashMap<[u8; 16], i32>> {
    if md5s.is_empty() {
        return Ok(HashMap::new());
    }

    let rows = sqlx::query("SELECT id, md5_hash FROM books WHERE md5_hash = ANY($1::bytea[])")
        .bind(md5s)
        .fetch_all(pool)
        .await?;

    let mut map: HashMap<[u8; 16], i32> = HashMap::new();
    for row in rows {
        let bid: i32 = row.try_get("id")?;
        let md5v: Vec<u8> = row.try_get("md5_hash")?;
        if md5v.len() == 16 {
            let mut arr = [0u8; 16];
            arr.copy_from_slice(&md5v);
            map.insert(arr, bid);
        }
    }
    Ok(map)
}

/// Returns, per book_id, the set of normalized author names already linked.
pub async fn lookup_linked_author_norms(
    pool: &PgPool,
    book_ids: &[i32],
) -> Result<HashMap<i32, HashSet<String>>> {
    if book_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows = sqlx::query(
        "SELECT ba.book_id, p.normalized_name
         FROM book_authors ba
         JOIN persons p ON ba.person_id = p.id
         WHERE ba.book_id = ANY($1::int4[])",
    )
    .bind(book_ids)
    .fetch_all(pool)
    .await?;

    let mut map: HashMap<i32, HashSet<String>> = HashMap::new();
    for row in rows {
        let book_id: i32 = row.try_get("book_id")?;
        let norm: String = row.try_get("normalized_name")?;
        map.entry(book_id).or_default().insert(norm);
    }
    Ok(map)
}

/// Ensures persons exist and returns normalized_name → id for the given slice.
/// Large slices are split into chunks of [`PERSON_INSERT_CHUNK`].
pub async fn ensure_persons(
    pool: &PgPool,
    persons: &[Person],
) -> Result<HashMap<String, i32>> {
    let mut map = HashMap::new();
    for chunk in persons.chunks(PERSON_INSERT_CHUNK) {
        map.extend(ensure_persons_chunk(pool, chunk).await?);
    }
    Ok(map)
}

async fn ensure_persons_chunk(
    pool: &PgPool,
    persons: &[Person],
) -> Result<HashMap<String, i32>> {
    if persons.is_empty() {
        return Ok(HashMap::new());
    }

    let first_names: Vec<Option<&str>> = persons
        .iter()
        .map(|p| p.first_name.as_deref())
        .collect();
    let middle_names: Vec<Option<&str>> = persons
        .iter()
        .map(|p| p.middle_name.as_deref())
        .collect();
    let last_names: Vec<Option<&str>> = persons
        .iter()
        .map(|p| p.last_name.as_deref())
        .collect();
    let norms: Vec<String> = persons.iter().map(|p| p.id.clone()).collect();
    let norm_refs: Vec<&str> = norms.iter().map(String::as_str).collect();

    let rows = sqlx::query(
        r#"
        INSERT INTO persons (first_name, middle_name, last_name, normalized_name)
        SELECT * FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[])
        ON CONFLICT (normalized_name) DO UPDATE SET id = persons.id
        RETURNING id, normalized_name
        "#,
    )
    .bind(&first_names)
    .bind(&middle_names)
    .bind(&last_names)
    .bind(&norm_refs)
    .fetch_all(pool)
    .await?;

    let mut map: HashMap<String, i32> = HashMap::new();
    for row in rows {
        let pid: i32 = row.try_get("id")?;
        let name: String = row.try_get("normalized_name")?;
        map.insert(name, pid);
    }
    Ok(map)
}

pub async fn insert_book_authors(pool: &PgPool, pairs: &[(i32, i32)]) -> Result<()> {
    if pairs.is_empty() {
        return Ok(());
    }

    let mut book_ids: Vec<i32> = Vec::with_capacity(pairs.len());
    let mut person_ids: Vec<i32> = Vec::with_capacity(pairs.len());
    for (b, p) in pairs {
        book_ids.push(*b);
        person_ids.push(*p);
    }

    sqlx::query(
        r#"
        INSERT INTO book_authors (book_id, person_id)
        SELECT * FROM UNNEST($1::int4[], $2::int4[])
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(book_ids)
    .bind(person_ids)
    .execute(pool)
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_connect_store_and_init_schema() {
        let admin_pool = connect_async("localhost", 5432, "admin", "admin", "books")
            .await
            .expect("Failed to connect as admin");

        init_schema(&admin_pool, true)
            .await
            .expect("Failed to replace schema");

        let rw_pool = connect_async("localhost", 5432, "books", "books", "books")
            .await
            .expect("Failed to connect R/W user");
        store_pool(rw_pool);

        let pool = DB_POOL.get().expect("R/W pool should be stored");

        let books_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM books")
            .fetch_one(pool)
            .await
            .expect("Query books failed");

        let persons_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM persons")
            .fetch_one(pool)
            .await
            .expect("Query persons failed");

        assert_eq!(books_count, 0);
        assert_eq!(persons_count, 0);

        println!("✅ connect / store_pool / init_schema test passed");
    }

    #[tokio::test]
    async fn test_connect_invalid() {
        let result = connect_async("localhost", 5432, "baduser", "wrongpass", "nonexistent").await;
        assert!(result.is_err());
    }
}