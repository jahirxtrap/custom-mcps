use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use compat::{entries, py_path};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Value, json};

use crate::props::{Properties, java_for_mc, parse_mc_version, properties_of};

pub const LOADERS: [&str; 4] = ["fabric", "forge", "neoforge", "quilt"];
pub const SETTINGS: [&str; 2] = ["settings.gradle", "settings.gradle.kts"];
pub const BUILDS: [&str; 2] = ["build.gradle", "build.gradle.kts"];
const MODID_KEYS: [&str; 3] = ["mod_id", "modid", "archives_base_name"];
const MC_KEYS: [&str; 3] = ["minecraft_version", "mc_version", "minecraftVersion"];
const DEPTH: usize = 2;
const SKIP_DIRS: [&str; 9] = [
    ".git",
    ".gradle",
    ".idea",
    "build",
    "run",
    "out",
    "bin",
    "src",
    "node_modules",
];
static VERSION_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<modid>.+)-(?P<version>\d[\w.]*)-multi(?=\n?$)").expect("version folder pattern")
});
static NAMED_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[-_ ])(?P<version>1\.\d+(?:\.\d+)?|2\d\.\d+(?:\.\d+)?)(?=$|[-_ ])").expect("version")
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

pub fn any_file(base: &Path, names: &[&str]) -> bool {
    names.iter().any(|name| base.join(name).is_file())
}

pub fn is_version_dir(path: &Path) -> bool {
    path.is_dir()
        && any_file(path, &SETTINGS)
        && (LOADERS.iter().any(|loader| path.join(loader).is_dir()) || path.join("common").is_dir())
}

fn walk(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if is_version_dir(folder) {
        found.push(folder.to_path_buf());
        return;
    }
    if depth == 0 {
        return;
    }
    for (name, child) in entries(folder) {
        if child.is_dir() && !SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
            walk(&child, depth - 1, found);
        }
    }
}

pub fn version_dirs(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(root, DEPTH, &mut found);
    found
}

fn first_property(properties: &Properties, keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|key| properties.get(*key))
        .find(|value| !value.is_empty())
        .cloned()
}

pub fn mc_version_of(base: &Path, properties: &Properties) -> Option<String> {
    first_property(properties, &MC_KEYS).or_else(|| {
        let name = folder_name(&base.to_string_lossy());
        parse_version_dir(&name).1.or_else(|| {
            NAMED_VERSION
                .captures(&name)
                .ok()
                .flatten()
                .and_then(|found| found.name("version"))
                .map(|value| value.as_str().to_string())
        })
    })
}

pub fn modid_of(base: &Path, properties: &Properties) -> Option<String> {
    first_property(properties, &MODID_KEYS).or_else(|| parse_version_dir(&folder_name(&base.to_string_lossy())).0)
}

pub fn list_mods(root: &str) -> Result<Value, String> {
    let base = Path::new(root);
    let mut mods: IndexMap<String, Vec<(Vec<u64>, Value)>> = IndexMap::new();
    for folder in version_dirs(base) {
        let properties = properties_of(&folder)?;
        let version = mc_version_of(&folder, &properties);
        let modid = modid_of(&folder, &properties);
        let dir = folder_name(&folder.to_string_lossy());
        let parent = folder.parent().filter(|parent| *parent != base && folder != base);
        let name = parent
            .map(|parent| folder_name(&parent.to_string_lossy()))
            .or_else(|| modid.clone())
            .unwrap_or_else(|| dir.clone());
        let key = parse_mc_version(version.as_deref().unwrap_or("0"));
        let entry = json!({
            "version": version,
            "modid": modid,
            "dir": dir,
            "path": py_path(&folder.to_string_lossy()),
            "loaders": present_loaders(&folder),
        });
        mods.entry(name).or_default().push((key, entry));
    }
    mods.sort_keys();
    Ok(Value::Array(
        mods.into_iter()
            .map(|(name, mut versions)| {
                versions.sort_by(|left, right| left.0.cmp(&right.0));
                let versions: Vec<Value> = versions.into_iter().map(|(_, entry)| entry).collect();
                let latest = versions.last().cloned();
                json!({"mod": name, "versions": versions, "latest": latest})
            })
            .collect(),
    ))
}

pub fn mod_info(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let properties = properties_of(base)?;
    let version = mc_version_of(base, &properties);
    Ok(json!({
        "path": py_path(path),
        "modid": modid_of(base, &properties),
        "mc_version": version,
        "expected_java": version.as_deref().map(java_for_mc),
        "loaders": present_loaders(base),
        "properties": properties,
    }))
}
