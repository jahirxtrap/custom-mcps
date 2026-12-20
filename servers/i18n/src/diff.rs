use std::collections::BTreeSet;

use compat::round_to;
use serde_json::{Map, Value, json};

use crate::parse::{layout, load_catalog, pick_base, roots};

pub const LIST_LIMIT: usize = 200;
const DIFF_NOTE: &str = "Keys are compared without their plural suffix; a locale may legitimately hold more CLDR \
forms than the base. plural_mismatch is a key pluralized on one side only, which breaks the count lookup.";

pub fn no_locales(path: &str) -> Value {
    json!({"error": "no locales found", "path": path})
}

pub fn first<T: Clone>(items: &[T]) -> Vec<T> {
    items.iter().take(LIST_LIMIT).cloned().collect()
}

fn pluralized(forms: &BTreeSet<String>) -> bool {
    !(forms.len() == 1 && forms.contains(""))
}

pub fn locale_diff(path: &str, base: &str) -> Result<Value, String> {
    let catalog = load_catalog(path)?;
    if catalog.is_empty() {
        return Ok(no_locales(path));
    }
    let base_name = pick_base(&catalog, base);
    let base_roots = roots(&catalog[&base_name]);
    let mut diff = Map::new();
    for (name, mapping) in &catalog {
        if *name == base_name {
            continue;
        }
        let local = roots(mapping);
        let missing: Vec<&String> = base_roots
            .keys()
            .filter(|key| !local.contains_key(*key))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let extra: Vec<&String> = local
            .keys()
            .filter(|key| !base_roots.contains_key(*key))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let plural: Vec<Value> = base_roots
            .keys()
            .filter(|key| local.contains_key(*key))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|key| pluralized(&base_roots[*key]) != pluralized(&local[*key]))
            .map(|key| json!({"key": key, "base": base_roots[key], "locale": local[key]}))
            .collect();
        let in_sync = missing.is_empty() && extra.is_empty() && plural.is_empty();
        diff.insert(
            name.clone(),
            json!({
                "missing_count": missing.len(),
                "extra_count": extra.len(),
                "in_sync": in_sync,
                "missing": first(&missing),
                "extra": first(&extra),
                "plural_mismatch": first(&plural),
            }),
        );
    }
    let locales: BTreeSet<&String> = catalog.keys().collect();
    let all_in_sync = diff.values().all(|entry| entry["in_sync"] == true);
    Ok(json!({
        "base": base_name,
        "layout": layout(path),
        "locales": locales,
        "all_in_sync": all_in_sync,
        "diff": diff,
        "note": DIFF_NOTE,
    }))
}

pub fn completeness(path: &str, base: &str) -> Result<Value, String> {
    let catalog = load_catalog(path)?;
    if catalog.is_empty() {
        return Ok(no_locales(path));
    }
    let base_name = pick_base(&catalog, base);
    let base_roots = roots(&catalog[&base_name]);
    let total = base_roots.len().max(1);
    let mut out = Map::new();
    for (name, mapping) in &catalog {
        let local = roots(mapping);
        let translated = base_roots.keys().filter(|key| local.contains_key(*key)).count();
        out.insert(
            name.clone(),
            json!({
                "translated": translated,
                "total": base_roots.len(),
                "percent": round_to((100 * translated) as f64 / total as f64, 1),
            }),
        );
    }
    Ok(json!({"base": base_name, "layout": layout(path), "completeness": out}))
}
