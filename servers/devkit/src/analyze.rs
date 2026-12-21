use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use compat::{PyText, clip, file_name, py_join, py_path, read_text, relative_native, rglob, splitlines, suffix};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

pub const SUMMARY_LIMIT: usize = 25;
pub const DETAIL_LIMIT: usize = 100;
pub const SKIP_DIRS: [&str; 37] = [
    ".angular",
    ".cache",
    ".cxx",
    ".dart_tool",
    ".eggs",
    ".expo",
    ".git",
    ".gradle",
    ".idea",
    ".kotlin",
    ".mypy_cache",
    ".next",
    ".nox",
    ".nuxt",
    ".parcel-cache",
    ".pnpm-store",
    ".pytest_cache",
    ".ruff_cache",
    ".serena",
    ".svelte-check",
    ".svelte-kit",
    ".tox",
    ".turbo",
    ".venv",
    ".yarn",
    "__pycache__",
    "build",
    "coverage",
    "dist",
    "generated",
    "node_modules",
    "out",
    "site-packages",
    "target",
    "third_party",
    "vendor",
    "venv",
];
const VENDORED_PATHS: [&str; 3] = ["components/ui/", "components/rnr/", "src/generated/"];
const CODE_EXT: [&str; 19] = [
    ".java", ".kt", ".kts", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".svelte", ".vue", ".gd", ".py", ".rs",
    ".go", ".cs", ".dart", ".swift", ".scala",
];
const STYLE_EXT: [&str; 7] = [".css", ".scss", ".sass", ".less", ".html", ".svelte", ".vue"];
const HASH_COMMENT_EXT: [&str; 7] = [".py", ".gd", ".sh", ".rb", ".yml", ".yaml", ".toml"];
const SCRIPT_IMPORT_EXT: [&str; 8] = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".svelte", ".vue"];
const NOT_BEFORE_COLOR: [char; 6] = ['.', '&', '$', '@', '_', '/'];
const MEMBER_MODIFIERS: [&str; 6] = ["static", "readonly", "accessor", "get", "set", "async"];
const RUST_TESTS: &str = "#[cfg(test)]";
const DEFAULT_ALLOW: [&str; 7] = [
    "themes.",
    "theme.",
    "palette.",
    "accents.",
    "colors.",
    "tokens.",
    "tailwind.config",
];
const TOKEN_DIRS: [&str; 4] = ["theme", "themes", "tokens", "palette"];
const HARDCODED_LIMIT: usize = 300;
const ARBITRARY_LIMIT: usize = 100;
const LINE_LIMIT: usize = 120;
const SCALE_LIMIT: usize = 40;
const DUPLICATION_SUMMARY: usize = 10;
const DUPLICATION_DETAIL: usize = 50;
const OCCURRENCES: usize = 5;
const SAMPLE: usize = 120;
const STORED_SAMPLE: usize = 200;
const SCALE_SKIP: [&str; 7] = ["dimens", "spacing", "type.", "typography", "theme", "tokens", "palette"];
const TAILWIND_NOT_SCALE: [&str; 6] = ["auto", "full", "px", "min", "max", "fit"];
const IMPLICIT_KOTLIN: [&str; 29] = [
    "getValue",
    "setValue",
    "provideDelegate",
    "plus",
    "minus",
    "times",
    "div",
    "rem",
    "plusAssign",
    "minusAssign",
    "timesAssign",
    "divAssign",
    "remAssign",
    "inc",
    "dec",
    "unaryPlus",
    "unaryMinus",
    "not",
    "rangeTo",
    "rangeUntil",
    "contains",
    "invoke",
    "iterator",
    "compareTo",
    "component1",
    "component2",
    "component3",
    "component4",
    "component5",
];

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

static COLOR_LITERAL: LazyLock<Regex> = LazyLock::new(|| pattern(r"Color\(\s*0x[0-9a-fA-F]{6,8}"));
static ARGB: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b0x[0-9a-fA-F]{8}\b"));
static COLOR_CONTEXT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)colou?r|tint|argb|rgba?\b|fill|stroke|background|paint|shade"));
static HEX: LazyLock<Regex> = LazyLock::new(|| pattern(r"#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b"));
static EXERCISE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)(?:^|[\\/_.-])(?:tests?|specs?|fixtures?|seeds?|seeder|seeding|smoke|mocks?|stubs?|e2e)(?:$|[\\/_.-])",
    )
});
static LINK_BEFORE: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?:\b(?:href|to)\s*=\s*["'{]?|url\(\s*["']?)\z"#));
static CUSTOM_PROPERTY: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A\s*--[\w-]+\s*:"));
static SIZE: LazyLock<Regex> = LazyLock::new(|| pattern(r#"["'\[]\s*\d+(?:\.\d+)?(?:px|rem)\b"#));
static TAILWIND: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:bg|text|border|ring|from|via|to|fill|stroke|divide|outline)-(?:red|blue|green|yellow|gray|grey|slate|zinc|neutral|stone|orange|amber|lime|emerald|teal|cyan|sky|indigo|violet|purple|fuchsia|pink|rose)-\d{2,3}\b",
    )
});
static DP: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(\d+(?:\.\d+)?)\.dp\b"));
static SP: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(\d+(?:\.\d+)?)\.sp\b"));
static CSS_FONT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)font-size\s*:\s*(\d+(?:\.\d+)?)(?:px|rem)"));
static TAILWIND_ARBITRARY: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b[a-z]+-\[(\d+(?:\.\d+)?)(?:px|rem)\]"));
static TAILWIND_SPACE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:gap-x|gap-y|space-x|space-y|gap|px|py|pt|pb|pl|pr|ps|pe|mx|my|mt|mb|ml|mr|ms|me|p|m)-(\d+(?:\.\d+)?|[a-z]{1,4})\b",
    )
});
static TAILWIND_TEXT: LazyLock<Regex> = LazyLock::new(|| pattern(r"\btext-(xs|sm|base|lg|xl|[2-9]xl)\b"));
static FQN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:[a-z][A-Za-z0-9_]*\.){2,}[A-Z][A-Za-z0-9_]*"));
static IMPORT_JAVA: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A\s*import\s+(?:static\s+)?([\w.]+)\s*;"));
static IMPORT_KOTLIN: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\A\s*import\s+([\w.]+)(?:\s+as\s+(\w+))?\s*(?=\n?\z)"));
static IMPORT_TS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A\s*import\s+(.+?)\s+from\s+"));
static IDENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"[A-Za-z_]\w*"));
static JSON_INDENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^([ \t]+)\S"));
static TYPE_PREFIX: LazyLock<Regex> = LazyLock::new(|| pattern(r"\Atype\s+"));
static BRACE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\{([^}]*)\}"));
static STAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"\*\s+as\s+(\w+)"));
static WORD_ONLY: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A\w+\z"));

pub struct Entry {
    pub path: PathBuf,
    pub full: String,
    pub rel: String,
    pub name: String,
    pub suffix: String,
}

pub fn fragments(exclude: &str) -> Vec<String> {
    let extra = exclude
        .split(',')
        .map(|item| item.py_strip().replace('\\', "/"))
        .filter(|item| !item.is_empty());
    VENDORED_PATHS
        .iter()
        .map(|item| item.to_string())
        .chain(extra)
        .collect()
}

pub fn skipped(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

pub fn vendored(full: &str, fragments: &[String]) -> bool {
    if full.split(['/', '\\']).any(skipped) {
        return true;
    }
    let posix = full.replace('\\', "/");
    fragments.iter().any(|fragment| posix.contains(fragment.as_str()))
}

fn entry(path: PathBuf, full: String, rel: String) -> Entry {
    let name = file_name(&path);
    let suffix = suffix(&name).to_string();
    Entry {
        path,
        full,
        rel,
        name,
        suffix,
    }
}

pub fn tree(path: &str) -> Vec<Entry> {
    let base = Path::new(path);
    if !base.is_dir() {
        return vec![entry(base.to_path_buf(), py_path(path), py_path(path))];
    }
    rglob(base, "")
        .into_iter()
        .map(|file| {
            let rel = relative_native(&file, base);
            let full = py_join(path, &rel);
            entry(file, full, rel)
        })
        .collect()
}

pub fn code_lines<'a>(text: &'a str, suffix: &str) -> Vec<(usize, &'a str)> {
    let hash_comments = HASH_COMMENT_EXT.contains(&suffix);
    let mut inside: Option<&str> = None;
    let mut out = Vec::new();
    for (index, line) in splitlines(text).into_iter().enumerate() {
        let stripped = line.py_strip();
        if let Some(quote) = inside {
            if stripped.contains(quote) {
                inside = None;
            }
            continue;
        }
        if (hash_comments && stripped.starts_with('#'))
            || stripped.starts_with("//")
            || stripped.starts_with('*')
            || stripped.starts_with("/*")
        {
            continue;
        }
        if stripped.starts_with("\"\"\"") || stripped.starts_with("'''") {
            let quote = if stripped.starts_with("\"\"\"") {
                "\"\"\""
            } else {
                "'''"
            };
            if stripped.matches(quote).count() < 2 {
                inside = Some(quote);
            }
            continue;
        }
        out.push((index + 1, line));
    }
    out
}

fn found(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

fn groups(regex: &Regex, text: &str) -> Vec<String> {
    regex
        .captures_iter(text)
        .filter_map(Result::ok)
        .filter_map(|captures| captures.get(1).map(|value| value.as_str().to_string()))
        .collect()
}

pub fn token_file(entry: &Entry, allow: &[String]) -> bool {
    let parent = entry.path.parent().map(file_name).unwrap_or_default().to_lowercase();
    TOKEN_DIRS.contains(&parent.as_str())
        || allow
            .iter()
            .any(|token| entry.name.to_lowercase().contains(token.as_str()))
}

fn code_file(entry: &Entry) -> bool {
    entry.path.is_file() && CODE_EXT.contains(&entry.suffix.as_str())
}

pub fn exercise(rel: &str) -> bool {
    found(&EXERCISE, rel)
}

pub fn color_file(suffix: &str) -> bool {
    CODE_EXT.contains(&suffix) || STYLE_EXT.contains(&suffix)
}

fn member_name(before: &str, after: &str) -> bool {
    let lead = before.py_strip();
    let declared = lead.is_empty() || MEMBER_MODIFIERS.iter().any(|word| lead.ends_with(word));
    declared && after.trim_start().starts_with(['=', ':', ';', '('])
}

fn selector(line: &str, before: &str, previous: Option<char>) -> bool {
    let trimmed = line.py_strip();
    (trimmed.ends_with('{') || trimmed.ends_with(','))
        && !before.contains(':')
        && !previous.is_some_and(|ch| ch == '"' || ch == '\'')
}

fn hex_color(line: &str, style: bool) -> bool {
    HEX.find_iter(line).filter_map(Result::ok).any(|color| {
        let (before, after) = (&line[..color.start()], &line[color.end()..]);
        let previous = before.chars().last();
        let attached = previous.is_some_and(|ch| ch.is_alphanumeric() || NOT_BEFORE_COLOR.contains(&ch));
        let reference = after.starts_with('(') || found(&LINK_BEFORE, before) || member_name(before, after);
        !(attached || reference || (style && selector(line, before, previous)))
    })
}

pub fn allowed(extra: &[String]) -> Vec<String> {
    DEFAULT_ALLOW
        .iter()
        .map(|item| item.to_string())
        .chain(extra.iter().cloned())
        .map(|item| item.to_lowercase())
        .collect()
}

pub fn hardcoded_lines(text: &str, suffix: &str) -> Vec<(usize, Vec<&'static str>, String)> {
    let style = STYLE_EXT.contains(&suffix);
    let mut out = Vec::new();
    for (number, line) in code_lines(text, suffix) {
        if suffix == ".rs" && line.py_strip() == RUST_TESTS {
            break;
        }
        let mut kinds = Vec::new();
        if found(&COLOR_LITERAL, line) || (found(&ARGB, line) && found(&COLOR_CONTEXT, line)) {
            kinds.push("color-literal");
        } else if !(style && found(&CUSTOM_PROPERTY, line)) && hex_color(line, style) {
            kinds.push("hex-color");
        }
        if found(&SIZE, line) {
            kinds.push("size");
        }
        if found(&TAILWIND, line) {
            kinds.push("raw-tailwind");
        }
        if !kinds.is_empty() {
            out.push((number, kinds, clip(line.py_strip(), LINE_LIMIT)));
        }
    }
    out
}

pub fn find_hardcoded(path: &str, allow: &[String], exclude: &str) -> Result<Value, String> {
    let allow = allowed(allow);
    let fragments = fragments(exclude);
    let mut hits = Vec::new();
    let mut scanned = 0;
    for entry in tree(path) {
        if !entry.path.is_file()
            || !color_file(&entry.suffix)
            || vendored(&entry.full, &fragments)
            || token_file(&entry, &allow)
            || exercise(&entry.rel)
        {
            continue;
        }
        scanned += 1;
        let text = read_text(&entry.path)?;
        for (number, kinds, line) in hardcoded_lines(&text, &entry.suffix) {
            hits.push(json!({"file": entry.rel, "line": number, "kinds": kinds, "text": line}));
        }
    }
    let count = hits.len();
    hits.truncate(HARDCODED_LIMIT);
    Ok(json!({
        "scanned_files": scanned,
        "hit_count": count,
        "hits": hits,
        "excluded": fragments,
        "note": "Colors (any stack) and web px/rem sizes. Compose .dp/.sp spacing is idiomatic and intentionally not \
        flagged. Skipped: comments, token files (by name or by a theme/tokens/palette parent folder) and the vendored \
        paths in `excluded` -- pass more through `exclude`.",
    }))
}

type Counter = IndexMap<String, i64>;
pub type Block = (usize, Vec<(String, usize)>, String, usize);

fn count_into(counter: &mut Counter, values: impl IntoIterator<Item = String>) {
    for value in values {
        *counter.entry(value).or_insert(0) += 1;
    }
}

fn number(value: &str) -> f64 {
    value.parse().unwrap_or(f64::NAN)
}

fn pairs(sorted: Vec<(&String, &i64)>) -> Vec<Value> {
    sorted
        .into_iter()
        .take(SCALE_LIMIT)
        .map(|(value, count)| json!([value, count]))
        .collect()
}

fn token_report(counter: &Counter, rare: i64) -> Value {
    let mut values: Vec<(&String, &i64)> = counter.iter().collect();
    values.sort_by(|left, right| right.1.cmp(left.1).then(left.0.cmp(right.0)));
    let mut outliers: Vec<&String> = counter
        .iter()
        .filter(|(_, count)| **count <= rare)
        .map(|(value, _)| value)
        .collect();
    outliers.sort();
    outliers.truncate(SCALE_LIMIT);
    json!({"distinct": counter.len(), "total": counter.values().sum::<i64>(), "values": pairs(values), "outliers": outliers})
}

fn scale_report(counter: &Counter, rare: i64, grid: i64) -> Result<Value, String> {
    let mut values: Vec<(&String, &i64)> = counter.iter().collect();
    values.sort_by(|left, right| right.1.cmp(left.1).then(number(left.0).total_cmp(&number(right.0))));
    let mut outliers: Vec<&String> = counter
        .iter()
        .filter(|(_, count)| **count <= rare)
        .map(|(value, _)| value)
        .collect();
    outliers.sort_by(|left, right| number(left).total_cmp(&number(right)));
    outliers.truncate(SCALE_LIMIT);
    let mut off_grid = Vec::new();
    for value in counter.keys() {
        let parsed = number(value);
        if parsed.fract() == 0.0 && parsed != 0.0 {
            if grid == 0 {
                return Err("integer modulo by zero".into());
            }
            if parsed % grid as f64 != 0.0 {
                off_grid.push(value);
            }
        }
    }
    off_grid.sort_by(|left, right| number(left).total_cmp(&number(right)));
    off_grid.truncate(SCALE_LIMIT);
    Ok(json!({
        "distinct": counter.len(),
        "total": counter.values().sum::<i64>(),
        "values": pairs(values),
        "outliers": outliers,
        "off_grid": off_grid,
    }))
}

pub fn find_inconsistent(path: &str, rare: i64, grid: i64, exclude: &str) -> Result<Value, String> {
    let fragments = fragments(exclude);
    let (mut spacing, mut text_size, mut utility, mut utility_text) =
        (Counter::new(), Counter::new(), Counter::new(), Counter::new());
    let mut arbitrary = Vec::new();
    let mut scanned = 0;
    for entry in tree(path) {
        if !code_file(&entry) || vendored(&entry.full, &fragments) {
            continue;
        }
        let lowered = entry.name.to_lowercase();
        if SCALE_SKIP.iter().any(|token| lowered.contains(token)) {
            continue;
        }
        scanned += 1;
        let text = read_text(&entry.path)?;
        for (number, line) in code_lines(&text, &entry.suffix) {
            count_into(&mut spacing, groups(&DP, line));
            count_into(&mut text_size, groups(&SP, line));
            count_into(&mut text_size, groups(&CSS_FONT, line));
            count_into(
                &mut utility,
                groups(&TAILWIND_SPACE, line)
                    .into_iter()
                    .filter(|value| !TAILWIND_NOT_SCALE.contains(&value.as_str())),
            );
            count_into(&mut utility_text, groups(&TAILWIND_TEXT, line));
            if found(&TAILWIND_ARBITRARY, line) {
                arbitrary.push(json!({"file": entry.rel, "line": number, "text": clip(line.py_strip(), LINE_LIMIT)}));
            }
        }
    }
    arbitrary.truncate(ARBITRARY_LIMIT);
    Ok(json!({
        "scanned_files": scanned,
        "spacing": scale_report(&spacing, rare, grid)?,
        "text_size": scale_report(&text_size, rare, grid)?,
        "utility_spacing": token_report(&utility, rare),
        "utility_text": token_report(&utility_text, rare),
        "arbitrary": arbitrary,
        "excluded": fragments,
        "note": "Scale snapshot, not errors. spacing/text_size are numeric scales (Compose, CSS) and carry the grid \
        check; utility_* are the Tailwind/NativeWind classes in use, where the tokens ARE the scale so only rare \
        one-offs matter. An arbitrary `-[Npx]` is worth routing back to a token only when a token already covers that \
        value.",
    }))
}

fn without_type(text: &str) -> String {
    TYPE_PREFIX.replace(text, "").into_owned()
}

fn ts_names(clause: &str) -> Vec<String> {
    let mut clause = without_type(clause.py_strip());
    let mut names = Vec::new();
    if let Ok(Some(brace)) = BRACE.captures(&clause) {
        let whole = brace.get(0).expect("whole match");
        for part in brace.get(1).map(|inner| inner.as_str()).unwrap_or_default().split(',') {
            let item = without_type(part.py_strip());
            let item = item.rsplit(" as ").next().unwrap_or_default().py_strip().to_string();
            if !item.is_empty() {
                names.push(item);
            }
        }
        clause = format!("{}{}", &clause[..whole.start()], &clause[whole.end()..]);
    }
    if let Ok(Some(star)) = STAR.captures(&clause) {
        names.push(star.get(1).map(|name| name.as_str().to_string()).unwrap_or_default());
        clause = clause[..star.get(0).expect("whole match").start()].to_string();
    }
    let default = clause.replace(',', " ").py_strip().to_string();
    if !default.is_empty() && found(&WORD_ONLY, &default) {
        names.push(default);
    }
    names
        .into_iter()
        .filter(|name| !name.is_empty() && name != "type")
        .collect()
}

fn last_segment(path: &str) -> String {
    path.rsplit('.').next().unwrap_or_default().to_string()
}

fn imported_names(line: &str, suffix: &str) -> Vec<String> {
    match suffix {
        ".java" => match IMPORT_JAVA.captures(line).ok().flatten().and_then(|found| found.get(1)) {
            Some(path) if !path.as_str().ends_with(".*") => vec![last_segment(path.as_str())],
            _ => Vec::new(),
        },
        ".kt" | ".kts" => match IMPORT_KOTLIN.captures(line).ok().flatten() {
            Some(found) => {
                let path = found.get(1).map(|value| value.as_str()).unwrap_or_default();
                if path.ends_with(".*") {
                    Vec::new()
                } else {
                    vec![
                        found
                            .get(2)
                            .map(|alias| alias.as_str().to_string())
                            .unwrap_or_else(|| last_segment(path)),
                    ]
                }
            }
            None => Vec::new(),
        },
        suffix if SCRIPT_IMPORT_EXT.contains(&suffix) => IMPORT_TS
            .captures(line)
            .ok()
            .flatten()
            .and_then(|found| found.get(1))
            .map(|clause| ts_names(clause.as_str()))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

pub struct FormatFindings {
    pub inline_fqn: Vec<(usize, String)>,
    pub unused: Vec<(usize, String)>,
    pub mixed_indent: bool,
}

pub fn format_lines(text: &str, suffix: &str) -> FormatFindings {
    let lines = splitlines(text);
    let mixed_indent =
        lines.iter().any(|line| line.starts_with('\t')) && lines.iter().any(|line| line.starts_with("  "));
    let mut imports: IndexMap<String, usize> = IndexMap::new();
    let mut used: HashSet<String> = HashSet::new();
    for (index, line) in lines.iter().enumerate() {
        let names = imported_names(line, suffix);
        if names.is_empty() {
            used.extend(
                IDENT
                    .find_iter(line)
                    .filter_map(Result::ok)
                    .map(|found| found.as_str().to_string()),
            );
        } else {
            for name in names {
                imports.insert(name, index + 1);
            }
        }
    }
    let kotlin = matches!(suffix, ".kt" | ".kts");
    let unused = imports
        .into_iter()
        .filter(|(name, _)| !used.contains(name) && !(kotlin && IMPLICIT_KOTLIN.contains(&name.as_str())))
        .map(|(name, line)| (line, name))
        .collect();
    let mut inline_fqn = Vec::new();
    if matches!(suffix, ".java" | ".kt" | ".kts") {
        for (number, line) in code_lines(text, suffix) {
            let stripped = line.py_strip();
            if stripped.starts_with("import ") || stripped.starts_with("package ") {
                continue;
            }
            for found in FQN.find_iter(line).filter_map(Result::ok) {
                inline_fqn.push((number, found.as_str().to_string()));
            }
        }
    }
    FormatFindings {
        inline_fqn,
        unused,
        mixed_indent,
    }
}

pub fn json_indent(text: &str) -> String {
    match JSON_INDENT.captures(text).ok().flatten().and_then(|found| found.get(1)) {
        Some(indent) if indent.as_str().contains('\t') => "tab".to_string(),
        Some(indent) => format!("{}sp", indent.as_str().chars().count()),
        None => "flat".to_string(),
    }
}

pub fn code_suffix(suffix: &str) -> bool {
    CODE_EXT.contains(&suffix)
}

pub fn find_format(path: &str, exclude: &str, detail: bool) -> Result<Value, String> {
    let limit = if detail { DETAIL_LIMIT } else { SUMMARY_LIMIT };
    let fragments = fragments(exclude);
    let (mut inline_fqn, mut unused, mut mixed_indent) = (Vec::new(), Vec::new(), Vec::new());
    let mut json_styles: Counter = Counter::new();
    let mut json_files: Vec<(String, String, bool)> = Vec::new();
    let (mut code_scanned, mut json_scanned) = (0, 0);
    for entry in tree(path) {
        if !entry.path.is_file() || vendored(&entry.full, &fragments) {
            continue;
        }
        let text = read_text(&entry.path)?;
        if code_suffix(&entry.suffix) {
            code_scanned += 1;
            let findings = format_lines(&text, &entry.suffix);
            if findings.mixed_indent {
                mixed_indent.push(entry.rel.clone());
            }
            for (line, name) in findings.unused {
                unused.push(json!({"file": entry.rel, "line": line, "name": name}));
            }
            for (line, name) in findings.inline_fqn {
                inline_fqn.push(json!({"file": entry.rel, "line": line, "match": name}));
            }
        } else if entry.suffix == ".json" {
            json_scanned += 1;
            let style = json_indent(&text);
            *json_styles.entry(style.clone()).or_insert(0) += 1;
            json_files.push((entry.rel.clone(), style, text.ends_with('\n')));
        }
    }
    let mut majority: Option<&String> = None;
    for (style, count) in json_styles.iter().filter(|(style, _)| style.as_str() != "flat") {
        if majority.is_none_or(|best| json_styles[best] < *count) {
            majority = Some(style);
        }
    }
    let outliers: Vec<Value> = json_files
        .iter()
        .filter(|(_, indent, _)| majority.is_some_and(|best| indent != "flat" && indent != best))
        .map(|(file, indent, trailing)| json!({"file": file, "indent": indent, "trailing_newline": trailing}))
        .collect();
    let mut indents = Map::new();
    for (style, count) in &json_styles {
        indents.insert(style.clone(), json!(count));
    }
    Ok(json!({
        "code_scanned": code_scanned,
        "json_scanned": json_scanned,
        "inline_fqn": inline_fqn.iter().take(limit).collect::<Vec<_>>(),
        "inline_fqn_count": inline_fqn.len(),
        "unused_imports": unused.iter().take(limit).collect::<Vec<_>>(),
        "unused_import_count": unused.len(),
        "mixed_indent": mixed_indent.iter().take(limit).collect::<Vec<_>>(),
        "mixed_indent_count": mixed_indent.len(),
        "json_style": {
            "indents": indents,
            "majority": majority,
            "outliers": outliers.iter().take(limit).collect::<Vec<_>>(),
            "outlier_count": outliers.len(),
        },
        "detail": detail,
        "note": "Heuristic. inline_fqn = a package.path.Class used inline (import it). unused_imports skips names that \
        appear anywhere else (incl. comments), so they are strong candidates. json_style flags files whose indent \
        differs from the tree majority. Vendored dirs skipped. Lists are cut at the limit; the counts are complete; \
        detail=true lists more.",
    }))
}

pub fn duplicate_blocks(path: &str, window: i64, fragments: &[String]) -> Result<Vec<Block>, String> {
    let mut seen: IndexMap<String, Vec<(String, usize)>> = IndexMap::new();
    for entry in tree(path) {
        if !code_file(&entry) || vendored(&entry.full, fragments) {
            continue;
        }
        let text = read_text(&entry.path)?;
        let stripped: Vec<&str> = splitlines(&text).into_iter().map(str::trim).collect();
        if window <= 0 || stripped.len() < window as usize {
            continue;
        }
        let size = window as usize;
        for index in 0..=stripped.len() - size {
            let block = &stripped[index..index + size];
            if block.iter().any(|line| line.is_empty()) || block.iter().all(|line| line.chars().count() < 4) {
                continue;
            }
            seen.entry(block.join("\n"))
                .or_default()
                .push((entry.rel.clone(), index + 1));
        }
    }
    let mut windows: Vec<(Vec<(String, usize)>, String)> = seen
        .into_iter()
        .filter(|(_, occurrences)| occurrences.len() > 1)
        .map(|(sample, occurrences)| (occurrences, sample))
        .collect();
    windows.sort_by(|left, right| left.0[0].cmp(&right.0[0]));
    let mut blocks: Vec<Block> = Vec::new();
    let mut open: HashMap<Vec<(String, usize)>, usize> = HashMap::new();
    for (occurrences, sample) in windows {
        let next: Vec<(String, usize)> = occurrences
            .iter()
            .map(|(file, line)| (file.clone(), line + 1))
            .collect();
        if let Some(index) = open.remove(&occurrences) {
            blocks[index].3 += 1;
            open.insert(next, index);
        } else {
            open.insert(next, blocks.len());
            let shown = clip(&sample, STORED_SAMPLE);
            blocks.push((occurrences.len(), occurrences, shown, window as usize));
        }
    }
    blocks.sort_by_key(|block| (Reverse(block.0), Reverse(block.3)));
    Ok(blocks)
}

pub fn find_duplication(path: &str, window: i64, exclude: &str, detail: bool) -> Result<Value, String> {
    let blocks = duplicate_blocks(path, window, &fragments(exclude))?;
    let mut files: IndexMap<String, i64> = IndexMap::new();
    for (_, occurrences, _, _) in &blocks {
        count_into(&mut files, occurrences.iter().map(|(file, _)| file.clone()));
    }
    let mut ranked: Vec<(&String, &i64)> = files.iter().collect();
    ranked.sort_by(|left, right| right.1.cmp(left.1));
    let mut top = Map::new();
    for (file, count) in ranked.into_iter().take(DUPLICATION_SUMMARY) {
        top.insert(file.clone(), json!(count));
    }
    let occurrence = |(file, line): &(String, usize)| json!({"file": file, "line": line});
    let shown: Vec<Value> = if detail {
        blocks
            .iter()
            .take(DUPLICATION_DETAIL)
            .map(|(count, occurrences, sample, lines)| {
                json!({
                    "count": count,
                    "lines": lines,
                    "occurrences": occurrences.iter().map(occurrence).collect::<Vec<_>>(),
                    "sample": sample,
                })
            })
            .collect()
    } else {
        blocks
            .iter()
            .take(DUPLICATION_SUMMARY)
            .map(|(count, occurrences, sample, lines)| {
                json!({
                    "count": count,
                    "lines": lines,
                    "occurrences": occurrences.iter().take(OCCURRENCES).map(occurrence).collect::<Vec<_>>(),
                    "sample": clip(sample, SAMPLE),
                })
            })
            .collect()
    };
    Ok(json!({
        "window": window,
        "duplicate_blocks": blocks.len(),
        "files": top,
        "blocks": shown,
        "detail": detail,
        "note": "Heuristic: identical normalized line windows, consecutive windows joined into one block of `lines` \
        lines. Some are legit boilerplate; treat as candidates to unify. files = blocks per file; blocks = the most \
        repeated first, then the longest, detail=true lists up to fifty with every occurrence.",
    }))
}
