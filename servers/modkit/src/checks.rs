use std::fs;
use std::path::{Path, PathBuf};

use compat::{py_path, read_text, relative_posix, rglob, splitlines};
use indexmap::IndexMap;
use serde_json::{Value, json};

use crate::props::{at_least, java_for_mc, properties_of};
use crate::scan::{LOADERS, folder_name, parse_version_dir, present_loaders};

const VIOLATION_LIMIT: usize = 200;

fn mod_id(base: &Path, folder: &str) -> Result<String, String> {
    let properties = properties_of(base)?;
    if let Some(id) = properties.get("mod_id").filter(|id| !id.is_empty()) {
        return Ok(id.clone());
    }
    Ok(parse_version_dir(folder).0.unwrap_or_default())
}

fn resources(base: &Path, module: &str) -> PathBuf {
    base.join(module).join("src").join("main").join("resources")
}

pub fn check_structure(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let folder = folder_name(path);
    let mut issues: Vec<String> = Vec::new();
    for required in ["gradle.properties", "settings.gradle", "build.gradle"] {
        if !base.join(required).exists() {
            issues.push(format!("missing {required}"));
        }
    }
    let common = base.join("common").join("src");
    if common.is_dir() {
        let count = rglob(&common, ".java").len();
        if count > 0 {
            issues.push(format!(
                "{count} .java file(s) in common/ (common must be resources only)"
            ));
        }
    }
    let present = present_loaders(base);
    if present.is_empty() {
        issues.push("no loaders found".into());
    } else if !present.contains(&"fabric") {
        issues.push("missing fabric loader".into());
    }
    let (_, version) = parse_version_dir(&folder);
    let expected_java = version.as_deref().map(java_for_mc);
    let properties = properties_of(base)?;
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
    let id = mod_id(base, &folder)?;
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
        let prefix = format!("{id}$");
        for loader in &present {
            let source = base.join(loader).join("src").join("main").join("java");
            if !source.is_dir() {
                continue;
            }
            for file in rglob(&source, ".java") {
                if read_text(&file)?.contains(&prefix) {
                    let relative = relative_posix(&file, base);
                    issues.push(format!(
                        "{loader}: '{prefix}' prefix in {relative} (mixin convention forbids it)"
                    ));
                    break;
                }
            }
        }
    }
    Ok(json!({
        "path": py_path(path),
        "mc_version": version,
        "loaders": present,
        "expected_java": expected_java,
        "ok": issues.is_empty(),
        "issues": issues,
    }))
}

pub fn check_json(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let mut violations = Vec::new();
    let mut checked = 0;
    for module in LOADERS.into_iter().chain(["common"]) {
        for sub in ["assets", "data"] {
            let tree = resources(base, module).join(sub);
            if !tree.is_dir() {
                continue;
            }
            for file in rglob(&tree, ".json") {
                checked += 1;
                let raw = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
                let mut problems = Vec::new();
                if raw.is_empty() {
                    problems.push("empty");
                } else {
                    if raw.last() == Some(&b'\n') {
                        problems.push("trailing newline");
                    }
                    if raw.contains(&b'\r') {
                        problems.push("CRLF");
                    }
                }
                if !problems.is_empty() {
                    violations.push(json!({"file": relative_posix(&file, base), "problems": problems}));
                }
            }
        }
    }
    let clean = violations.is_empty();
    violations.truncate(VIOLATION_LIMIT);
    Ok(json!({"checked": checked, "clean": clean, "violations": violations}))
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
    let folder = folder_name(path);
    let (_, version) = parse_version_dir(&folder);
    let id = mod_id(base, &folder)?;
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
