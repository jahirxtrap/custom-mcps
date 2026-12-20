use std::fs;
use std::path::{Path, PathBuf};

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::Value;

const LINE_BREAKS: [char; 9] = [
    '\n', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
];

pub fn reply(result: Result<Value, String>) -> CallToolResult {
    match result {
        Ok(report) => CallToolResult::success(vec![ContentBlock::text(report.to_string())]),
        Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
    }
}

pub fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(index) if index > 0 && index < name.len() - 1 => &name[index..],
        _ => "",
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn order_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

pub fn has_suffix(name: &str, suffix: &str) -> bool {
    order_key(name).ends_with(&order_key(suffix))
}

pub fn entries(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = fs::read_dir(folder)
        .map(|listing| {
            listing
                .filter_map(Result::ok)
                .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
                .collect()
        })
        .unwrap_or_default();
    found.sort_by_key(|(name, _)| order_key(name));
    found
}

pub fn listing(folder: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    if !folder.is_dir() {
        return Err(format!("not a folder: '{}'", py_path(&folder.to_string_lossy())));
    }
    Ok(entries(folder))
}

pub fn rglob(base: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(base, suffix, &mut found);
    found
}

fn walk(folder: &Path, suffix: &str, found: &mut Vec<PathBuf>) {
    let Ok(listing) = fs::read_dir(folder) else { return };
    let children: Vec<fs::DirEntry> = listing.filter_map(Result::ok).collect();
    for entry in &children {
        if has_suffix(&entry.file_name().to_string_lossy(), suffix) {
            found.push(entry.path());
        }
    }
    for entry in &children {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            walk(&entry.path(), suffix, found);
        }
    }
}

pub fn read_text(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

pub fn splitlines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split(LINE_BREAKS).collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

pub fn relative_native(path: &Path, base: &Path) -> String {
    let separator = if cfg!(windows) { "\\" } else { "/" };
    relative_posix(path, base).replace('/', separator)
}

pub fn relative_posix(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn py_path(raw: &str) -> String {
    let separator = if cfg!(windows) { '\\' } else { '/' };
    let text = if cfg!(windows) {
        raw.replace('/', "\\")
    } else {
        raw.to_string()
    };
    let (anchor, rest) = split_anchor(&text, separator);
    let parts: Vec<&str> = rest
        .split(separator)
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let joined = parts.join(&separator.to_string());
    match (anchor.is_empty(), joined.is_empty()) {
        (true, true) => ".".into(),
        (true, false) => joined,
        (false, _) => format!("{anchor}{joined}"),
    }
}

fn split_anchor(text: &str, separator: char) -> (String, &str) {
    if cfg!(windows) {
        let bytes = text.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' {
            let rooted = bytes.get(2) == Some(&b'\\');
            let anchor = if rooted { &text[..3] } else { &text[..2] };
            return (anchor.to_string(), &text[anchor.len()..]);
        }
        if let Some(stripped) = text.strip_prefix("\\\\") {
            let mut pieces = stripped.splitn(3, '\\');
            let server = pieces.next().unwrap_or_default();
            let share = pieces.next().unwrap_or_default();
            let rest = pieces.next().unwrap_or_default();
            return (format!("\\\\{server}\\{share}\\"), rest);
        }
        if let Some(rest) = text.strip_prefix('\\') {
            return ("\\".into(), rest);
        }
        return (String::new(), text);
    }
    let leading = text.len() - text.trim_start_matches(separator).len();
    let anchor = match leading {
        0 => "",
        2 => "//",
        _ => "/",
    };
    (anchor.to_string(), &text[leading..])
}

pub fn py_join(base: &str, name: &str) -> String {
    let normalized = py_path(base);
    if normalized == "." {
        return name.to_string();
    }
    let separator = if cfg!(windows) { "\\" } else { "/" };
    if normalized.ends_with(separator) {
        format!("{normalized}{name}")
    } else {
        format!("{normalized}{separator}{name}")
    }
}

pub fn python_float(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let sign = if mantissa.starts_with('-') { "-" } else { "" };
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    if (-4..16).contains(&exponent) {
        let point = exponent + 1;
        if point <= 0 {
            return format!("{sign}0.{}{digits}", "0".repeat(point.unsigned_abs() as usize));
        }
        let point = point as usize;
        let whole = if digits.len() > point {
            &digits[..point]
        } else {
            &digits
        };
        let padding = "0".repeat(point.saturating_sub(digits.len()));
        let fraction = if digits.len() > point { &digits[point..] } else { "0" };
        return format!("{sign}{whole}{padding}.{fraction}");
    }
    let (first, rest) = digits.split_at(1);
    let fraction = if rest.is_empty() {
        String::new()
    } else {
        format!(".{rest}")
    };
    let exponent_sign = if exponent < 0 { '-' } else { '+' };
    format!("{sign}{first}{fraction}e{exponent_sign}{:02}", exponent.unsigned_abs())
}

pub fn round_to(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap_or(value)
}

pub fn py_strip(text: &str) -> &str {
    text.trim_matches(is_py_space)
}

pub fn py_lstrip(text: &str) -> &str {
    text.trim_start_matches(is_py_space)
}

pub trait PyText {
    fn py_strip(&self) -> &str;
    fn py_lstrip(&self) -> &str;
}

impl PyText for str {
    fn py_strip(&self) -> &str {
        py_strip(self)
    }

    fn py_lstrip(&self) -> &str {
        py_lstrip(self)
    }
}

fn is_py_space(ch: char) -> bool {
    ch.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&ch)
}

pub fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_print_like_python() {
        let cases = [
            (100.0, "100.0"),
            (66.7, "66.7"),
            (1e16, "1e+16"),
            (1.5e-5, "1.5e-05"),
            (0.0001, "0.0001"),
            (123456789012345.0, "123456789012345.0"),
            (-0.0, "-0.0"),
        ];
        for (value, expected) in cases {
            assert_eq!(python_float(value), expected);
        }
    }

    #[test]
    fn rounding_is_half_even_on_the_exact_value() {
        assert_eq!(round_to(0.25, 1), 0.2);
        assert_eq!(round_to(2.675, 2), 2.67);
        assert_eq!(round_to(200.0 / 3.0, 1), 66.7);
    }

    #[test]
    fn splitlines_matches_python() {
        assert_eq!(splitlines("a\nb\u{c}c\n"), ["a", "b", "c"]);
        assert_eq!(splitlines("a\n\n"), ["a", ""]);
        assert!(splitlines("").is_empty());
    }

    #[test]
    fn paths_print_like_pathlib() {
        if cfg!(windows) {
            assert_eq!(py_path("C:/DEV//x/./y/"), "C:\\DEV\\x\\y");
            assert_eq!(py_path("./x"), "x");
            assert_eq!(py_path(""), ".");
            assert_eq!(py_join(".", "Mod"), "Mod");
            assert_eq!(py_join("C:/", "Mod"), "C:\\Mod");
        } else {
            assert_eq!(py_path("//a//b/"), "//a/b");
            assert_eq!(py_path("///a"), "/a");
            assert_eq!(py_path("./x"), "x");
            assert_eq!(py_join("/", "Mod"), "/Mod");
        }
    }
}
