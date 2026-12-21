use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};

use compat::{PyText, file_name, read_text, splitlines, suffix};
use serde_json::{Map, Value, json};

use crate::comments::{families, review_text};
use crate::git;
use crate::guide::digest;

const SHOWN: usize = 10;
const HEAD: usize = 48;
const TAIL: usize = 24;
const EDIT_TOOLS: [&str; 3] = ["Edit", "Write", "MultiEdit"];
const SCRATCH_FOLDERS: [&str; 2] = ["tmp", "temp"];

pub fn print_digest() {
    println!("{}", digest());
}

fn scratch(path: &Path) -> bool {
    let named = path.parent().is_some_and(|folder| {
        folder.components().any(|part| {
            let name = part.as_os_str().to_string_lossy().to_lowercase();
            SCRATCH_FOLDERS.contains(&name.trim_start_matches('.'))
        })
    });
    named
        || fs::canonicalize(path)
            .is_ok_and(|real| fs::canonicalize(env::temp_dir()).is_ok_and(|temp| real.starts_with(temp)))
}

fn disposable(path: &Path) -> bool {
    scratch(path) && !git::keeps(path)
}

fn line_set(text: &str) -> HashSet<String> {
    splitlines(text)
        .into_iter()
        .map(PyText::py_strip)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

fn committed(path: &Path) -> HashSet<String> {
    let folder = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let shown = Command::new("git")
        .args(["--no-pager", "show", &format!("HEAD:./{}", file_name(path))])
        .current_dir(folder)
        .stdin(Stdio::null())
        .output();
    match shown {
        Ok(output) if output.status.success() => line_set(
            &String::from_utf8_lossy(&output.stdout)
                .replace("\r\n", "\n")
                .replace('\r', "\n"),
        ),
        _ => HashSet::new(),
    }
}

fn text_of(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_string()
}

fn changed(tool: &str, input: &Map<String, Value>) -> (String, String) {
    match tool {
        "Write" => (String::new(), text_of(input.get("content"))),
        "MultiEdit" => {
            let edits: Vec<&Value> = input
                .get("edits")
                .and_then(Value::as_array)
                .map(|list| list.iter().collect())
                .unwrap_or_default();
            let join = |field: &str| {
                edits
                    .iter()
                    .map(|edit| text_of(edit.get(field)))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (join("old_string"), join("new_string"))
        }
        _ => (text_of(input.get("old_string")), text_of(input.get("new_string"))),
    }
}

fn span(finding: &Map<String, Value>) -> usize {
    if finding["kind"] == "comment" {
        finding.get("lines").and_then(Value::as_u64).unwrap_or(1) as usize
    } else {
        1
    }
}

fn start(finding: &Map<String, Value>) -> usize {
    finding["line"].as_u64().unwrap_or(1) as usize - 1
}

fn covered<'a>(lines: &'a [&'a str], finding: &Map<String, Value>) -> &'a [&'a str] {
    let first = start(finding).min(lines.len());
    &lines[first..(first + span(finding)).min(lines.len())]
}

fn introduced(lines: &[&str], finding: &Map<String, Value>, fresh: &HashSet<String>) -> bool {
    covered(lines, finding)
        .iter()
        .any(|line| fresh.contains(line.py_strip()))
}

fn excerpt(lines: &[&str], finding: &Map<String, Value>) -> String {
    let block: Vec<char> = covered(lines, finding)
        .iter()
        .map(|line| line.py_strip())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    if block.len() <= HEAD + TAIL {
        return block.iter().collect();
    }
    let head_chars: String = block[..HEAD].iter().collect();
    let head = if block[HEAD] == ' ' {
        head_chars
    } else {
        head_chars
            .rsplit_once(' ')
            .map(|(before, _)| before.to_string())
            .unwrap_or(head_chars)
    };
    let tail_chars: String = block[block.len() - TAIL..].iter().collect();
    let tail = if block[block.len() - TAIL - 1] == ' ' {
        tail_chars
    } else {
        tail_chars
            .split_once(' ')
            .map(|(_, after)| after.to_string())
            .unwrap_or(tail_chars)
    };
    format!("{} … {}", head.trim_end(), tail.py_lstrip())
}

fn place(finding: &Map<String, Value>) -> String {
    let first = start(finding) + 1;
    let lines = span(finding);
    if lines > 1 {
        format!("lines {first}-{}", first + lines - 1)
    } else {
        format!("line {first}")
    }
}

fn label(finding: &Map<String, Value>) -> String {
    let field = |name: &str| finding.get(name).cloned().unwrap_or(Value::Null);
    match finding["kind"].as_str().unwrap_or_default() {
        "comment" => "comment".into(),
        "doc_lines" => format!("docstring of {} lines", field("lines")),
        "doc_long" => format!("docstring of {} characters", field("chars")),
        "doc_repeats_name" => match finding
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
        {
            Some(name) => format!("docstring that only repeats the name ({name})"),
            None => "docstring that only repeats the name".into(),
        },
        _ => "docstring carrying rationale".into(),
    }
}

fn message(path: &Path, lines: &[&str], findings: &[Map<String, Value>]) -> String {
    let mut out = vec![format!(
        "devkit: the edit to {} adds what the conventions forbid:",
        file_name(path)
    )];
    for finding in findings.iter().take(SHOWN) {
        out.push(format!(
            "- {}, {}: {}",
            place(finding),
            label(finding),
            excerpt(lines, finding)
        ));
    }
    if findings.len() > SHOWN {
        out.push(format!("- and {} more", findings.len() - SHOWN));
    }
    out.push(
        "Remove them: no comments, and a docstring is one descriptive line under 100 characters, only when needed."
            .into(),
    );
    out.join("\n")
}

fn review(event: &Value) -> Option<String> {
    let tool = event.get("tool_name").and_then(Value::as_str).unwrap_or_default();
    let empty = Map::new();
    let input = event.get("tool_input").and_then(Value::as_object).unwrap_or(&empty);
    let path_text = match input.get("file_path") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    let path = Path::new(&path_text);
    let extension = suffix(&file_name(path)).to_string();
    if !EDIT_TOOLS.contains(&tool) || families(&extension).is_empty() || !path.is_file() || disposable(path) {
        return None;
    }
    let (old, new) = changed(tool, input);
    let removed: HashSet<String> = line_set(&old).union(&committed(path)).cloned().collect();
    let fresh: HashSet<String> = line_set(&new).difference(&removed).cloned().collect();
    if fresh.is_empty() {
        return None;
    }
    let text = read_text(path).ok()?;
    let lines = splitlines(&text);
    let findings: Vec<Map<String, Value>> = review_text(&text, &extension)
        .ok()?
        .into_iter()
        .filter(|finding| introduced(&lines, finding, &fresh))
        .collect();
    if findings.is_empty() {
        return None;
    }
    Some(json!({"decision": "block", "reason": message(path, &lines, &findings)}).to_string())
}

pub fn comments_hook() {
    let mut input = String::new();
    if io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    let Ok(event) = serde_json::from_str::<Value>(&input) else {
        return;
    };
    if let Some(answer) = review(&event) {
        println!("{answer}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_folders_are_known_by_their_whole_name() {
        for path in [
            "/tmp/assess/manual.py",
            "/private/tmp/x.py",
            "/home/me/.tmp/x.py",
            "C:/Users/me/AppData/Local/Temp/x.py",
        ] {
            assert!(scratch(Path::new(path)), "{path}");
        }
        for path in [
            "/home/me/app/template/x.py",
            "/home/me/app/tmp.py",
            "/home/me/tmpfiles/x.py",
        ] {
            assert!(!scratch(Path::new(path)), "{path}");
        }
    }
}
