use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use compat::py_str;
use fancy_regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;
use web::net::http_error;

use crate::re::{captures, hit, pattern};

const BIBTYPE: &[(&str, &str)] = &[
    ("article", "article"),
    ("book", "book"),
    ("chapter", "incollection"),
    ("web", "misc"),
];
const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
const MAPPING: &[(&str, &str)] = &[
    ("title", "title"),
    ("year", "year"),
    ("journal", "journal"),
    ("container", "journal"),
    ("booktitle", "booktitle"),
    ("volume", "volume"),
    ("issue", "number"),
    ("pages", "pages"),
    ("publisher", "publisher"),
    ("doi", "doi"),
    ("url", "url"),
    ("site", "howpublished"),
];
const DOI_TIMEOUT: Duration = Duration::from_secs(15);

static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A\d{4}\z"));
static ENTRY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?sm)@(\w+)\s*\{\s*([^,\s]+)\s*,(.*?)(?=^@|\z)"));
static FIELD: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(\w+)\s*=\s*(?:\{([^{}]*)\}|"([^"]*)"|(\w+))"#));
static AUTHOR_SPLIT: LazyLock<Regex> = LazyLock::new(|| pattern(r";| and |&"));
static INITIAL_SPLIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\s.]+"));
static NOT_KEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^a-z0-9]"));

pub type Fields = Map<String, Value>;

fn text(fields: &Fields, key: &str, default: &str) -> String {
    fields.get(key).map_or_else(|| default.to_string(), py_str)
}

fn stripped(fields: &Fields, key: &str, default: &str) -> String {
    compat::py_strip(&text(fields, key, default)).to_string()
}

fn first_of(fields: &Fields, key: &str, fallback: &str) -> String {
    let value = fields
        .get(key)
        .map(py_str)
        .unwrap_or_else(|| text(fields, fallback, ""));
    compat::py_strip(&value).to_string()
}

fn split(regex: &Regex, value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cursor = 0;
    for found in captures(regex, value) {
        let Some(whole) = found.get(0) else { continue };
        parts.push(value[cursor..whole.start()].to_string());
        cursor = whole.end();
    }
    parts.push(value[cursor..].to_string());
    parts
}

pub fn split_authors(authors: Option<&Value>) -> Vec<String> {
    match authors {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| compat::py_strip(&py_str(item)).to_string())
            .filter(|item| !item.is_empty())
            .collect(),
        Some(value) if compat::truthy(value) => split(&AUTHOR_SPLIT, &py_str(value))
            .iter()
            .map(|part| compat::py_strip(part).to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn surname(name: &str) -> String {
    if let Some((before, _)) = name.split_once(',') {
        return compat::py_strip(before).to_string();
    }
    compat::py_split(name)
        .last()
        .map_or_else(|| name.to_string(), |last| last.to_string())
}

fn initials(given: &str) -> String {
    split(&INITIAL_SPLIT, compat::py_strip(given))
        .iter()
        .filter_map(|part| part.chars().next())
        .map(|first| format!("{}.", first.to_uppercase()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_author(name: &str) -> String {
    if let Some((before, after)) = name.split_once(',') {
        let joined = format!("{}, {}", compat::py_strip(before), initials(compat::py_strip(after)));
        return compat::py_strip(&joined).trim_end_matches(',').to_string();
    }
    let parts = compat::py_split(name);
    if parts.len() == 1 {
        return parts[0].to_string();
    }
    let last = parts.last().copied().unwrap_or_default();
    format!(
        "{last}, {}",
        initials(&parts[..parts.len().saturating_sub(1)].join(" "))
    )
}

fn join_authors(names: &[String]) -> String {
    let mut formatted: Vec<String> = names.iter().map(|name| format_author(name)).collect();
    match formatted.len() {
        0 => String::new(),
        1 => formatted.remove(0),
        count if count > 20 => {
            let last = formatted[count - 1].clone();
            formatted.truncate(19);
            formatted.push("...".into());
            formatted.push(last);
            formatted.join(", ")
        }
        count => format!("{}, & {}", formatted[..count - 1].join(", "), formatted[count - 1]),
    }
}

pub fn bibtex_key(fields: &Fields) -> String {
    let authors = split_authors(fields.get("authors"));
    let name = authors
        .first()
        .map_or_else(|| "anon".to_string(), |first| surname(first));
    let year = stripped(fields, "year", "");
    let year = if year.is_empty() { "nd".to_string() } else { year };
    let ascii: String = format!("{name}{year}")
        .to_lowercase()
        .nfkd()
        .filter(char::is_ascii)
        .collect();
    let key = NOT_KEY.replace_all(&ascii, "").into_owned();
    if key.is_empty() { "ref".into() } else { key }
}

pub fn in_text_citation(fields: &Fields) -> String {
    let authors: Vec<String> = split_authors(fields.get("authors"))
        .iter()
        .map(|name| surname(name))
        .collect();
    let year = stripped(fields, "year", "n.d.");
    let year = if year.is_empty() { "n.d.".to_string() } else { year };
    let names = match authors.len() {
        0 => return format!("(Anonymous, {year})"),
        1 => authors[0].clone(),
        2 => format!("{} & {}", authors[0], authors[1]),
        _ => format!("{} et al.", authors[0]),
    };
    format!("({names}, {year})")
}

fn join(parts: &[String]) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn format_citation(fields: &Fields) -> String {
    let kind = text(fields, "type", "article").to_lowercase();
    let authors = join_authors(&split_authors(fields.get("authors")));
    let year = stripped(fields, "year", "n.d.");
    let year = if year.is_empty() { "n.d.".to_string() } else { year };
    let title = stripped(fields, "title", "");
    let doi = stripped(fields, "doi", "");
    let url = stripped(fields, "url", "");
    let link = if doi.is_empty() {
        url
    } else {
        format!("https://doi.org/{doi}")
    };
    let head = if authors.is_empty() {
        format!("({year}).")
    } else {
        format!("{authors} ({year}).")
    };
    let publisher = stripped(fields, "publisher", "");
    let publisher_part = if publisher.is_empty() {
        String::new()
    } else {
        format!("{publisher}.")
    };
    if kind == "book" {
        let edition = stripped(fields, "edition", "");
        let ed = if edition.is_empty() {
            String::new()
        } else {
            format!(" ({edition})")
        };
        let body = join(&[format!("*{title}*{ed}."), publisher_part]);
        return join(&[head, body, link]);
    }
    if kind == "chapter" || kind == "incollection" {
        let editors = stripped(fields, "editors", "");
        let container = first_of(fields, "container", "booktitle");
        let pages = stripped(fields, "pages", "");
        let pp = if pages.is_empty() {
            String::new()
        } else {
            format!(" (pp. {pages})")
        };
        let editor_part = if editors.is_empty() {
            String::new()
        } else {
            format!("In {editors} (Ed.), ")
        };
        let body = join(&[
            format!("{title}."),
            format!("{editor_part}*{container}*{pp}."),
            publisher_part,
        ]);
        return join(&[head, body, link]);
    }
    if kind == "web" || kind == "misc" {
        let site = first_of(fields, "site", "publisher");
        let body = join(&[
            format!("*{title}*."),
            if site.is_empty() {
                String::new()
            } else {
                format!("{site}.")
            },
        ]);
        return join(&[head, body, link]);
    }
    let journal = first_of(fields, "journal", "container");
    let volume = stripped(fields, "volume", "");
    let issue = stripped(fields, "issue", "");
    let pages = stripped(fields, "pages", "");
    let mut locator = if journal.is_empty() {
        String::new()
    } else {
        format!("*{journal}*")
    };
    if !volume.is_empty() {
        locator.push_str(&format!(", *{volume}*"));
        if !issue.is_empty() {
            locator.push_str(&format!("({issue})"));
        }
    }
    if !pages.is_empty() {
        locator.push_str(&format!(", {pages}"));
    }
    let body = join(&[
        format!("{title}."),
        if locator.is_empty() {
            String::new()
        } else {
            format!("{locator}.")
        },
    ]);
    join(&[head, body, link])
}

pub fn bibtex_entry(fields: &Fields) -> String {
    let wanted = text(fields, "type", "article").to_lowercase();
    let kind = BIBTYPE
        .iter()
        .find(|(name, _)| *name == wanted)
        .map_or("misc", |(_, kind)| kind);
    let key = stripped(fields, "key", "");
    let key = if key.is_empty() { bibtex_key(fields) } else { key };
    let mut rows: Vec<(String, String)> = Vec::new();
    let authors = split_authors(fields.get("authors"));
    if !authors.is_empty() {
        rows.push(("author".into(), authors.join(" and ")));
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for (source, target) in MAPPING {
        let value = stripped(fields, source, "");
        if *target == "year" && !hit(&YEAR, &value) {
            continue;
        }
        if !value.is_empty() && !seen.contains(target) {
            rows.push((target.to_string(), value));
            seen.insert(target);
        }
        if *target == "year" {
            let month = bib_month(fields.get("month").unwrap_or(&Value::String(String::new())));
            if !month.is_empty() {
                rows.push(("month".into(), month));
            }
        }
    }
    let lines = rows
        .iter()
        .map(|(name, value)| format!("  {name} = {{{value}}}"))
        .collect::<Vec<_>>()
        .join(",\n");
    format!("@{kind}{{{key},\n{lines}\n}}")
}

pub fn doi_to_bibtex(doi: &str) -> Result<String, String> {
    let trimmed = compat::py_strip(doi);
    let clean = trimmed.strip_prefix("https://doi.org/").unwrap_or(trimmed);
    let clean = compat::py_strip(clean.strip_prefix("doi:").unwrap_or(clean));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(DOI_TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .get(format!("https://doi.org/{clean}"))
        .header("Accept", "application/x-bibtex; charset=utf-8")
        .header("User-Agent", "studykit")
        .call()
        .map_err(|error| http_error(&error))?;
    let bytes = response.body_mut().read_to_vec().map_err(|error| error.to_string())?;
    Ok(compat::py_strip(&String::from_utf8_lossy(&bytes)).to_string())
}

pub fn bib_month(value: &Value) -> String {
    let raw = if compat::truthy(value) {
        py_str(value)
    } else {
        String::new()
    };
    let lowered = compat::py_strip(&raw).to_lowercase();
    let text = lowered.trim_end_matches('.');
    if !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit()) {
        return match text.parse::<usize>() {
            Ok(number) if (1..=12).contains(&number) => MONTHS[number - 1][..3].to_string(),
            _ => String::new(),
        };
    }
    MONTHS
        .iter()
        .find(|name| text.chars().count() >= 3 && name.starts_with(text))
        .map_or_else(String::new, |name| name[..3].to_string())
}

pub fn bib_keys(text: &str) -> Vec<String> {
    captures(&ENTRY, text)
        .iter()
        .filter_map(|found| found.get(2))
        .map(|key| key.as_str().to_string())
        .collect()
}

pub fn unique_key(key: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(key) {
        return key.to_string();
    }
    for letter in 'a'..='z' {
        let candidate = format!("{key}{letter}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    let mut number = 2;
    while taken.contains(&format!("{key}{number}")) {
        number += 1;
    }
    format!("{key}{number}")
}

pub fn bib_issues(text: &str) -> Vec<String> {
    let mut issues = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in captures(&ENTRY, text) {
        let key = entry.get(2).map_or("", |m| m.as_str()).to_string();
        if seen.contains(&key) {
            issues.push(format!("{key}: the key is used by more than one entry"));
        }
        seen.insert(key.clone());
        for field in captures(&FIELD, entry.get(3).map_or("", |m| m.as_str())) {
            let name = field.get(1).map_or("", |m| m.as_str()).to_lowercase();
            let value = (2..=4)
                .find_map(|index| field.get(index))
                .map_or("", |m| compat::py_strip(m.as_str()));
            if name == "year" && !hit(&YEAR, value) {
                issues.push(format!("{key}: year '{value}' is not a four-digit year"));
            }
            if name == "month" && bib_month(&Value::String(value.to_string())).is_empty() {
                issues.push(format!("{key}: month '{value}' is not a month number or name"));
            }
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fields(value: Value) -> Fields {
        value.as_object().cloned().expect("fields")
    }

    #[test]
    fn formats_articles_books_and_keys() {
        let article = fields(json!({
            "type": "article", "authors": ["Smith, John", "Lee, Ana"], "year": 2020, "title": "On something",
            "journal": "Journal of Things", "volume": 3, "issue": 2, "pages": "10-20", "doi": "10.1/x",
        }));
        let apa = format_citation(&article);
        assert!(apa.contains("Smith, J.") && apa.contains("(2020)") && apa.contains("https://doi.org/10.1/x"));
        assert_eq!(in_text_citation(&article), "(Smith & Lee, 2020)");
        let book = fields(
            json!({"type": "book", "authors": ["Doe, Jane"], "year": 2019, "title": "A Book", "publisher": "Press"}),
        );
        let apa = format_citation(&book);
        assert!(apa.contains("*A Book*") && apa.contains("Press."));
        let accented = fields(
            json!({"type": "article", "authors": ["Lefèvre, Jane"], "year": 2021, "title": "Thing", "journal": "Rev"}),
        );
        assert_eq!(bibtex_key(&accented), "lefevre2021");
        let entry = bibtex_entry(&accented);
        assert!(entry.starts_with("@article{lefevre2021,") && entry.contains("author = {Lefèvre, Jane}"));
    }

    #[test]
    fn writes_only_years_and_months_a_strict_reader_accepts() {
        let dated = bibtex_entry(&fields(
            json!({"type": "web", "authors": ["Doe, Jane"], "year": 2024, "month": "March", "title": "T"}),
        ));
        assert!(dated.contains("  year = {2024},\n  month = {mar}"));
        let undated = bibtex_entry(&fields(
            json!({"type": "web", "authors": ["Doe, Jane"], "year": "n.d.", "month": "3", "title": "T"}),
        ));
        assert!(!undated.contains("year") && !undated.contains("month"));
        assert_eq!(
            (bib_month(&json!("12")), bib_month(&json!("Sept."))),
            ("dec".to_string(), "sep".to_string())
        );
        assert!(bib_month(&json!("13")).is_empty() && bib_month(&json!("ma")).is_empty());
    }

    #[test]
    fn unique_keys_follow_the_year_suffixes_then_numbers() {
        assert_eq!(unique_key("doe2024", &HashSet::new()), "doe2024");
        let taken: HashSet<String> = ["doe2024", "doe2024a"].map(String::from).into();
        assert_eq!(unique_key("doe2024", &taken), "doe2024b");
        let mut letters: HashSet<String> = ('a'..='z').map(|letter| format!("doe2024{letter}")).collect();
        letters.insert("doe2024".into());
        assert_eq!(unique_key("doe2024", &letters), "doe20242");
    }

    #[test]
    fn bib_issues_name_what_a_strict_reader_refuses() {
        let text = "@book{doe2024,\n  year = {2024},\n  month = {March}\n}\n\n\
            @misc{doe2024,\n  year = {n.d.}\n}\n\n\
            @article{roe2020,\n  year = 2020,\n  month = \"Thirteen\"\n}\n";
        assert_eq!(bib_keys(text), ["doe2024", "doe2024", "roe2020"]);
        assert_eq!(
            bib_issues(text),
            [
                "doe2024: the key is used by more than one entry",
                "doe2024: year 'n.d.' is not a four-digit year",
                "roe2020: month 'Thirteen' is not a month number or name",
            ]
        );
    }
}
