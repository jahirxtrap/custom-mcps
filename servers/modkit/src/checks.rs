use std::fs;
use std::path::{self, Path, PathBuf};

use compat::{py_path, read_text, relative_posix, rglob, splitlines};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::props::{at_least, java_for_mc, properties_of};
use crate::scan::{BUILDS, LOADERS, SETTINGS, any_file, mc_version_of, modid_of, present_loaders, version_dirs};

const VIOLATION_LIMIT: usize = 200;
const MIN_PEERS: usize = 2;
const SETTLED_SHARE: f64 = 0.8;
const WORKSPACE_LEVELS: usize = 2;

fn mod_id(base: &Path) -> Result<String, String> {
    Ok(modid_of(base, &properties_of(base)?).unwrap_or_default())
}

fn resources(base: &Path, module: &str) -> PathBuf {
    base.join(module).join("src").join("main").join("resources")
}

fn java_in(base: &Path, module: &str) -> usize {
    let source = base.join(module).join("src");
    if source.is_dir() {
        rglob(&source, ".java").len()
    } else {
        0
    }
}

fn uses_prefix(base: &Path, id: &str) -> Result<Option<String>, String> {
    if id.is_empty() {
        return Ok(None);
    }
    let prefix = format!("{id}$");
    for module in LOADERS.into_iter().chain(["common"]) {
        let source = base.join(module).join("src").join("main").join("java");
        if !source.is_dir() {
            continue;
        }
        for file in rglob(&source, ".java") {
            if read_text(&file)?.contains(&prefix) {
                return Ok(Some(relative_posix(&file, base)));
            }
        }
    }
    Ok(None)
}

fn workspace_of(base: &Path) -> &Path {
    base.ancestors().nth(WORKSPACE_LEVELS).or(base.parent()).unwrap_or(base)
}

pub fn peers_of(base: &Path) -> Vec<PathBuf> {
    let own = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    let walked = path::absolute(base).unwrap_or_else(|_| base.to_path_buf());
    version_dirs(workspace_of(&walked))
        .into_iter()
        .filter(|folder| folder.canonicalize().unwrap_or_else(|_| folder.clone()) != own)
        .collect()
}

pub struct Settled {
    pub value: bool,
    pub agree: usize,
    pub total: usize,
}

pub fn settled(values: impl IntoIterator<Item = bool>) -> Option<Settled> {
    let values: Vec<bool> = values.into_iter().collect();
    let total = values.len();
    let yes = values.iter().filter(|value| **value).count();
    if total < MIN_PEERS {
        return None;
    }
    let share = yes as f64 / total as f64;
    let (value, agree) = if share >= SETTLED_SHARE {
        (true, yes)
    } else if share <= 1.0 - SETTLED_SHARE {
        (false, total - yes)
    } else {
        return None;
    };
    Some(Settled { value, agree, total })
}

fn evidence(rule: &Settled) -> Value {
    json!({"value": rule.value, "agree": rule.agree, "of": rule.total})
}

pub fn check_structure(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let mut issues: Vec<String> = Vec::new();
    let mut conventions = Map::new();
    if !base.join("gradle.properties").exists() {
        issues.push("missing gradle.properties".into());
    }
    if !any_file(base, &SETTINGS) {
        issues.push("missing settings.gradle".into());
    }
    if !any_file(base, &BUILDS) {
        issues.push("missing build.gradle".into());
    }
    let properties = properties_of(base)?;
    let version = mc_version_of(base, &properties);
    let peers = peers_of(base);
    let common_java = java_in(base, "common");
    if let Some(rule) = settled(peers.iter().map(|peer| java_in(peer, "common") > 0)) {
        if !rule.value && common_java > 0 {
            issues.push(format!(
                "{common_java} .java file(s) in common/, which {} of {} other version folders keep resources only",
                rule.agree, rule.total
            ));
        } else if rule.value && common_java == 0 && java_in(base, "fabric") > 0 {
            issues.push(format!(
                "no shared code in common/, which {} of {} other version folders keep there",
                rule.agree, rule.total
            ));
        }
        conventions.insert("java_in_common".into(), evidence(&rule));
    }
    let present = present_loaders(base);
    if present.is_empty() {
        issues.push("no loaders found".into());
    }
    let same_version: Vec<&PathBuf> = peers
        .iter()
        .filter(|peer| properties_of(peer).ok().and_then(|props| mc_version_of(peer, &props)) == version)
        .collect();
    let mut loaders = Map::new();
    for loader in LOADERS {
        if let Some(rule) = settled(same_version.iter().map(|peer| peer.join(loader).is_dir())) {
            if rule.value && !present.contains(&loader) {
                issues.push(format!(
                    "missing {loader} loader, which {} of {} other version folders for MC {} have",
                    rule.agree,
                    rule.total,
                    version.as_deref().unwrap_or("?")
                ));
            }
            loaders.insert(loader.into(), evidence(&rule));
        }
    }
    if !loaders.is_empty() {
        conventions.insert("loaders".into(), Value::Object(loaders));
    }
    let expected_java = version.as_deref().map(java_for_mc);
    let declared = properties
        .get("javaVersion")
        .filter(|value| !value.is_empty())
        .or_else(|| properties.get("java_version").filter(|value| !value.is_empty()));
    if let (Some(expected), Some(declared)) = (expected_java, declared)
        && !declared.is_empty()
        && declared.chars().all(|ch| ch.is_ascii_digit())
        && declared.parse::<u64>().ok() != Some(u64::from(expected))
    {
        let version = version.as_deref().unwrap_or_default();
        issues.push(format!(
            "javaVersion={declared} but MC {version} expects Java {expected}"
        ));
    }
    let id = mod_id(base)?;
    if !id.is_empty() {
        let mixins: IndexMap<&str, bool> = present
            .iter()
            .map(|loader| {
                (
                    *loader,
                    resources(base, loader).join(format!("{id}.mixins.json")).is_file(),
                )
            })
            .collect();
        if mixins.values().any(|found| *found) {
            for (loader, found) in &mixins {
                if !found {
                    issues.push(format!("{loader} missing {id}.mixins.json (other loaders have it)"));
                }
            }
        }
        let prefixed: Vec<bool> = peers
            .iter()
            .map(|peer| Ok(uses_prefix(peer, &mod_id(peer)?)?.is_some()))
            .collect::<Result<_, String>>()?;
        if let Some(rule) = settled(prefixed) {
            if let (false, Some(file)) = (rule.value, uses_prefix(base, &id)?) {
                issues.push(format!(
                    "'{id}$' prefix in {file}, which {} of {} other version folders never use",
                    rule.agree, rule.total
                ));
            }
            conventions.insert("modid_prefix".into(), evidence(&rule));
        }
    }
    Ok(json!({
        "path": py_path(path),
        "mc_version": version,
        "loaders": present,
        "expected_java": expected_java,
        "peers": peers.len(),
        "conventions": conventions,
        "ok": issues.is_empty(),
        "issues": issues,
    }))
}

struct JsonFile {
    rel: String,
    empty: bool,
    newline: bool,
    crlf: bool,
}

fn json_files(base: &Path) -> Result<Vec<JsonFile>, String> {
    let mut files = Vec::new();
    for module in LOADERS.into_iter().chain(["common"]) {
        for sub in ["assets", "data"] {
            let tree = resources(base, module).join(sub);
            if !tree.is_dir() {
                continue;
            }
            for file in rglob(&tree, ".json") {
                let raw = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
                files.push(JsonFile {
                    rel: relative_posix(&file, base),
                    empty: raw.is_empty(),
                    newline: raw.last() == Some(&b'\n'),
                    crlf: raw.contains(&b'\r'),
                });
            }
        }
    }
    Ok(files)
}

pub fn check_json(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let files = json_files(base)?;
    let written: Vec<&JsonFile> = files.iter().filter(|file| !file.empty).collect();
    let mut newline = settled(written.iter().map(|file| file.newline));
    let mut crlf = settled(written.iter().map(|file| file.crlf));
    if newline.is_none() || crlf.is_none() {
        let mut peer_files = Vec::new();
        for peer in peers_of(base) {
            peer_files.extend(json_files(&peer)?.into_iter().filter(|file| !file.empty));
        }
        newline = newline.or_else(|| settled(peer_files.iter().map(|file| file.newline)));
        crlf = crlf.or_else(|| settled(peer_files.iter().map(|file| file.crlf)));
    }
    let mut violations = Vec::new();
    for file in &files {
        let mut problems = Vec::new();
        if file.empty {
            problems.push("empty");
        } else {
            match &newline {
                Some(rule) if rule.value && !file.newline => problems.push("no trailing newline"),
                Some(rule) if !rule.value && file.newline => problems.push("trailing newline"),
                _ => {}
            }
            match &crlf {
                Some(rule) if rule.value && !file.crlf => problems.push("LF"),
                Some(rule) if !rule.value && file.crlf => problems.push("CRLF"),
                _ => {}
            }
        }
        if !problems.is_empty() {
            violations.push(json!({"file": file.rel, "problems": problems}));
        }
    }
    let mut conventions = Map::new();
    for (name, rule) in [("trailing_newline", &newline), ("crlf", &crlf)] {
        if let Some(rule) = rule {
            conventions.insert(name.into(), evidence(rule));
        }
    }
    let clean = violations.is_empty();
    violations.truncate(VIOLATION_LIMIT);
    Ok(json!({"checked": files.len(), "conventions": conventions, "clean": clean, "violations": violations}))
}

fn python_repr(text: &str) -> String {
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
            ch if ch == quote => {
                out.push('\\');
                out.push(ch);
            }
            ch if (ch as u32) < 0x20 || ch as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push(quote);
    out
}

pub fn check_access(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let version = mc_version_of(base, &properties_of(base)?);
    let id = mod_id(base)?;
    let present = present_loaders(base);
    let aw_path = resources(base, "fabric").join(format!("{id}.aw"));
    let has_aw = present.contains(&"fabric") && !id.is_empty() && aw_path.is_file();
    let has_at: IndexMap<&str, bool> = present
        .iter()
        .filter(|loader| matches!(**loader, "forge" | "neoforge"))
        .map(|loader| {
            (
                *loader,
                resources(base, loader)
                    .join("META-INF")
                    .join("accesstransformer.cfg")
                    .is_file(),
            )
        })
        .collect();
    let mut issues: Vec<String> = Vec::new();
    if has_aw || has_at.values().any(|found| *found) {
        if present.contains(&"fabric") && !has_aw {
            issues.push("fabric missing <mod_id>.aw while other loaders declare access".into());
        }
        for (loader, found) in &has_at {
            if !found {
                issues.push(format!(
                    "{loader} missing META-INF/accesstransformer.cfg while other loaders declare access"
                ));
            }
        }
    }
    let mut aw_header: Option<String> = None;
    if let (true, Some(version)) = (has_aw, version.as_deref()) {
        let text = read_text(&aw_path)?;
        let first = splitlines(&text).first().copied().unwrap_or_default().to_string();
        let parts: Vec<&str> = first.split('\t').collect();
        let want_version = if at_least(version, &[26, 1]) { "v2" } else { "v1" };
        let want_namespace = if want_version == "v2" { "official" } else { "named" };
        if parts.len() < 3 || parts[0] != "accessWidener" {
            issues.push(format!(
                "AW header must be TAB-separated 'accessWidener<TAB>vN<TAB>ns' (got {})",
                python_repr(&first)
            ));
        } else {
            if parts[1] != want_version || parts[2] != want_namespace {
                issues.push(format!(
                    "AW header {}/{} but MC {version} expects {want_version}/{want_namespace}",
                    parts[1], parts[2]
                ));
            }
            aw_header = Some(first);
        }
    }
    Ok(json!({
        "path": py_path(path),
        "mod_id": id,
        "has_aw": has_aw,
        "has_at": has_at,
        "aw_header": aw_header,
        "ok": issues.is_empty(),
        "issues": issues,
    }))
}
