use std::env;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use compat::{py_path, read_text};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use web::net;

use crate::checks::peers_of;
use crate::props::{Properties, java_for_mc, parse_mc_version, properties_of};
use crate::scan::{BUILDS, LOADERS, folder_name, mc_version_of, modid_of};

const VERSION_KEYS: [&str; 2] = ["version", "mod_version"];
const DEFAULT_CHANGELOG: &str = "CHANGELOG.md";
const CHANGELOG_SHOWN: usize = 5;
const MODRINTH_VERSIONS: &str = "https://api.modrinth.com/v2/project/{}/version";
const TIMEOUT: Duration = Duration::from_secs(15);
const JSON_TYPE: &str = "application/json";
const PRIMERS: [&str; 2] = [
    "https://github.com/ChampionAsh5357/neoforged-github/blob/port/{v}/primers/{v}/index.md",
    "https://github.com/ChampionAsh5357/neoforged-github/blob/update/{v}/primers/{v}/index.md",
];
const MISODE: &str = "https://misode.github.io/versions/?id={v}&tab=changelog";

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

static MODRINTH_ID: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?s)modrinth\s*\{.*?projectId\s*=\s*["']([^"']+)["']"#));
static CURSEFORGE_ID: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?s)curseforge\s*\{.*?projectId\s*=\s*["']([^"']+)["']"#));
static GAME_VERSIONS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?:gameVersions\s*=\s*\[|minecraftVersions\.add(?:All)?\()([^\])]*)"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| pattern(r#"["']([^"']+)["']"#));
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?:getenv|environmentVariable)\(\s*["']([A-Za-z0-9_]+)["']\s*\)"#));
static CHANGELOG_FILE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"changelog\s*=\s*(?:rootProject\.)?file\(\s*["']([^"']+)["']\s*\)"#));

fn first(regex: &Regex, text: &str) -> Option<String> {
    regex
        .captures(text)
        .ok()
        .flatten()
        .and_then(|found| found.get(1))
        .map(|found| found.as_str().to_string())
}

fn all(regex: &Regex, text: &str) -> Vec<String> {
    regex
        .captures_iter(text)
        .filter_map(Result::ok)
        .filter_map(|found| found.get(1).map(|value| value.as_str().to_string()))
        .collect()
}

fn version_of(properties: &Properties) -> Option<String> {
    VERSION_KEYS
        .iter()
        .filter_map(|key| properties.get(*key))
        .find(|value| !value.is_empty())
        .cloned()
}

fn release_part(version: &str, mc: Option<&str>) -> String {
    mc.and_then(|mc| version.strip_prefix(&format!("{mc}-")))
        .unwrap_or(version)
        .to_string()
}

fn numbers(text: &str) -> Vec<u64> {
    text.split(['.', '-', '+'])
        .map_while(|part| part.parse::<u64>().ok())
        .collect()
}

fn step(previous: &[u64], current: &[u64]) -> &'static str {
    let width = previous.len().max(current.len()).max(1);
    let padded = |values: &[u64]| -> Vec<u64> {
        (0..width)
            .map(|index| values.get(index).copied().unwrap_or(0))
            .collect()
    };
    let (old, new) = (padded(previous), padded(current));
    if new == old {
        return "same";
    }
    if new < old {
        return "lower";
    }
    let next = (0..width).any(|position| {
        let mut candidate = old.clone();
        candidate[position] += 1;
        candidate[position + 1..].iter_mut().for_each(|value| *value = 0);
        candidate == new
    });
    if next { "next" } else { "skips" }
}

fn mc_of(folder: &Path) -> Option<String> {
    properties_of(folder)
        .ok()
        .and_then(|props| mc_version_of(folder, &props))
}

fn same_mod(folder: &Path, other: &Path, id: &Option<String>) -> bool {
    let parent = |path: &Path| path.parent().map(Path::to_path_buf);
    let other_id = properties_of(other).ok().and_then(|props| modid_of(other, &props));
    (id.is_some() && *id == other_id) || parent(folder) == parent(other)
}

fn previous_folder(base: &Path, id: &Option<String>, mc: &str) -> Option<(PathBuf, String)> {
    let current = parse_mc_version(mc);
    peers_of(base)
        .into_iter()
        .filter(|peer| same_mod(base, peer, id))
        .filter_map(|peer| mc_of(&peer).map(|version| (peer, version)))
        .filter(|(_, version)| parse_mc_version(version) < current)
        .max_by_key(|(_, version)| parse_mc_version(version))
}

fn published(project: &str) -> Result<Vec<String>, String> {
    let url = MODRINTH_VERSIONS.replace("{}", project);
    let mut opened = net::open(&url, TIMEOUT, JSON_TYPE).map_err(|failure| failure.text())?;
    let body = opened
        .response
        .body_mut()
        .read_to_string()
        .map_err(|error| error.to_string())?;
    let versions: Value = serde_json::from_str(&body).map_err(|error| error.to_string())?;
    Ok(versions
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["version_number"].as_str().map(String::from))
        .collect())
}

struct Target {
    loader: &'static str,
    modrinth: Option<String>,
    curseforge: Option<String>,
    game_versions: Vec<String>,
    tokens: Vec<String>,
    changelog: Option<String>,
}

fn targets(base: &Path) -> Result<Vec<Target>, String> {
    let mut out = Vec::new();
    for loader in LOADERS {
        let Some(build) = BUILDS
            .iter()
            .map(|name| base.join(loader).join(name))
            .find(|file| file.is_file())
        else {
            continue;
        };
        let text = read_text(&build)?;
        if !text.contains("publishMods") {
            continue;
        }
        out.push(Target {
            loader,
            modrinth: first(&MODRINTH_ID, &text),
            curseforge: first(&CURSEFORGE_ID, &text),
            game_versions: all(&GAME_VERSIONS, &text)
                .iter()
                .flat_map(|list| all(&QUOTED, list))
                .collect(),
            tokens: all(&TOKEN, &text),
            changelog: first(&CHANGELOG_FILE, &text),
        });
    }
    Ok(out)
}

pub fn release_check(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let properties = properties_of(base)?;
    let mc = mc_version_of(base, &properties);
    let id = modid_of(base, &properties);
    let mut issues: Vec<String> = Vec::new();
    let version = version_of(&properties);
    if version.is_none() {
        issues.push("gradle.properties has no version or mod_version".into());
    }
    let release = version.as_deref().map(|version| release_part(version, mc.as_deref()));
    let previous = match (&mc, &release) {
        (Some(mc), Some(release)) => previous_folder(base, &id, mc).map(|(folder, older_mc)| {
            let older = properties_of(&folder)
                .ok()
                .and_then(|props| version_of(&props))
                .unwrap_or_default();
            let kind = step(&numbers(&release_part(&older, Some(&older_mc))), &numbers(release));
            match kind {
                "lower" => issues.push(format!(
                    "version {release} is lower than {older} in {}",
                    folder_name(&folder.to_string_lossy())
                )),
                "skips" => issues.push(format!(
                    "version {release} skips a number after {older}: confirm it before publishing"
                )),
                _ => {}
            }
            json!({"folder": py_path(&folder.to_string_lossy()), "version": older, "step": kind})
        }),
        _ => None,
    };
    let found = targets(base)?;
    let changelog_name = found
        .iter()
        .find_map(|target| target.changelog.clone())
        .unwrap_or_else(|| DEFAULT_CHANGELOG.into());
    let changelog_path = base.join(&changelog_name);
    let inside = changelog_path
        .canonicalize()
        .ok()
        .zip(base.canonicalize().ok())
        .is_some_and(|(file, folder)| file.starts_with(folder));
    let changelog_text = if inside && changelog_path.is_file() {
        read_text(&changelog_path)?
    } else {
        String::new()
    };
    if changelog_path.exists() && !inside {
        issues.push(format!(
            "{changelog_name} points outside the version folder, so it was not read"
        ));
    } else if changelog_text.trim().is_empty() {
        issues.push(format!("{changelog_name} is missing or empty"));
    }
    let mut listed = Vec::new();
    let mut projects: IndexMap<String, Vec<&str>> = IndexMap::new();
    for target in &found {
        if let Some(mc) = &mc
            && !target.game_versions.is_empty()
            && !target.game_versions.contains(mc)
        {
            issues.push(format!(
                "{} publishes for {} but minecraft_version is {mc}",
                target.loader,
                target.game_versions.join(", ")
            ));
        }
        let mut tokens = Map::new();
        for name in &target.tokens {
            let set = env::var(name).is_ok_and(|value| !value.is_empty());
            tokens.insert(name.clone(), json!(set));
        }
        if let Some(project) = &target.modrinth {
            projects.entry(project.clone()).or_default().push(target.loader);
        }
        listed.push(json!({
            "loader": target.loader,
            "modrinth": target.modrinth,
            "curseforge": target.curseforge,
            "game_versions": target.game_versions,
            "tokens": tokens,
        }));
    }
    let mut on_modrinth = Map::new();
    if let Some(version) = &version {
        for project in projects.keys() {
            match published(project) {
                Ok(versions) => {
                    let taken: Vec<&String> = versions
                        .iter()
                        .filter(|name| *name == version || name.starts_with(&format!("{version}-")))
                        .collect();
                    if !taken.is_empty() {
                        issues.push(format!(
                            "{version} is already on Modrinth ({project}): {}",
                            taken.iter().map(|name| name.as_str()).collect::<Vec<_>>().join(", ")
                        ));
                    }
                    on_modrinth.insert(project.clone(), json!({"published": taken}));
                }
                Err(reason) => {
                    on_modrinth.insert(project.clone(), json!({"error": reason}));
                }
            }
        }
    }
    Ok(json!({
        "path": py_path(path),
        "mod_id": id,
        "version": version,
        "mc_version": mc,
        "previous": previous,
        "changelog": {
            "file": changelog_name,
            "head": changelog_text.lines().take(CHANGELOG_SHOWN).collect::<Vec<_>>(),
        },
        "targets": listed,
        "modrinth": on_modrinth,
        "ok": issues.is_empty(),
        "issues": issues,
        "note": "tokens say whether each variable the build reads is set for this process, never its value; the shell \
        that runs the publish may differ. CurseForge has no public API to ask, so a version already there is not \
        detected. step compares the version after its Minecraft prefix with the previous Minecraft version of the \
        same mod: same (a port), next, skips or lower.",
    }))
}

fn suggested_folder(base: &Path, from: &str, to: &str) -> Option<PathBuf> {
    let name = folder_name(&base.to_string_lossy());
    name.contains(from).then(|| base.with_file_name(name.replace(from, to)))
}

pub fn port_plan(path: &str, target: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let properties = properties_of(base)?;
    let source = mc_version_of(base, &properties).ok_or("no minecraft_version in gradle.properties")?;
    let target = target.trim();
    if target.is_empty() || target == source {
        return Err(format!("target must be a Minecraft version other than {source}"));
    }
    let peers = peers_of(base);
    let mut ported = Vec::new();
    let mut pending = Vec::new();
    let mut pairs: Vec<(Properties, Properties)> = Vec::new();
    for peer in &peers {
        let Some(peer_mc) = mc_of(peer) else { continue };
        let id = properties_of(peer).ok().and_then(|props| modid_of(peer, &props));
        let name = peer
            .parent()
            .map(|parent| folder_name(&parent.to_string_lossy()))
            .unwrap_or_default();
        if peer_mc == target {
            ported.push(name.clone());
            let older = peers
                .iter()
                .find(|other| same_mod(peer, other, &id) && mc_of(other).as_deref() == Some(source.as_str()));
            if let Some(older) = older {
                pairs.push((properties_of(older)?, properties_of(peer)?));
            }
        } else if peer_mc == source
            && !peers
                .iter()
                .any(|other| same_mod(peer, other, &id) && mc_of(other).as_deref() == Some(target))
        {
            pending.push(name);
        }
    }
    let mut changes = Vec::new();
    for (key, value) in &properties {
        let moves: Vec<&String> = pairs
            .iter()
            .filter(|(old, _)| old.get(key) == Some(value))
            .filter_map(|(_, new)| new.get(key))
            .collect();
        let mut counted: IndexMap<&String, usize> = IndexMap::new();
        for next in &moves {
            *counted.entry(*next).or_insert(0) += 1;
        }
        let best = counted.into_iter().max_by_key(|(_, count)| *count);
        let (next, because) = match best {
            Some((next, count)) if next != value => (
                next.clone(),
                format!("{count} of {} mods already on {target} made this change", moves.len()),
            ),
            Some(_) => continue,
            None if value.contains(&source) => (
                value.replace(&source, target),
                "the Minecraft version inside the value".to_string(),
            ),
            None => continue,
        };
        changes.push(json!({"key": key, "now": value, "then": next, "because": because}));
    }
    let mut added: IndexMap<String, (String, usize)> = IndexMap::new();
    for (old, new) in &pairs {
        for (key, value) in new
            .iter()
            .filter(|(key, _)| !old.contains_key(*key) && !properties.contains_key(*key))
        {
            added.entry(key.clone()).or_insert_with(|| (value.clone(), 0)).1 += 1;
        }
    }
    let new_keys: Vec<Value> = added
        .into_iter()
        .map(|(key, (value, count))| json!({"key": key, "value": value, "mods": count}))
        .collect();
    let folder = suggested_folder(base, &source, target);
    let (java_now, java_then) = (java_for_mc(&source), java_for_mc(target));
    Ok(json!({
        "source": {"path": py_path(path), "mc_version": source},
        "target": {
            "mc_version": target,
            "folder": folder.as_ref().map(|folder| py_path(&folder.to_string_lossy())),
            "exists": folder.as_ref().is_some_and(|folder| folder.is_dir()),
        },
        "properties": changes,
        "new_properties": new_keys,
        "java": {"now": java_now, "then": java_then, "changes": java_now != java_then},
        "already_ported": ported,
        "still_on_source": pending,
        "references": {
            "primers": PRIMERS.map(|url| url.replace("{v}", target)),
            "misode": MISODE.replace("{v}", target),
        },
        "note": "A plan, nothing is written. then comes from the mods of this workspace already on the target (the \
        value they moved from this same value to), else from swapping the Minecraft version inside the value. The \
        NeoForge primer branch prefix is not stable: try both. Read the primers and the misode changelog for the \
        API and data changes no property shows.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_step_by_one_or_say_how_they_jump() {
        assert_eq!(step(&[1, 3, 8], &[1, 3, 8]), "same");
        assert_eq!(step(&[1, 3, 8], &[1, 3, 9]), "next");
        assert_eq!(step(&[1, 3, 8], &[1, 4, 0]), "next");
        assert_eq!(step(&[1, 3, 8], &[2, 0]), "next");
        assert_eq!(step(&[1, 3, 8], &[1, 3, 10]), "skips");
        assert_eq!(step(&[1, 3, 8], &[1, 4, 1]), "skips");
        assert_eq!(step(&[1, 3, 8], &[1, 3, 7]), "lower");
        assert_eq!(release_part("26.4-1.3.8", Some("26.4")), "1.3.8");
        assert_eq!(numbers("1.3.8-beta"), [1, 3, 8]);
    }
}
