use serde_json::{Map, Value, json};

use crate::color::{Color, WHITE, contrast, over, parse, to_hex};
use crate::pairs::{Origin, find_pairs};
use crate::tokens::{Theme, read_tokens};

const AA_TEXT: f64 = 4.5;
const AA_LARGE: f64 = 3.0;
const AAA_TEXT: f64 = 7.0;
const BACKDROP: [&str; 6] = ["background", "bg", "surface", "base", "canvas", "body"];
const UI_HINTS: [&str; 7] = ["border", "outline", "divider", "ring", "separator", "rule", "stroke"];
const DECORATIVE: [&str; 8] = [
    "logo",
    "shadow",
    "scrollbar",
    "hover",
    "overlay",
    "backdrop",
    "glow",
    "wash",
];
const MAX_FAILURES: usize = 100;
const MAX_MEASURED: usize = 200;
const NOTE: &str = "Pairs come from the tokens' own naming (on-* sits on *), from variant maps and from classes used \
together, never from a guessed table. Thresholds are WCAG 2.2: 4.5 for text, 3.0 for large text and for anything that \
reads as a border or outline. Decorative tokens (logo, shadow, scrollbar, hover) are left out unless asked for.";

fn level(front: &str) -> (f64, &'static str) {
    if UI_HINTS.iter().any(|hint| front.contains(hint)) {
        (AA_LARGE, "ui")
    } else {
        (AA_TEXT, "text")
    }
}

fn backdrop(colors: &Theme) -> Color {
    BACKDROP
        .iter()
        .find_map(|name| colors.get(*name))
        .map_or(WHITE, |color| over(*color, WHITE))
}

struct Row {
    ratio: f64,
    passes: bool,
    entry: Map<String, Value>,
}

fn measure(front: &str, back: &str, colors: &Theme) -> Row {
    let behind = over(colors[back], backdrop(colors));
    let ratio = contrast(colors[front], behind);
    let (threshold, kind) = level(front);
    let rounded = compat::round_to(ratio, 2);
    let entry = json!({
        "front": front,
        "back": back,
        "front_color": to_hex(colors[front]),
        "back_color": to_hex(colors[back]),
        "ratio": rounded,
        "required": threshold,
        "kind": kind,
        "passes": ratio >= threshold,
        "passes_aaa": ratio >= AAA_TEXT,
    });
    Row {
        ratio: rounded,
        passes: ratio >= threshold,
        entry: entry.as_object().cloned().unwrap_or_default(),
    }
}

pub fn check_contrast(path: &str, src: Option<&str>, prefix: &str, include_decorative: bool) -> Result<Value, String> {
    let read = read_tokens(path);
    if read.themes.is_empty() {
        return Ok(json!({"error": "no color tokens found", "path": path}));
    }
    let mut report = Map::new();
    let mut all_pass = true;
    for (name, colors) in &read.themes {
        let mut rows: Vec<Row> = Vec::new();
        for pair in find_pairs(colors, src, prefix)? {
            let decorative = DECORATIVE
                .iter()
                .any(|hint| pair.front.contains(hint) || pair.back.contains(hint));
            if decorative && !include_decorative {
                continue;
            }
            let mut row = measure(&pair.front, &pair.back, colors);
            row.entry.insert("source".into(), json!(pair.source()));
            row.entry.insert("uses".into(), json!(pair.uses));
            row.entry.insert("where".into(), json!(pair.places));
            if let Origin::Variant(variant) = &pair.origin {
                row.entry.insert("variant".into(), json!(variant));
            }
            rows.push(row);
        }
        rows.sort_by(|first, second| first.ratio.total_cmp(&second.ratio));
        let failed: Vec<&Row> = rows.iter().filter(|row| !row.passes).collect();
        all_pass &= failed.is_empty();
        report.insert(
            name.clone(),
            json!({
                "source": read.sources.get(name).cloned().unwrap_or_default(),
                "tokens": colors.len(),
                "pairs": rows.len(),
                "failing": failed.len(),
                "ok": failed.is_empty(),
                "failures": failed.iter().take(MAX_FAILURES).map(|row| &row.entry).collect::<Vec<_>>(),
                "measured": rows.iter().take(MAX_MEASURED).map(|row| &row.entry).collect::<Vec<_>>(),
            }),
        );
    }
    let mut themes: Vec<String> = report.keys().cloned().collect();
    themes.sort();
    Ok(json!({"themes": themes, "all_pass": all_pass, "report": report, "note": NOTE}))
}

pub fn contrast_of(front: &str, back: &str) -> Value {
    let (Some(first), Some(second)) = (parse(front), parse(back)) else {
        return json!({"error": "could not parse a color", "front": front, "back": back});
    };
    let ratio = contrast(first, over(second, WHITE));
    json!({
        "front": to_hex(first),
        "back": to_hex(second),
        "ratio": compat::round_to(ratio, 2),
        "aa_text": ratio >= AA_TEXT,
        "aa_large": ratio >= AA_LARGE,
        "aaa_text": ratio >= AAA_TEXT,
    })
}
