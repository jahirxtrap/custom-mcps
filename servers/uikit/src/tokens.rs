use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::color::{Color, parse};
use compat::{py_str, truthy};

use crate::py;
use crate::re::{Regex, captures, group, hit, pattern};

pub type Theme = IndexMap<String, Color>;
pub type Themes = IndexMap<String, Theme>;

static ENTRY: LazyLock<Regex> = LazyLock::new(|| pattern(r#"["']?([\w-]+)["']?\s*:\s*["']([^"']+)["']"#));
static CSS_VAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"--([\w-]+)\s*:\s*([^;]+);"));
static THEME_KIND: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\b(light|dark)\b"));
static THEME_NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\A(?:light|dark)\z"));
static SOURCE_BLOCK: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(\w+)\s*:\s*\{"));
static CSS_BLOCK: LazyLock<Regex> = LazyLock::new(|| pattern(r"([^{};]*)\{([^{}]*)\}"));
const SKIP_DIRS: [&str; 7] = [".git", ".venv", "__pycache__", "build", "dist", "node_modules", "venv"];
const THEME_SUFFIXES: [&str; 6] = [".json", ".css", ".ts", ".tsx", ".js", ".kt"];
const SOURCE_NAMES: [&str; 3] = ["colors", "palette", "tokens"];

fn colors<I: IntoIterator<Item = (String, String)>>(pairs: I) -> Theme {
    pairs
        .into_iter()
        .filter_map(|(name, raw)| parse(&raw).map(|color| (name, color)))
        .collect()
}

fn entries(regex: &Regex, text: &str) -> Vec<(String, String)> {
    captures(regex, text)
        .iter()
        .map(|found| (group(found, 1).to_string(), group(found, 2).to_string()))
        .collect()
}

fn from_json(data: &Value, label: &str) -> Themes {
    let Some(object) = data.as_object() else {
        return Themes::new();
    };
    if let Some(Value::Object(palette)) = object.get("colors") {
        let named = [object.get("kind"), object.get("name")]
            .into_iter()
            .flatten()
            .find(|value| truthy(value));
        let kind = named.map_or_else(|| label.to_string(), py_str);
        let mut theme = colors(palette.iter().map(|(name, raw)| (name.clone(), py_str(raw))));
        if let Some(accent) = object.get("accent").and_then(Value::as_str).and_then(parse) {
            theme.entry("accent".into()).or_insert(accent);
        }
        return if theme.is_empty() {
            Themes::new()
        } else {
            Themes::from([(kind, theme)])
        };
    }
    object
        .iter()
        .filter_map(|(key, value)| {
            let map = value.as_object()?;
            let theme = colors(
                map.iter()
                    .filter_map(|(name, raw)| raw.as_str().map(|text| (name.clone(), text.to_string()))),
            );
            (!theme.is_empty()).then(|| (key.clone(), theme))
        })
        .fold(Themes::new(), |mut out, (key, theme)| {
            out.insert(key, theme);
            out
        })
}

fn from_source(text: &str, label: &str) -> Themes {
    let mut out = Themes::new();
    let bytes = text.as_bytes();
    for found in captures(&SOURCE_BLOCK, text) {
        let name = group(&found, 1);
        if !hit(&THEME_NAME, name) && !SOURCE_NAMES.contains(&name) {
            continue;
        }
        let start = found.get(0).map_or(0, |whole| whole.end());
        let (mut depth, mut index) = (1i64, start);
        while index < bytes.len() && depth != 0 {
            depth += match bytes[index] {
                b'{' => 1,
                b'}' => -1,
                _ => 0,
            };
            index += 1;
        }
        let theme = colors(entries(&ENTRY, &text[start..index]));
        if !theme.is_empty() {
            out.insert(name.to_string(), theme);
        }
    }
    if !out.is_empty() {
        return out;
    }
    let theme = colors(entries(&ENTRY, text));
    if theme.is_empty() {
        out
    } else {
        Themes::from([(label.to_string(), theme)])
    }
}

fn from_css(text: &str, label: &str) -> Themes {
    let mut out = Themes::new();
    for block in captures(&CSS_BLOCK, text) {
        let selector = compat::py_strip(group(&block, 1));
        let theme = colors(entries(&CSS_VAR, group(&block, 2)));
        if theme.is_empty() {
            continue;
        }
        let kind = THEME_KIND.captures(selector).ok().flatten();
        let name = match kind {
            Some(found) => group(&found, 1).to_lowercase(),
            None if out.is_empty() => label.to_string(),
            None => format!("{label}-{}", out.len()),
        };
        out.entry(name).or_default().extend(theme);
    }
    out
}

pub fn read_theme(file: &Path) -> Themes {
    let Ok(text) = compat::read_text(file) else {
        return Themes::new();
    };
    let label = py::stem(file);
    match py::suffix(file).as_str() {
        ".json" => serde_json::from_str(&text).map_or_else(|_| Themes::new(), |data| from_json(&data, &label)),
        ".css" => from_css(&text, &label),
        _ => from_source(&text, &label),
    }
}

fn skipped(path: &Path) -> bool {
    py::parts(path).iter().any(|part| SKIP_DIRS.contains(&part.as_str()))
}

pub struct Read {
    pub themes: Themes,
    pub sources: IndexMap<String, String>,
}

pub fn read_tokens(path: &str) -> Read {
    let base = PathBuf::from(path);
    let single = base.is_file();
    let mut files: Vec<PathBuf> = if single {
        vec![base.clone()]
    } else {
        py::rglob_files(&base)
            .into_iter()
            .filter(|file| THEME_SUFFIXES.contains(&py::suffix(file).as_str()) && !skipped(file))
            .collect()
    };
    files.sort_by_cached_key(|file| py::path_key(file));
    let mut read = Read {
        themes: Themes::new(),
        sources: IndexMap::new(),
    };
    for file in files {
        for (name, theme) in read_theme(&file) {
            if theme.len() < 3 && base.is_dir() {
                continue;
            }
            let key = if read.themes.contains_key(&name) {
                format!("{}:{name}", py::stem(&file))
            } else {
                name
            };
            let source = if single {
                compat::py_path(path)
            } else {
                compat::relative_native(&file, &base)
            };
            read.themes.insert(key.clone(), theme);
            read.sources.insert(key, source);
        }
    }
    read
}

pub fn theme_json(theme: &Theme) -> Value {
    Value::Object(
        theme
            .iter()
            .map(|(name, color)| (name.clone(), json!(color)))
            .collect::<Map<_, _>>(),
    )
}

pub fn read_tokens_json(path: &str) -> Value {
    let read = read_tokens(path);
    let themes: Map<String, Value> = read
        .themes
        .iter()
        .map(|(name, theme)| (name.clone(), theme_json(theme)))
        .collect();
    json!({"themes": themes, "sources": read.sources})
}
