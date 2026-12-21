use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use compat::{entries, has_suffix, python_float};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Number, Value};

pub type Locale = IndexMap<String, String>;
pub type Catalog = IndexMap<String, Locale>;
pub type Roots = IndexMap<String, BTreeSet<String>>;

static PLURAL_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"_(?i:(zero|one|two|few|many|other))(?=\n?$)").expect("plural suffix pattern"));
const BASE_CANDIDATES: [&str; 3] = ["en_us", "en", "en_US"];
const JSON_SUFFIX: &str = ".json";

pub fn flatten(data: &Value, prefix: &str, out: &mut Locale) {
    let items: Vec<(String, &Value)> = match data {
        Value::Object(map) => map.iter().map(|(key, value)| (key.clone(), value)).collect(),
        Value::Array(list) => list
            .iter()
            .enumerate()
            .map(|(index, value)| (index.to_string(), value))
            .collect(),
        _ => return,
    };
    for (key, value) in items {
        let path = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            Value::Object(_) | Value::Array(_) => flatten(value, &path, out),
            leaf => {
                out.insert(path, python_str(leaf));
            }
        }
    }
}

fn python_str(leaf: &Value) -> String {
    match leaf {
        Value::Null => String::new(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(number) => python_number(number),
        Value::String(text) => text.clone(),
        Value::Array(_) | Value::Object(_) => String::new(),
    }
}

fn python_number(number: &Number) -> String {
    let text = number.to_string();
    if text.contains(['.', 'e', 'E']) {
        return python_float(text.parse::<f64>().unwrap_or(f64::NAN));
    }
    if text == "-0" { "0".into() } else { text }
}

pub fn base_key(key: &str) -> String {
    PLURAL_SUFFIX.replace(key, "").into_owned()
}

pub fn plural_form(key: &str) -> String {
    PLURAL_SUFFIX
        .captures(key)
        .ok()
        .flatten()
        .and_then(|found| found.get(1))
        .map(|form| form.as_str().to_lowercase())
        .unwrap_or_default()
}

fn is_json(name: &str) -> bool {
    has_suffix(name, JSON_SUFFIX)
}

fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(index) if index > 0 && index < name.len() - 1 => &name[..index],
        _ => name,
    }
}

fn json_files(folder: &Path) -> Vec<(String, PathBuf)> {
    entries(folder).into_iter().filter(|(name, _)| is_json(name)).collect()
}

fn locale_folders(base: &Path) -> Vec<(String, PathBuf)> {
    entries(base)
        .into_iter()
        .filter(|(_, path)| path.is_dir() && !json_files(path).is_empty())
        .collect()
}

pub fn load_locale(path: &Path) -> Result<Locale, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let data: Value = serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut out = Locale::new();
    flatten(&data, "", &mut out);
    Ok(out)
}

pub fn layout(path: &str) -> &'static str {
    let base = Path::new(path);
    if base.is_dir() && !locale_folders(base).is_empty() {
        "namespaced"
    } else {
        "flat"
    }
}

pub fn load_catalog(path: &str) -> Result<Catalog, String> {
    let base = Path::new(path);
    let mut catalog = Catalog::new();
    if !base.is_dir() {
        return Ok(catalog);
    }
    let folders = locale_folders(base);
    if folders.is_empty() {
        for (name, file) in json_files(base) {
            catalog.insert(stem(&name).to_string(), load_locale(&file)?);
        }
        return Ok(catalog);
    }
    for (name, folder) in folders {
        let mut keys = Locale::new();
        for (file_name, file) in json_files(&folder) {
            let namespace = stem(&file_name);
            for (key, value) in load_locale(&file)? {
                keys.insert(format!("{namespace}:{key}"), value);
            }
        }
        catalog.insert(name, keys);
    }
    Ok(catalog)
}

pub fn pick_base(catalog: &Catalog, base: &str) -> String {
    if !base.is_empty() && catalog.contains_key(base) {
        return base.to_string();
    }
    BASE_CANDIDATES
        .iter()
        .find(|candidate| catalog.contains_key(**candidate))
        .map(|candidate| candidate.to_string())
        .or_else(|| catalog.keys().next().cloned())
        .unwrap_or_default()
}

pub fn roots(mapping: &Locale) -> Roots {
    let mut out = Roots::new();
    for key in mapping.keys() {
        out.entry(base_key(key)).or_default().insert(plural_form(key));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flatten_nests_dot_paths_and_python_strings() {
        let mut out = Locale::new();
        flatten(
            &json!({"A": {"B": "c"}, "D": "e", "N": null, "T": true, "L": ["x", 2, 1.5]}),
            "",
            &mut out,
        );
        let pairs: Vec<(&str, &str)> = out.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("A.B", "c"),
                ("D", "e"),
                ("N", ""),
                ("T", "True"),
                ("L.0", "x"),
                ("L.1", "2"),
                ("L.2", "1.5")
            ]
        );
    }

    #[test]
    fn plural_helpers_match_the_cldr_suffix_only_at_the_end() {
        assert_eq!(base_key("units_many"), "units");
        assert_eq!(base_key("status_other_thing"), "status_other_thing");
        assert_eq!(plural_form("units_many"), "many");
        assert_eq!(plural_form("units"), "");
        assert_eq!(
            (base_key("AGENTS_COUNT_FEW"), plural_form("AGENTS_COUNT_FEW")),
            ("AGENTS_COUNT".into(), "few".into())
        );
    }

    #[test]
    fn stems_drop_only_the_last_suffix() {
        assert_eq!(stem("en.US.json"), "en.US");
        assert_eq!(stem(".json"), ".json");
    }
}
