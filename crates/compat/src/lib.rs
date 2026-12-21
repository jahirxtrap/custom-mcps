use std::env;
use std::fs;
use std::hash::{BuildHasher, RandomState};
use std::io::Read;
use std::path::{self, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Map, Value};

const LINE_BREAKS: [char; 9] = [
    '\n', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
];

pub fn failed(error: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(error)])
}

pub fn reply(result: Result<Value, String>) -> CallToolResult {
    result.map_or_else(failed, |report| {
        CallToolResult::success(vec![ContentBlock::text(report.to_string())])
    })
}

pub fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(index) if index > 0 && index < name.len() - 1 => &name[index..],
        _ => "",
    }
}

pub fn stem(name: &str) -> &str {
    &name[..name.len() - suffix(name).len()]
}

pub fn path_text(path: &Path) -> String {
    py_path(&path.to_string_lossy())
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
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if ch != '\r' && !LINE_BREAKS.contains(&ch) {
            continue;
        }
        lines.push(&text[start..index]);
        start = index + ch.len_utf8();
        if ch == '\r' && chars.next_if(|(_, next)| *next == '\n').is_some() {
            start += 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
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

pub fn is_py_space(ch: char) -> bool {
    ch.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&ch)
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
        return python_float(text.parse().unwrap_or(f64::NAN));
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

pub fn which(name: &str) -> Option<PathBuf> {
    let extensions: Vec<String> = if cfg!(windows) && Path::new(name).extension().is_none() {
        env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    let folders = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    folders.iter().filter(|folder| folder.is_absolute()).find_map(|folder| {
        extensions
            .iter()
            .map(|ext| folder.join(format!("{name}{ext}")))
            .find(|candidate| candidate.is_file())
    })
}

const POLL: Duration = Duration::from_millis(50);

pub fn run_with_timeout(mut command: Command, timeout: Duration) -> Result<Output, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let mut stderr = child.stderr.take().ok_or("no stderr")?;
    let out = thread::spawn(move || {
        let mut buffer = Vec::new();
        stdout.read_to_end(&mut buffer).ok();
        buffer
    });
    let err = thread::spawn(move || {
        let mut buffer = Vec::new();
        stderr.read_to_end(&mut buffer).ok();
        buffer
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() >= timeout {
            child.kill().ok();
            child.wait().ok();
            return Err(format!("timed out after {} seconds", timeout.as_secs()));
        }
        thread::sleep(POLL);
    };
    Ok(Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

pub fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub fn no_attribute(value: &Value, attribute: &str) -> String {
    format!("'{}' object has no attribute '{attribute}'", type_name(value))
}

pub fn as_dict(value: &Value) -> Result<&Map<String, Value>, String> {
    value.as_object().ok_or_else(|| no_attribute(value, "get"))
}

pub fn json_dict(raw: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str(raw).map_err(|error| error.to_string())? {
        Value::Object(map) => Ok(map),
        other => Err(no_attribute(&other, "get")),
    }
}

pub fn py_items(value: &Value) -> Result<Vec<Value>, String> {
    match value {
        Value::Array(items) => Ok(items.clone()),
        Value::String(text) => Ok(text.chars().map(|ch| Value::String(ch.to_string())).collect()),
        Value::Object(map) => Ok(map.keys().map(|key| Value::String(key.clone())).collect()),
        other => Err(format!("'{}' object is not iterable", type_name(other))),
    }
}

fn absolute(target: &Path) -> Result<PathBuf, String> {
    path::absolute(target).map_err(|error| format!("{}: {error}", path_text(target)))
}

fn created(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", path_text(folder)))
}

pub fn scratch(prefix: &str, suffix: &str, out_dir: &str) -> Result<PathBuf, String> {
    let base = if out_dir.is_empty() {
        env::temp_dir()
    } else {
        PathBuf::from(out_dir)
    };
    created(&base)?;
    absolute(&base.join(format!("{prefix}_{}.{suffix}", &uuid_hex()[..8])))
}

pub fn out_or_scratch(data: &Map<String, Value>, prefix: &str, suffix: &str, out_dir: &str) -> Result<PathBuf, String> {
    let out = match data.get("out").filter(|out| truthy(out)) {
        Some(Value::String(out)) => PathBuf::from(out),
        Some(other) => {
            return Err(format!(
                "expected str, bytes or os.PathLike object, not {}",
                type_name(other)
            ));
        }
        None => return scratch(prefix, suffix, out_dir),
    };
    let placed = if out.is_relative() && !out_dir.is_empty() {
        Path::new(out_dir).join(out)
    } else {
        out
    };
    let placed = absolute(&placed)?;
    if let Some(parent) = placed.parent() {
        created(parent)?;
    }
    Ok(placed)
}

pub fn py_int(value: &Value) -> Result<i64, String> {
    match value {
        Value::Bool(flag) => Ok(i64::from(*flag)),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => Ok(whole),
            None => {
                let float = number.as_f64().unwrap_or(f64::NAN);
                if float.is_finite() {
                    Ok(float.trunc() as i64)
                } else {
                    Err(format!("cannot convert float {} to integer", python_float(float)))
                }
            }
        },
        Value::String(text) => {
            let stripped = py_strip(text);
            let digits = stripped.strip_prefix(['+', '-']).unwrap_or(stripped);
            let valid = !digits.is_empty()
                && !digits.starts_with('_')
                && !digits.ends_with('_')
                && !digits.contains("__")
                && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_');
            let invalid = || format!("invalid literal for int() with base 10: {}", py_repr(value));
            if !valid {
                return Err(invalid());
            }
            stripped.replace('_', "").parse::<i64>().map_err(|_| invalid())
        }
        other => Err(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            type_name(other)
        )),
    }
}

pub fn py_float(value: &Value) -> Result<f64, String> {
    match value {
        Value::String(text) => {
            let stripped = py_strip(text);
            let plain = stripped.replace('_', "");
            let valid = !stripped.starts_with('_') && !stripped.ends_with('_') && !stripped.contains("__");
            plain
                .parse::<f64>()
                .ok()
                .filter(|_| valid && !plain.is_empty())
                .ok_or_else(|| format!("could not convert string to float: {}", py_repr(value)))
        }
        Value::Null | Value::Array(_) | Value::Object(_) => Err(format!(
            "float() argument must be a string or a real number, not '{}'",
            type_name(value)
        )),
        other => py_number(other),
    }
}

pub fn py_number(value: &Value) -> Result<f64, String> {
    match value {
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        Value::Number(number) => Ok(number.as_f64().unwrap_or(f64::NAN)),
        other => Err(format!("unsupported operand type: '{}'", type_name(other))),
    }
}

pub fn py_split(text: &str) -> Vec<&str> {
    text.split(is_py_space).filter(|part| !part.is_empty()).collect()
}

pub fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

pub fn uuid_hex() -> String {
    let state = RandomState::new();
    format!("{:016x}{:016x}", state.hash_one(0u8), state.hash_one(1u8))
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
        assert_eq!(splitlines("a\r\nb\rc\r"), ["a", "b", "c"]);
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
