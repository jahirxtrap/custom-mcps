use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use compat::{PyText, clip, read_text, relative_posix, rglob, splitlines};
use serde_json::{Map, Value, json};

use crate::scan::{LOADERS, present_loaders};

const HIT_LIMIT: usize = 200;
const TEXT_LIMIT: usize = 160;
const SYNC_NOTE: &str = "Same path, different content across loaders. Entrypoints differ by design; focus on files \
you expect to be identical, or compare against a previous run.";

fn java_sources(base: &Path, loader: &str) -> PathBuf {
    base.join(loader).join("src").join("main").join("java")
}

fn java_contents(source: &Path) -> Result<HashMap<String, Vec<u8>>, String> {
    if !source.is_dir() {
        return Ok(HashMap::new());
    }
    rglob(source, ".java")
        .into_iter()
        .map(|file| {
            let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
            Ok((relative_posix(&file, source), bytes))
        })
        .collect()
}

pub fn loader_sync(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let present = present_loaders(base);
    let mut trees = Vec::new();
    for loader in &present {
        trees.push((*loader, java_contents(&java_sources(base, loader))?));
    }
    let all_files: BTreeSet<&String> = trees.iter().flat_map(|(_, tree)| tree.keys()).collect();
    let mut differing = Vec::new();
    let mut partial = Map::new();
    for file in &all_files {
        let owners: Vec<(&str, &Vec<u8>)> = trees
            .iter()
            .filter_map(|(loader, tree)| tree.get(*file).map(|bytes| (*loader, bytes)))
            .collect();
        if owners.len() < 2 {
            continue;
        }
        if owners.iter().any(|(_, bytes)| *bytes != owners[0].1) {
            differing.push(file.to_string());
        }
        if owners.len() < present.len() {
            let names: Vec<&str> = owners.iter().map(|(loader, _)| *loader).collect();
            partial.insert(file.to_string(), json!(names));
        }
    }
    let differing_count = differing.len();
    Ok(json!({
        "loaders": present,
        "differing": differing,
        "differing_count": differing_count,
        "partial": partial,
        "file_count": all_files.len(),
        "note": SYNC_NOTE,
    }))
}

pub fn find_symbol(path: &str, symbol: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let mut hits = Vec::new();
    for loader in LOADERS {
        let source = java_sources(base, loader);
        if !source.is_dir() {
            continue;
        }
        for file in rglob(&source, ".java") {
            let text = read_text(&file)?;
            for (index, line) in splitlines(&text).into_iter().enumerate() {
                if line.contains(symbol) {
                    hits.push(json!({
                        "loader": loader,
                        "file": relative_posix(&file, base),
                        "line": index + 1,
                        "text": clip(line.py_strip(), TEXT_LIMIT),
                    }));
                }
            }
        }
    }
    let count = hits.len();
    hits.truncate(HIT_LIMIT);
    Ok(json!({"symbol": symbol, "count": count, "hits": hits}))
}
