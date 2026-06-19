---
name: bookweald-rs
description: >
  Rust FB2 library indexer with PostgreSQL (bookweald-rs), evolved from
  an OCaml ancestor but already more capable. Use when working on indexing,
  aliases, person cache, database schema, FB2 parsing, performance, or
  porting/implementing missing features. Consult /mnt/sdd1/Projects/bookweald
  for unimplemented Rust features only. Triggers: bookweald, index freeze,
  person cache, aliases.json, json5, md5_hash BYTEA, sqlx, cargo test,
  bookweald init/index/schema-init, group command, unimplemented.
---

# bookweald-rs

Rust FB2 library indexer. Binary: `bookweald` (`src/tool.rs`). Library crate: `bookweald_rs` (`src/lib.rs`).

## Relationship to the ancestor project

bookweald-rs originated from the OCaml **bookweald** project at `/mnt/sdd1/Projects/bookweald`.

**This Rust codebase is already — and is intended to remain — more advanced than its ancestor.** Do not treat the OCaml code as the target design. Prefer Rust idioms, async I/O, batch DB operations, and improvements already present here (JSON5 aliases with validation, parallel index pipeline, person cache preloading, etc.).

**When to consult the ancestor:** only for features **not yet implemented** in bookweald-rs (e.g. `Group` in `tool.rs`, other `not implemented` CLI paths). Read the OCaml source to understand intent and edge cases, then implement in Rust on its own terms — often better than a literal port.

**When not to consult the ancestor:** bug fixes, performance work, or behavior in modules that already exist in Rust. Trust the Rust implementation and its tests first.

## Coding rule — no ancestor references in Rust

**Never mention OCaml, the ancestor bookweald project, or `/mnt/sdd1/Projects/bookweald` in Rust code** — not in `src/`, `tests/`, rustdoc (`///`), or inline comments (`//`).

When comparing behavior with the ancestor implementation, do that privately during development; write Rust comments and docs in standalone terms only.

Before finishing a change, run:

```bash
rg -i 'ocaml|/mnt/sdd1/Projects/bookweald' src/ tests/
```

The command must return no matches.

## Architecture

| Module | Role |
|--------|------|
| `src/tool.rs` | CLI: `init`, `extract`, `validate`, `schema-init`, `index` |
| `src/config.rs` | JSON5 config (`~/.config/bookweald/config.json` or `./config.json`) |
| `src/fb2_parse.rs` | Parse FB2 metadata → `Book` + `Person` authors |
| `src/alias.rs` | Load alias table (JSON5); alias string → canonical `Person` |
| `src/person.rs` | `Person` struct; `id` = normalized full name |
| `src/book.rs` | `Book` struct; `book_digest()` → 16-byte MD5 |
| `src/index.rs` | Parallel parse + async DB insert pipeline |
| `src/db.rs` | PostgreSQL schema, batch inserts, person cache |
| `src/normalize.rs` | Name/title normalization |
| `src/blacklist.rs` | Validation blacklist file |
| `src/extract.rs` | Unzip FB2 from archives |
| `src/validate.rs` | XSD/XML validation |

## Critical conventions

### Author / person names

- **Canonical order is surname first:** `"Дюма Александр"`, not `"Александр Дюма"`.
- Canonical keys have **1–3 whitespace-separated parts:** `Last`, `Last First`, `Last First Middle`.
- `Person::id` is the normalized concatenation of name parts (used everywhere as lookup key).
- Alias strings are matched **verbatim** (after trim); they are never parsed as canonical names.

### Aliases file

- Path from config: `alias_file` (optional).
- Format: **JSON5** — `//` line comments and `/* */` block comments are allowed.
- Top-level object: canonical name → array of alias strings.
- **Rejected at load time:** duplicate alias (within or across entries), empty canonical key, empty alias string, empty alias array, non-string alias values.
- Use `json5` crate, not `serde_json`, for parsing.
- Tests: `tests/test_alias_loading.rs`, fixtures in `tests/fixtures/`, bad cases in `tests/bads/`.

### Book identity (MD5)

- `book_digest()` concatenates: alphanumeric-only title + `ext_id` + `version` + each author's `id`.
- Stored as **`BYTEA` (16 raw bytes)**, not hex text. DB column: `md5_hash BYTEA NOT NULL UNIQUE`.
- IDs are **`i32`** (`SERIAL`), not `i64`.

### Database defaults

| Setting | Default |
|---------|---------|
| host | `localhost` |
| port | `5432` |
| db/user/pass | `books` / `books` / `books` |
| admin/admin_passwd | `admin` / `admin` |

Schema tables: `books`, `persons`, `book_authors`.

## Index pipeline (`src/index.rs`)

1. Preload `existing_md5s` and full `person_cache` (`normalized_name` → `id`).
2. Rayon producer parses FB2 files; sends `(Book, md5)` via **unbounded** `tokio::sync::mpsc` channel.
3. Consumer batches books (`BATCH_SIZE = 1000`), flushes persons in chunks (`PERSON_INSERT_CHUNK = 8192`).
4. **New books** (md5 not in DB): insert book + link authors.
5. **Existing books** (md5 in DB): only link **missing** author associations (re-index behavior).

### Gotchas — do not regress

- **Never use `HashMap::drain().take(n)`** for `pending_persons` — dropping the drain iterator destroys unconsumed entries. Use explicit key collection + `remove()` (see `flush_persons_chunk`).
- **Always `flush_persons` before linking** authors to books; otherwise `"Author X not found in person cache"` warnings appear.
- Use **unbounded** mpsc, not bounded `crossbeam-channel` (bounded channel caused index deadlocks).
- `queue_missing_authors` must run for both new and existing books when authors are absent from cache.
- Person inserts use `ensure_persons` with `RETURNING` and update `person_cache` immediately.

## Common commands

```bash
# Dependencies (Debian/Ubuntu)
sudo apt install pkg-config libclang-dev libxml2-dev

# Build / install
cargo build --release
cargo install --path . --force

# Config
bookweald init
bookweald init --force

# Database
bookweald schema-init
bookweald schema-init --overwrite

# Index library
bookweald index /path/to/books
bookweald index /path/to/books -j 8

# Tests
cargo test
cargo doc --no-deps   # should produce no warnings

# Dry run (CLI flag or config dry_run)
bookweald -n index /path/to/books
```

Config also supports JSON5 comments. Key fields: `library_dir`, `target_dir`, `alias_file`, `blacklist`, `database`.

## When fixing bugs

1. Reproduce with `cargo test` or a small `bookweald index` on a fixture.
2. Keep changes minimal — match existing module style (ahash `HashMap`, `anyhow::Result`, `tracing` logs).
3. Run `cargo test` and `cargo doc --no-deps` before finishing.
4. Confirm no OCaml or ancestor-project mentions in `src/` or `tests/` (see coding rule above).
5. For alias changes, add/extend tests in `tests/test_alias_loading.rs`.

## When implementing missing features

1. Confirm the feature is absent in Rust (`tool.rs`, `src/`, tests).
2. Read the corresponding OCaml code under `/mnt/sdd1/Projects/bookweald` for requirements and edge cases.
3. Design the Rust version to fit existing modules and exceed ancestor capabilities where straightforward (validation, concurrency, error messages, docs).
4. Add tests and rustdoc; never copy OCaml naming or comments into Rust source.
5. Update this skill if a major new subsystem is added.

## Unimplemented CLI commands

`Group` and other `_* => bail!("not implemented")` paths in `tool.rs` — consult the ancestor for behavior, then implement in Rust; do not assume they work today.