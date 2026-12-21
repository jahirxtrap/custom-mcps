use std::cmp::Reverse;
use std::io;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;

use compat::{PyText, file_name, round_to, splitlines};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

const RECENT: usize = 10;
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const NEW_FILE: (usize, usize) = (1, usize::MAX);
const IGNORED: i32 = 0;
const NOT_IGNORED: i32 = 1;

static CONVENTIONAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(feat|fix|chore|refactor|docs|test|perf|build|ci|style|revert)(\([^)]+\))?!?:").expect("pattern")
});
static HUNK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@").expect("pattern"));

pub type Changes = IndexMap<String, Vec<(usize, usize)>>;

fn folder(path: &str) -> &str {
    if path.is_empty() { "." } else { path }
}

fn call(folder: &Path, args: &[&str]) -> io::Result<Output> {
    Command::new("git")
        .args([
            "--no-pager",
            "-c",
            "core.quotepath=off",
            "-c",
            "safe.bareRepository=explicit",
            "-C",
        ])
        .arg(folder)
        .args(args)
        .stdin(Stdio::null())
        .output()
}

pub fn keeps(path: &Path) -> bool {
    let folder = path.parent().unwrap_or(Path::new("."));
    let name = format!("./{}", file_name(path));
    let answer = call(folder, &["check-ignore", "--quiet", "--", &name]).map(|output| output.status.code());
    match answer {
        Ok(Some(IGNORED)) => false,
        Ok(Some(NOT_IGNORED)) => true,
        _ => folder.ancestors().any(|dir| dir.join(".git").exists()),
    }
}

fn run(folder: &str, args: &[&str]) -> Result<String, String> {
    let output = call(Path::new(folder), args).map_err(|error| format!("git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).py_strip()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"))
}

pub fn toplevel(path: &str) -> Result<String, String> {
    run(folder(path), &["rev-parse", "--show-toplevel"]).map(|text| text.py_strip().to_string())
}

fn hunk(line: &str) -> Option<(usize, usize)> {
    let found = HUNK.captures(line).ok().flatten()?;
    let start: usize = found.get(1)?.as_str().parse().ok()?;
    let count: usize = found.get(2).map_or(Some(1), |count| count.as_str().parse().ok())?;
    (count > 0).then(|| (start, start + count - 1))
}

fn revision(root: &str, wanted: &str) -> Result<String, String> {
    if wanted.starts_with('-') {
        return Err(format!("base must be a branch, tag or commit, not '{wanted}'"));
    }
    let commit = format!("{wanted}^{{commit}}");
    run(root, &["rev-parse", "--verify", "--quiet", "--end-of-options", &commit])
        .map(|sha| sha.py_strip().to_string())
        .map_err(|_| format!("bad revision '{wanted}': no such branch, tag or commit"))
}

pub fn changes(root: &str, base: &str) -> Result<(String, Changes), String> {
    let (against, resolved) = if !base.is_empty() {
        (base.to_string(), revision(root, base)?)
    } else if let Ok(head) = revision(root, "HEAD") {
        ("HEAD".to_string(), head)
    } else {
        (EMPTY_TREE.to_string(), EMPTY_TREE.to_string())
    };
    let diff = run(
        root,
        &[
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--end-of-options",
            &resolved,
            "--",
        ],
    )?;
    let mut changed = Changes::new();
    let mut current: Option<String> = None;
    for line in diff.lines() {
        if let Some(target) = line.strip_prefix("+++ ") {
            current = target.strip_prefix("b/").map(String::from);
        } else if let (Some(file), Some(range)) = (&current, hunk(line)) {
            changed.entry(file.clone()).or_default().push(range);
        }
    }
    for file in run(root, &["ls-files", "--others", "--exclude-standard"])?.lines() {
        if !file.is_empty() {
            changed.insert(file.to_string(), vec![NEW_FILE]);
        }
    }
    Ok((against, changed))
}

pub fn tracked(root: &str, path: &str) -> bool {
    let wanted = format!(":(top,icase,literal){path}");
    run(root, &["ls-files", "--cached", "--", &wanted]).map_or(true, |listed| !listed.py_strip().is_empty())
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
