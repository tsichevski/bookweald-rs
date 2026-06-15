use ahash::{HashMap, HashMapExt};
use anyhow::{Context, Result};
use std::fs;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Appends `basename(path)|comment` to the blacklist file (OCaml `Blacklist.append`).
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
    writeln!(ch, "{basename}|{comment}")?;
    Ok(())
}

pub fn load(file: &Path) -> Result<HashMap<String, String>> {
    let mut table: HashMap<String, String> = HashMap::with_capacity(512);
    if file.exists() {
        let input_file = File::open(file)?;
        let mut reader = BufReader::new(input_file);

        let mut line = String::new();

        while reader.read_line(&mut line)? != 0 {
            if line.starts_with('#') {
                line.clear();
                continue;
            }

            let chunks: Vec<&str> = line.split('|').collect();
            match &chunks[..] {
                [file, msg, ..] => {
                    table.insert(file.to_string(), msg.to_string());
                }
                _ => anyhow::bail!("Invalid blacklist line: {}", line),
            }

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

/// Returns a predicate testing whether a path's basename is listed in the blacklist file.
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