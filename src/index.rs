use crate::{book, db, fb2_parse, person::Person};
use ahash::{HashMap, HashMapExt, HashSet};
use anyhow::Result;
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use sqlx::PgPool;
use std::path::PathBuf;
use tokio::sync::mpsc;

const BATCH_SIZE: usize = 1000;
/// Flush pending authors once this many unique names have accumulated.
const PERSON_BATCH_SIZE: usize = db::PERSON_INSERT_CHUNK;

pub async fn index(
    inputs: Vec<PathBuf>,
    aliases: &Option<HashMap<String, Person>>,
    _overwrite: bool,
    pool: &PgPool,
) -> Result<()> {
    let existing_md5s: HashSet<[u8; 16]> = db::load_existing_md5s(pool).await?;
    let mut person_cache: HashMap<String, i32> = db::load_person_cache(pool).await?;

    let (tx, mut rx) = mpsc::unbounded_channel();

    let aliases_clone = aliases.clone();
    let producer_handle = tokio::task::spawn_blocking(move || {
        inputs.par_iter().for_each(|path| {
            let book: book::Book = match fb2_parse::parse_book_info(path, &aliases_clone) {
                Ok(book) => book,
                Err(e) => {
                    tracing::warn!(?path, "parse failed: {}", e);
                    return;
                }
            };

            let md5 = book::book_digest(&book);
            if tx.send((book, md5)).is_err() {
                return;
            }
        });
    });

    let mut new_md5s: HashMap<[u8; 16], String> = HashMap::new();
    let mut batch: Vec<(book::Book, [u8; 16])> = Vec::with_capacity(BATCH_SIZE);
    let mut pending_persons: HashMap<String, Person> = HashMap::new();
    let mut processing_error: Option<anyhow::Error> = None;

    fn ingest(
        book: book::Book,
        md5: [u8; 16],
        new_md5s: &mut HashMap<[u8; 16], String>,
        batch: &mut Vec<(book::Book, [u8; 16])>,
        pending_persons: &mut HashMap<String, Person>,
        person_cache: &HashMap<String, i32>,
    ) {
        if new_md5s.contains_key(&md5) {
            tracing::warn!(
                "Ignoring duplicate md5 in this run: '{}' (previously '{}')",
                book.filename,
                new_md5s.get(&md5).expect("must exist")
            );
            return;
        }
        new_md5s.insert(md5, book.filename.clone());
        for author in &book.authors {
            if !person_cache.contains_key(&author.id) {
                pending_persons
                    .entry(author.id.clone())
                    .or_insert_with(|| author.clone());
            }
        }
        batch.push((book, md5));
    }

    fn try_drain(
        rx: &mut mpsc::UnboundedReceiver<(book::Book, [u8; 16])>,
        new_md5s: &mut HashMap<[u8; 16], String>,
        batch: &mut Vec<(book::Book, [u8; 16])>,
        pending_persons: &mut HashMap<String, Person>,
        person_cache: &HashMap<String, i32>,
    ) {
        while let Ok((book, md5)) = rx.try_recv() {
            ingest(book, md5, new_md5s, batch, pending_persons, person_cache);
        }
    }

    /// Queue authors from these books that are not yet in the person cache.
    fn queue_missing_authors(
        books: &[(book::Book, [u8; 16])],
        pending_persons: &mut HashMap<String, Person>,
        person_cache: &HashMap<String, i32>,
    ) {
        for (book, _) in books {
            for author in &book.authors {
                if !person_cache.contains_key(&author.id) {
                    pending_persons
                        .entry(author.id.clone())
                        .or_insert_with(|| author.clone());
                }
            }
        }
    }

    async fn process_batch(
        pool: &PgPool,
        batch: &mut Vec<(book::Book, [u8; 16])>,
        pending_persons: &mut HashMap<String, Person>,
        person_cache: &mut HashMap<String, i32>,
        existing_md5s: &HashSet<[u8; 16]>,
        new_md5s: &mut HashMap<[u8; 16], String>,
        rx: &mut mpsc::UnboundedReceiver<(book::Book, [u8; 16])>,
    ) -> Result<()> {
        while !batch.is_empty() {
            let n = std::cmp::min(BATCH_SIZE, batch.len());
            let chunk: Vec<_> = batch.drain(..n).collect();

            let (new_books, existing_books): (Vec<_>, Vec<_>) = chunk
                .into_iter()
                .partition(|(_, md5)| !existing_md5s.contains(md5));

            queue_missing_authors(&new_books, pending_persons, person_cache);

            let (existing_book_ids, existing_linked_norms) = if existing_books.is_empty() {
                (HashMap::new(), HashMap::new())
            } else {
                let md5_refs: Vec<&[u8]> = existing_books
                    .iter()
                    .map(|(_, md5)| md5.as_slice())
                    .collect();
                let book_id_map = db::lookup_book_ids_by_md5(pool, &md5_refs).await?;
                let book_ids: Vec<i32> = book_id_map.values().copied().collect();
                let linked_norms = db::lookup_linked_author_norms(pool, &book_ids).await?;

                for (book, md5) in &existing_books {
                    let Some(&book_db_id) = book_id_map.get(md5) else {
                        continue;
                    };
                    let existing = linked_norms.get(&book_db_id);
                    for author in &book.authors {
                        if existing.is_some_and(|set| set.contains(&author.id)) {
                            continue;
                        }
                        pending_persons
                            .entry(author.id.clone())
                            .or_insert_with(|| author.clone());
                    }
                }

                (book_id_map, linked_norms)
            };

            // Authors must be in cache before we link them to books.
            flush_persons(pool, pending_persons, person_cache).await?;

            let mut links: Vec<(i32, i32)> = Vec::new();

            if !new_books.is_empty() {
                let book_id_map = db::insert_batch(pool, &new_books).await?;
                for (book, md5) in &new_books {
                    if let Some(&book_db_id) = book_id_map.get(md5) {
                        for author in &book.authors {
                            if let Some(&person_db_id) = person_cache.get(&author.id) {
                                links.push((book_db_id, person_db_id));
                            } else {
                                tracing::warn!("Author {} not found in person cache", author.id);
                            }
                        }
                    }
                }
            }

            for (book, md5) in &existing_books {
                let Some(&book_db_id) = existing_book_ids.get(md5) else {
                    tracing::warn!(
                        "Existing md5 not found in DB: {}",
                        hex::encode(md5)
                    );
                    continue;
                };
                let existing = existing_linked_norms.get(&book_db_id);
                for author in &book.authors {
                    if existing.is_some_and(|set| set.contains(&author.id)) {
                        continue;
                    }
                    if let Some(&person_db_id) = person_cache.get(&author.id) {
                        links.push((book_db_id, person_db_id));
                    } else {
                        tracing::warn!(
                            "Author {} not found after flush for existing book",
                            author.id
                        );
                    }
                }
            }

            if !links.is_empty() {
                db::insert_book_authors(pool, &links).await?;
            }

            tracing::debug!(
                "Committed chunk: {} new, {} existing, {} links",
                new_books.len(),
                existing_books.len(),
                links.len()
            );

            try_drain(rx, new_md5s, batch, pending_persons, person_cache);
        }
        Ok(())
    }

    while let Some((book, md5)) = rx.recv().await {
        ingest(
            book,
            md5,
            &mut new_md5s,
            &mut batch,
            &mut pending_persons,
            &person_cache,
        );
        try_drain(
            &mut rx,
            &mut new_md5s,
            &mut batch,
            &mut pending_persons,
            &person_cache,
        );

        if let Err(e) =
            flush_persons_if_ready(pool, &mut pending_persons, &mut person_cache).await
        {
            processing_error = Some(e);
            break;
        }

        if batch.len() >= BATCH_SIZE {
            if let Err(e) = process_batch(
                pool,
                &mut batch,
                &mut pending_persons,
                &mut person_cache,
                &existing_md5s,
                &mut new_md5s,
                &mut rx,
            )
            .await
            {
                processing_error = Some(e);
                break;
            }
            try_drain(
                &mut rx,
                &mut new_md5s,
                &mut batch,
                &mut pending_persons,
                &person_cache,
            );
        }
    }

    if processing_error.is_none() {
        if let Err(e) = flush_persons(pool, &mut pending_persons, &mut person_cache).await {
            processing_error = Some(e);
        }
    }

    if processing_error.is_none() && !batch.is_empty() {
        if let Err(e) = process_batch(
            pool,
            &mut batch,
            &mut pending_persons,
            &mut person_cache,
            &existing_md5s,
            &mut new_md5s,
            &mut rx,
        )
        .await
        {
            processing_error = Some(e);
        }
    }

    if processing_error.is_some() {
        drop(rx);
    }

    let _ = producer_handle.await;

    if let Some(e) = processing_error {
        return Err(e);
    }

    Ok(())
}

/// Flush pending authors in chunks once the buffer reaches [`PERSON_BATCH_SIZE`].
async fn flush_persons_if_ready(
    pool: &PgPool,
    pending: &mut HashMap<String, Person>,
    cache: &mut HashMap<String, i32>,
) -> Result<()> {
    while pending.len() >= PERSON_BATCH_SIZE {
        flush_persons_chunk(pool, pending, cache).await?;
    }
    Ok(())
}

/// Drain all pending authors into the database (in chunks via `ensure_persons`).
async fn flush_persons(
    pool: &PgPool,
    pending: &mut HashMap<String, Person>,
    cache: &mut HashMap<String, i32>,
) -> Result<()> {
    while !pending.is_empty() {
        flush_persons_chunk(pool, pending, cache).await?;
    }
    Ok(())
}

async fn flush_persons_chunk(
    pool: &PgPool,
    pending: &mut HashMap<String, Person>,
    cache: &mut HashMap<String, i32>,
) -> Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    // Do not use `drain().take(n)` — dropping the drain iterator destroys unconsumed entries.
    let take = pending.len().min(PERSON_BATCH_SIZE);
    let keys: Vec<String> = pending.keys().take(take).cloned().collect();
    let persons: Vec<Person> = keys
        .into_iter()
        .filter_map(|k| pending.remove(&k))
        .collect();
    if persons.is_empty() {
        return Ok(());
    }
    let new_ids = db::ensure_persons(pool, &persons).await?;
    cache.extend(new_ids);
    Ok(())
}
