use std::cmp::Reverse;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use compat::{PyText, round_to, splitlines};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

const RECENT: usize = 10;

static CONVENTIONAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(feat|fix|chore|refactor|docs|test|perf|build|ci|style|revert)(\([^)]+\))?!?:").expect("pattern")
});

fn folder(path: &str) -> &str {
    if path.is_empty() { "." } else { path }
}

pub fn recent_subjects(path: &str, count: i64) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .args([
            "--no-pager",
            "-C",
            folder(path),
            "log",
            &format!("-{count}"),
            "--pretty=format:%s",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("git: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    Ok(splitlines(&text)
        .into_iter()
        .filter(|line| !line.py_strip().is_empty())
        .map(String::from)
        .collect())
}

fn prefix(subject: &str) -> Option<String> {
    CONVENTIONAL
        .captures(subject)
        .ok()
        .flatten()
        .and_then(|found| found.get(1))
        .map(|kind| kind.as_str().to_string())
}

fn lowercase_start(subject: &str) -> bool {
    subject
        .chars()
        .next()
        .is_none_or(|first| !first.is_alphabetic() || first.is_lowercase())
}

pub fn commit_style(path: &str, count: i64) -> Result<Value, String> {
    let subjects = recent_subjects(path, count)?;
    if subjects.is_empty() {
        return Ok(json!({"error": "no commits found (is this a git repo?)", "path": folder(path)}));
    }
    let mut prefixes: IndexMap<String, i64> = IndexMap::new();
    for kind in subjects.iter().filter_map(|subject| prefix(subject)) {
        *prefixes.entry(kind).or_insert(0) += 1;
    }
    let conventional: i64 = prefixes.values().sum();
    let mut ranked: Vec<(String, i64)> = prefixes.into_iter().collect();
    ranked.sort_by_key(|(_, total)| Reverse(*total));
    let mut ordered = Map::new();
    for (kind, total) in ranked {
        ordered.insert(kind, json!(total));
    }
    let sampled = subjects.len();
    let total_length: usize = subjects.iter().map(|subject| subject.chars().count()).sum();
    let lowercase = subjects.iter().filter(|subject| lowercase_start(subject)).count();
    Ok(json!({
        "path": folder(path),
        "sampled": sampled,
        "conventional_percent": round_to((100 * conventional) as f64 / sampled as f64, 1),
        "prefixes": ordered,
        "avg_subject_length": round_to(total_length as f64 / sampled as f64, 1),
        "lowercase_percent": round_to((100 * lowercase) as f64 / sampled as f64, 1),
        "recent": subjects.iter().take(RECENT).collect::<Vec<_>>(),
    }))
}
