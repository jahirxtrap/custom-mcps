use std::path::Path;
use std::sync::LazyLock;

use compat::{entries, listing, py_join, py_path};
use fancy_regex::Regex;
use serde_json::{Value, json};

use crate::props::{java_for_mc, parse_mc_version, properties_of};

pub const LOADERS: [&str; 3] = ["fabric", "forge", "neoforge"];
static VERSION_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<modid>.+)-(?P<version>\d[\w.]*)-multi(?=\n?$)").expect("version folder pattern")
});

pub fn parse_version_dir(name: &str) -> (Option<String>, Option<String>) {
    match VERSION_DIR.captures(name).ok().flatten() {
        Some(found) => (
            found.name("modid").map(|value| value.as_str().to_string()),
            found.name("version").map(|value| value.as_str().to_string()),
        ),
        None => (None, None),
    }
}

pub fn folder_name(path: &str) -> String {
    let normalized = py_path(path);
    Path::new(&normalized)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn present_loaders(base: &Path) -> Vec<&'static str> {
    LOADERS
        .into_iter()
        .filter(|loader| base.join(loader).is_dir())
        .collect()
}

fn is_version_dir(name: &str, path: &Path) -> bool {
    path.is_dir()
        && name.ends_with("-multi")
        && path.join("gradle.properties").is_file()
        && path.join("settings.gradle").exists()
}

pub fn list_mods(root: &str) -> Result<Value, String> {
    let base = Path::new(root);
    let mut mods = Vec::new();
    for (name, child) in listing(base)? {
        if !child.is_dir() {
            continue;
        }
        let child_text = py_join(root, &name);
        let mut versions: Vec<(Vec<u64>, Value)> = entries(&child)
            .into_iter()
            .filter(|(dir, path)| is_version_dir(dir, path))
            .map(|(dir, _)| {
                let (modid, version) = parse_version_dir(&dir);
                let key = parse_mc_version(version.as_deref().unwrap_or("0"));
                let path = py_join(&child_text, &dir);
                (
                    key,
                    json!({"version": version, "modid": modid, "dir": dir, "path": path}),
                )
            })
            .collect();
        if versions.is_empty() {
            continue;
        }
        versions.sort_by(|left, right| left.0.cmp(&right.0));
        let versions: Vec<Value> = versions.into_iter().map(|(_, entry)| entry).collect();
        let latest = versions.last().cloned();
        mods.push(json!({"mod": name, "versions": versions, "latest": latest}));
    }
    Ok(Value::Array(mods))
}

pub fn mod_info(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let properties = properties_of(base)?;
    let (modid, version) = parse_version_dir(&folder_name(path));
    Ok(json!({
        "path": py_path(path),
        "modid": modid,
        "mc_version": version,
        "expected_java": version.as_deref().map(java_for_mc),
        "loaders": present_loaders(base),
        "properties": properties,
    }))
}
