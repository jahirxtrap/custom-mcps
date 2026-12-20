use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

pub fn stem(path: &Path) -> String {
    let name = compat::file_name(path);
    let suffix = compat::suffix(&name).len();
    name[..name.len() - suffix].to_string()
}

pub fn suffix(path: &Path) -> String {
    compat::suffix(&compat::file_name(path)).to_string()
}

pub fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter(|part| !matches!(part, Component::CurDir))
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect()
}

pub fn path_key(path: &Path) -> Vec<String> {
    parts(path).iter().map(|part| compat::order_key(part)).collect()
}

pub fn rglob_files(base: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if base.is_dir() {
        walk(base, &mut found);
    }
    found
}

fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(listing) = fs::read_dir(folder) else { return };
    let children: Vec<fs::DirEntry> = listing.filter_map(Result::ok).collect();
    for entry in &children {
        if entry.path().is_file() {
            found.push(entry.path());
        }
    }
    for entry in &children {
        let linked = entry.file_type().is_ok_and(|kind| kind.is_symlink());
        if !linked && entry.path().is_dir() {
            walk(&entry.path(), found);
        }
    }
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|float| float != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn number_text(number: &serde_json::Number) -> String {
    let text = number.to_string();
    if text.contains(['.', 'e', 'E']) {
        return compat::python_float(text.parse().unwrap_or(f64::NAN));
    }
    let digits = text.trim_start_matches('-');
    if digits.chars().all(|ch| ch == '0') {
        "0".into()
    } else {
        text
    }
}

fn repr_text(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if ch == quote => {
                out.push('\\');
                out.push(ch);
            }
            _ if (ch as u32) < 0x20 || ('\u{7f}'..='\u{a0}').contains(&ch) => {
                out.push_str(&format!("\\x{:02x}", ch as u32));
            }
            _ => out.push(ch),
        }
    }
    out.push(quote);
    out
}

pub fn py_repr(value: &Value) -> String {
    match value {
        Value::String(text) => repr_text(text),
        Value::Array(items) => format!("[{}]", items.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!("{}: {}", repr_text(key), py_repr(item)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => py_str(value),
    }
}

pub fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(flag) => if *flag { "True" } else { "False" }.into(),
        Value::Number(number) => number_text(number),
        Value::String(text) => text.clone(),
        _ => py_repr(value),
    }
}
