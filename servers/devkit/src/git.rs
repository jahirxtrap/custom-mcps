use std::cmp::Reverse;
use std::path::Path;
use std::sync::LazyLock;

use compat::{PyText, file_name, round_to, splitlines};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use sources::git;
use unicode_normalization::UnicodeNormalization;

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

pub fn keeps(path: &Path) -> bool {
    let folder = path.parent().unwrap_or(Path::new("."));
    let name = format!("./{}", file_name(path));
    let answer = git(folder, &["check-ignore", "--quiet", "--", &name]).map(|output| output.status.code());
    match answer {
        Ok(Some(IGNORED)) => false,
        Ok(Some(NOT_IGNORED)) => true,
        _ => folder.ancestors().any(|dir| dir.join(".git").exists()),
    }
}

fn run(folder: &str, args: &[&str]) -> Result<String, String> {
    let output = git(Path::new(folder), args).map_err(|error| format!("git: {error}"))?;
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

fn folded(path: &str) -> String {
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    };
    path.nfd().flat_map(char::to_uppercase).collect()
}

fn holds(folder: &str, path: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn tracked(root: &Path, path: &Path) -> bool {
    let listed = git(root, &["ls-files", "-z"])
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    let (Some(listed), Some(wanted)) = (listed, path.to_str().map(folded)) else {
        return true;
    };
    listed
        .split_terminator('\0')
        .map(folded)
        .any(|kept| holds(&kept, &wanted) || holds(&wanted, &kept))
}

pub fn recent_subjects(path: &str, count: i64) -> Result<Vec<String>, String> {
    let output = git(
        Path::new(folder(path)),
        &["log", &format!("-{count}"), "--pretty=format:%s"],
    )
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

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::{env, fs};

    use super::*;

    const BLOB: &str = "100644,e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
    const SUBMODULE: &str = "160000,4b825dc642cb6eb9a060e54bf8d69288fbee4904";

    #[test]
    fn what_git_keeps_is_found_however_its_path_is_spelled() {
        let root = env::temp_dir().join(format!("tracked-{}", compat::uuid_hex()));
        fs::create_dir_all(&root).expect("folder");
        let run = |args: &[&str]| assert!(git(&root, args).expect("git").status.success(), "{args:?}");
        run(&["init", "-q"]);
        let keep = |kind: &str, name: &str| {
            run(&["update-index", "--add", "--cacheinfo", &format!("{kind},{name}")]);
        };
        keep(BLOB, "envs/tool/pyvenv.cfg");
        keep(BLOB, "caf\u{e9}/pyvenv.cfg");
        keep(SUBMODULE, "modules/x");
        let kept = |name: &str| tracked(&root, Path::new(name));
        for name in [
            "envs/tool",
            "ENVS/Tool",
            "envs/tool/pyvenv.cfg",
            "cafe\u{301}",
            "modules/x/.venv",
        ] {
            assert!(kept(name), "{name}");
        }
        for name in [".venv", "envs/too", "envs/tool2", "modules/y/.venv"] {
            assert!(!kept(name), "{name}");
        }
        assert!(tracked(&root.join("missing"), Path::new(".venv")));
        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;

            keep(BLOB, "odd\\env/pyvenv.cfg");
            assert!(kept("odd\\env") && !kept("odd/env"));
            assert!(tracked(&root, Path::new(OsStr::from_bytes(b"env\xff"))));
        }
        let mut raw = Command::new("git")
            .args(["update-index", "--index-info"])
            .current_dir(&root)
            .stdin(Stdio::piped())
            .spawn()
            .expect("git");
        let entry = [BLOB.replace(',', " ").as_bytes(), b"\tni\xf1o/pyvenv.cfg\n"].concat();
        raw.stdin.take().expect("stdin").write_all(&entry).expect("entry");
        assert!(raw.wait().expect("git").success() && kept("ni\u{f1}o"));
        fs::remove_dir_all(&root).ok();
    }
}
