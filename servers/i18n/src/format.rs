use std::collections::BTreeSet;
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde_json::{Value, json};

use crate::diff::{first, no_locales};
use crate::parse::{layout, load_catalog, pick_base};

static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{[^{}]*\}\}|\{[^{}]*\}|%[sd]").expect("placeholder pattern"));

pub fn placeholders(text: &str) -> BTreeSet<String> {
    PLACEHOLDER
        .find_iter(text)
        .filter_map(Result::ok)
        .map(|found| found.as_str().to_string())
        .collect()
}

pub fn check_format(path: &str, base: &str) -> Result<Value, String> {
    let catalog = load_catalog(path)?;
    if catalog.is_empty() {
        return Ok(no_locales(path));
    }
    let base_name = pick_base(&catalog, base);
    let base_map = &catalog[&base_name];
    let mut issues: Vec<Value> = Vec::new();
    let mut empties: Vec<Value> = Vec::new();
    for (name, mapping) in &catalog {
        for (key, value) in mapping {
            if value.is_empty() {
                empties.push(json!({"locale": name, "key": key}));
            }
        }
        if *name == base_name {
            continue;
        }
        for (key, base_value) in base_map {
            let Some(value) = mapping.get(key) else { continue };
            let want = placeholders(base_value);
            let got = placeholders(value);
            if want != got {
                issues.push(json!({"locale": name, "key": key, "expected": want, "found": got}));
            }
        }
    }
    Ok(json!({
        "base": base_name,
        "layout": layout(path),
        "ok": issues.is_empty() && empties.is_empty(),
        "placeholder_issues": first(&issues),
        "empty_values": first(&empties),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_read_every_style() {
        let found = placeholders("{{count}} of {name}, {0} and %s %d");
        let expected: BTreeSet<String> = ["{{count}}", "{name}", "{0}", "%s", "%d"].map(String::from).into();
        assert_eq!(found, expected);
    }
}
