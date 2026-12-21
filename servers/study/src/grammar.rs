use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Value, json};
use web::net::http_error;

use crate::markdown::{Plain, plain_text};
use crate::process::run_with_timeout;

const URL_VAR: &str = "LANGUAGETOOL_URL";
const HOME_VAR: &str = "LANGUAGETOOL_HOME";
const AUTO: &str = "auto";
const JAR: &str = "languagetool-commandline.jar";
const WRAPPER: &str = "languagetool";
const CHECK: &str = "/v2/check";
const TIMEOUT: Duration = Duration::from_secs(300);
const REPLACEMENTS: usize = 5;

enum Backend {
    Server(String),
    CommandLine(Vec<String>),
}

impl Backend {
    fn kind(&self) -> &'static str {
        match self {
            Backend::Server(_) => "server",
            Backend::CommandLine(_) => "commandline",
        }
    }
}

fn setting(name: &str) -> String {
    compat::py_strip(&std::env::var(name).unwrap_or_default()).to_string()
}

fn backend() -> Option<Backend> {
    let url = setting(URL_VAR);
    if !url.is_empty() {
        return Some(Backend::Server(url.trim_end_matches('/').to_string()));
    }
    let home = setting(HOME_VAR);
    let java = compat::which("java");
    let jar = PathBuf::from(&home).join(JAR);
    if let Some(java) = java.filter(|_| !home.is_empty() && jar.exists()) {
        return Some(Backend::CommandLine(vec![
            java.to_string_lossy().into_owned(),
            "-jar".into(),
            jar.to_string_lossy().into_owned(),
        ]));
    }
    compat::which(WRAPPER).map(|wrapper| Backend::CommandLine(vec![wrapper.to_string_lossy().into_owned()]))
}

fn missing() -> String {
    let home = setting(HOME_VAR);
    if !home.is_empty() && compat::which("java").is_none() {
        return format!("{HOME_VAR} is set but java is not on PATH; LanguageTool needs Java 17 or later");
    }
    if !home.is_empty() {
        return format!("{HOME_VAR} points to {home}, which has no {JAR}");
    }
    format!(
        "LanguageTool not found: set {URL_VAR} to a running server or {HOME_VAR} to its unzipped folder; see toolkit('grammar')"
    )
}

fn via_server(url: &str, text: &str, language: &str) -> Result<Value, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .post(format!("{url}{CHECK}"))
        .send_form([("text", text), ("language", language)])
        .map_err(|error| http_error(&error))?;
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| error.to_string())?;
    serde_json::from_str(&body).map_err(|error| error.to_string())
}

fn via_commandline(command: &[String], text: &str, language: &str) -> Result<Value, String> {
    let path = std::env::temp_dir().join(format!("grammar-{}.txt", &compat::uuid_hex()[..8]));
    std::fs::write(&path, text).map_err(|error| error.to_string())?;
    let flags: Vec<&str> = if language == AUTO {
        vec!["-adl"]
    } else {
        vec!["-l", language]
    };
    let mut process = Command::new(&command[0]);
    process
        .args(&command[1..])
        .args(&flags)
        .args(["--json", "--clean-overlapping", "-c", "utf-8"])
        .arg(&path);
    let done = run_with_timeout(process, TIMEOUT);
    std::fs::remove_file(&path).ok();
    let done = done?;
    if !done.status.success() {
        let stderr = String::from_utf8_lossy(&done.stderr).into_owned();
        let detail = compat::splitlines(compat::py_strip(&stderr))
            .last()
            .map(|line| line.to_string());
        let code = done.status.code().unwrap_or(-1);
        return Err(detail.unwrap_or_else(|| format!("languagetool exited with {code}")));
    }
    serde_json::from_str(&String::from_utf8_lossy(&done.stdout)).map_err(|error| error.to_string())
}

fn position(chars: &[char], offset: usize) -> (usize, usize) {
    let before = &chars[..offset.min(chars.len())];
    let line_start = before.iter().rposition(|ch| *ch == '\n').map_or(0, |index| index + 1);
    (
        before.iter().filter(|ch| **ch == '\n').count() + 1,
        offset - line_start + 1,
    )
}

fn field<'a>(value: &'a Value, keys: &[&str]) -> Result<&'a Value, String> {
    keys.iter().try_fold(value, |current, key| {
        current.get(*key).ok_or_else(|| format!("'{key}'"))
    })
}

fn hits(text: &[char], plain: &Plain, matches: &[Value]) -> Result<Vec<Value>, String> {
    let mut ordered: Vec<(i64, i64, &Value)> = matches
        .iter()
        .map(|item| {
            let number = |key: &str| field(item, &[key]).map(|value| value.as_i64().unwrap_or(0));
            Ok((number("offset")?, number("length")?, item))
        })
        .collect::<Result<_, String>>()?;
    ordered.sort_by_key(|(offset, length, _)| (*offset, *length));
    let mut kept = Vec::new();
    let mut covered = 0i64;
    for (start, length, item) in ordered {
        let stop = start + length;
        if start < covered || stop <= start || stop > plain.origins.len() as i64 {
            continue;
        }
        covered = stop;
        let (line, column) = position(text, plain.origins[start as usize]);
        let replacements: Vec<Value> = item
            .get("replacements")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .take(REPLACEMENTS)
                    .map(|entry| entry.get("value").cloned().unwrap_or(Value::Null))
                    .collect()
            })
            .unwrap_or_default();
        kept.push(json!({
            "line": line,
            "column": column,
            "text": plain.chars[start as usize..stop as usize].iter().collect::<String>(),
            "message": field(item, &["message"])?,
            "replacements": replacements,
            "rule": field(item, &["rule", "id"])?,
            "category": field(item, &["rule", "category", "id"])?,
        }));
    }
    Ok(kept)
}

pub fn grammar_check(text: &str, language: &str) -> Result<Value, String> {
    let Some(found) = backend() else {
        return Ok(json!({"available": false, "reason": missing()}));
    };
    let plain = plain_text(text);
    let content: String = plain.chars.iter().collect();
    let result = match &found {
        Backend::Server(url) => via_server(url, &content, language),
        Backend::CommandLine(command) => via_commandline(command, &content, language),
    };
    let result = match result {
        Ok(result) => result,
        Err(error) => return Ok(json!({"available": true, "backend": found.kind(), "error": error})),
    };
    let matches = result
        .get("matches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let chars: Vec<char> = text.chars().collect();
    let findings = hits(&chars, &plain, &matches)?;
    let mut by_category: IndexMap<String, usize> = IndexMap::new();
    for finding in &findings {
        *by_category
            .entry(finding["category"].as_str().unwrap_or_default().to_string())
            .or_insert(0) += 1;
    }
    let detected = result
        .get("language")
        .and_then(|value| value.get("code"))
        .and_then(Value::as_str)
        .unwrap_or(language)
        .to_string();
    let version = result
        .get("software")
        .and_then(|value| value.get("version"))
        .cloned()
        .unwrap_or(json!(""));
    Ok(json!({
        "available": true,
        "backend": found.kind(),
        "language": detected,
        "languagetool": version,
        "total_hits": findings.len(),
        "by_category": by_category,
        "summary": format!("{} findings across {} categories ({detected})", findings.len(), by_category.len()),
        "hits": findings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_drop_overlaps_and_locate_lines() {
        let text = "First line.\nThis are fine.";
        let start = text.find("This").expect("start");
        let many: Vec<Value> = ["Thus", "Thin", "Then", "Tick", "Tip", "Tap"]
            .iter()
            .map(|value| json!({"value": value}))
            .collect();
        let matches = [
            json!({"offset": start, "length": 8, "message": "agreement", "replacements": [{"value": "These are"}],
                   "rule": {"id": "AGREEMENT", "category": {"id": "GRAMMAR"}}}),
            json!({"offset": start, "length": 4, "message": "word", "replacements": many,
                   "rule": {"id": "WORD", "category": {"id": "TYPOS"}}}),
            json!({"offset": text.find("fine").expect("fine"), "length": 4, "message": "style", "replacements": [{"value": "fïne"}],
                   "rule": {"id": "STYLE", "category": {"id": "TYPOS"}}}),
        ];
        let plain = plain_text(text);
        assert_eq!(plain.chars.iter().collect::<String>(), text);
        let chars: Vec<char> = text.chars().collect();
        let found = hits(&chars, &plain, &matches).expect("hits");
        let rules: Vec<&str> = found.iter().filter_map(|hit| hit["rule"].as_str()).collect();
        assert_eq!(rules, ["WORD", "STYLE"]);
        assert_eq!(
            (
                found[0]["line"].as_u64(),
                found[0]["column"].as_u64(),
                found[0]["text"].as_str()
            ),
            (Some(2), Some(1), Some("This"))
        );
        assert_eq!(found[0]["replacements"].as_array().map(Vec::len), Some(REPLACEMENTS));
        assert_eq!(found[1]["replacements"], json!(["fïne"]));
    }
}
