use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use fancy_regex::Regex;
use serde_json::{Value, json};

use compat::suffix;

use crate::diff::{first, no_locales};
use crate::parse::{base_key, layout, load_catalog, pick_base};

const DEFAULT_PATTERNS: [&str; 2] = [r#"\bt\(\s*["']([^"']+)["']"#, r#"\btr\(\s*["']([^"']+)["']"#];
const SOURCE_SUFFIXES: [&str; 18] = [
    ".java", ".gd", ".ts", ".tsx", ".js", ".jsx", ".py", ".kt", ".kts", ".mjs", ".cjs", ".svelte", ".vue", ".rs",
    ".go", ".cs", ".dart", ".swift",
];
const LITERAL: &str = r#"(["'`])([A-Za-z0-9_.:-]{2,200})\1"#;
const PREFIXES: [&str; 2] = [
    r"`([A-Za-z0-9_.:-]+[_.:-])\$\{",
    r#"(["'])([A-Za-z0-9_.:-]+[_.:-])\1\s*\+"#,
];
const SKIP_DIRS: [&str; 13] = [
    ".expo",
    ".git",
    ".next",
    ".turbo",
    ".venv",
    "__pycache__",
    "build",
    "dist",
    "generated",
    "node_modules",
    "out",
    "target",
    "vendor",
];
const UNUSED_NOTE: &str = "A plural resolves through any of its forms, and an unprefixed key resolves to the default \
namespace, which is exempt from the dead-key report because it is the catalogue. A key the code names as a whole \
string (a map, a table, a list of labels) or that starts with a prefix the code builds keys from (`PREFIX_${x}`, \
\"PREFIX_\" + x) counts as used: referenced says how many only those keep alive. Pass `ignore` for keys a variable \
names any other way.";

fn source_files(base: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if base.is_file() {
        out.push(base.to_path_buf());
        return Ok(());
    }
    let listing = fs::read_dir(base).map_err(|error| format!("{}: {error}", base.display()))?;
    for entry in listing {
        let entry = entry.map_err(|error| format!("{}: {error}", base.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            source_files(&path, out)?;
        } else if SOURCE_SUFFIXES.contains(&suffix(&name)) {
            out.push(path);
        }
    }
    Ok(())
}

fn compiled(patterns: &[String]) -> Result<Vec<Regex>, String> {
    patterns
        .iter()
        .map(|pattern| Regex::new(pattern).map_err(|error| format!("pattern {pattern:?}: {error}")))
        .collect()
}

fn universal_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[derive(Default)]
pub struct Named {
    pub literals: HashSet<String>,
    pub prefixes: HashSet<String>,
}

fn last_group(regex: &Regex, text: &str) -> Vec<String> {
    regex
        .captures_iter(text)
        .filter_map(Result::ok)
        .filter_map(|captures| captures.get(captures.len() - 1).map(|value| value.as_str().to_string()))
        .collect()
}

pub fn named_keys(src: &str) -> Result<Named, String> {
    let literal = Regex::new(LITERAL).map_err(|error| error.to_string())?;
    let prefixes = compiled(&PREFIXES.map(String::from))?;
    let mut files = Vec::new();
    source_files(Path::new(src), &mut files)?;
    let mut named = Named::default();
    for file in files {
        let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let text = universal_newlines(&String::from_utf8_lossy(&bytes));
        for found in last_group(&literal, &text) {
            if found.ends_with(['_', '.', ':', '-']) {
                named.prefixes.insert(found.clone());
            }
            named.literals.insert(found);
        }
        for regex in &prefixes {
            named.prefixes.extend(last_group(regex, &text));
        }
    }
    Ok(named)
}

pub fn used_keys(src: &str, patterns: &[String]) -> Result<BTreeSet<String>, String> {
    let regexes = compiled(patterns)?;
    let mut files = Vec::new();
    source_files(Path::new(src), &mut files)?;
    let mut found = BTreeSet::new();
    for file in files {
        let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let text = universal_newlines(&String::from_utf8_lossy(&bytes));
        for regex in &regexes {
            for captures in regex.captures_iter(&text) {
                let captures = captures.map_err(|error| format!("{}: {error}", file.display()))?;
                if regex.captures_len() > 2 {
                    return Err(format!(
                        "pattern {:?} has more than one group; keep only the one around the key",
                        regex.as_str()
                    ));
                }
                let group = if regex.captures_len() == 2 {
                    captures.get(1)
                } else {
                    captures.get(0)
                };
                found.insert(group.map(|value| value.as_str().to_string()).unwrap_or_default());
            }
        }
    }
    Ok(found)
}

pub fn parse_patterns(patterns: &str) -> Result<Vec<String>, String> {
    if patterns.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(patterns).map_err(|error| format!("patterns must be a JSON array of regexes: {error}"))
}

pub fn find_unused(
    path: &str,
    src: &str,
    patterns: &[String],
    default_ns: &str,
    ignore: &str,
) -> Result<Value, String> {
    let catalog = load_catalog(path)?;
    if catalog.is_empty() {
        return Ok(no_locales(path));
    }
    let base_name = pick_base(&catalog, "");
    let declared: Vec<&String> = catalog[&base_name].keys().collect();
    let namespaced = layout(path) == "namespaced";
    let exempt: HashSet<&str> = ignore
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect();
    let defaults: Vec<String> = DEFAULT_PATTERNS.map(String::from).to_vec();
    let asked = used_keys(src, if patterns.is_empty() { &defaults } else { patterns })?;
    let used: BTreeSet<String> = asked
        .into_iter()
        .map(|key| {
            if namespaced && !key.contains(':') {
                format!("{default_ns}:{key}")
            } else {
                key
            }
        })
        .collect();
    let declared_roots: HashSet<String> = declared.iter().map(|key| base_key(key)).collect();
    let asked_roots: HashSet<String> = used.iter().map(|key| base_key(key)).collect();
    let prefix = format!("{default_ns}:");
    let missing: Vec<&String> = used
        .iter()
        .filter(|key| !declared_roots.contains(&base_key(key)) && !exempt.contains(key.as_str()))
        .collect();
    let qualified = |key: &String| {
        if namespaced && !key.contains(':') {
            format!("{default_ns}:{key}")
        } else {
            key.clone()
        }
    };
    let named = named_keys(src)?;
    let literal_roots: HashSet<String> = named.literals.iter().map(|key| base_key(&qualified(key))).collect();
    let prefixes: Vec<String> = named.prefixes.iter().map(qualified).collect();
    let referenced = |key: &str| {
        literal_roots.contains(&base_key(key)) || prefixes.iter().any(|start| key.starts_with(start.as_str()))
    };
    let unasked: Vec<&String> = declared
        .iter()
        .copied()
        .filter(|key| {
            !asked_roots.contains(&base_key(key))
                && !exempt.contains(key.as_str())
                && !(namespaced && key.starts_with(&prefix))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (kept, dead): (Vec<&String>, Vec<&String>) = unasked.into_iter().partition(|key| referenced(key));
    Ok(json!({
        "base": base_name,
        "layout": layout(path),
        "default_namespace": if namespaced { Value::from(default_ns) } else { Value::Null },
        "declared": declared.len(),
        "used": used.len(),
        "referenced": kept.len(),
        "used_not_declared": first(&missing),
        "declared_not_used": first(&dead),
        "note": UNUSED_NOTE,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env::temp_dir;
    use std::process::id;

    #[test]
    fn a_pattern_with_two_groups_fails_only_when_it_matches() {
        let folder = temp_dir().join(format!("i18n-scan-{}", id()));
        fs::create_dir_all(&folder).expect("scratch folder");
        let file = folder.join("app.ts");
        fs::write(&file, r#"t("ab")"#).expect("scratch file");
        let source = file.to_string_lossy().into_owned();
        assert!(used_keys(&source, &[r#"t\("(a)(b)"\)"#.to_string()]).is_err());
        assert!(
            used_keys(&source, &[r#"t\("(x)(y)"\)"#.to_string()])
                .expect("no match")
                .is_empty()
        );
        fs::remove_dir_all(&folder).expect("scratch cleanup");
    }
}
