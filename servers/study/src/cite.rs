use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use compat::{py_str, py_strip, truthy};
use fancy_regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;
use web::net::{self, Failure};

use crate::re::{captures, hit, pattern};

const DEFAULT_KIND: &str = "article";
const KINDS: &[Kind] = &[
    Kind {
        name: "article",
        bibtex: "article",
        fields: &["journal", "container", "volume", "issue", "number", "pages"],
    },
    Kind {
        name: "book",
        bibtex: "book",
        fields: &["publisher", "edition"],
    },
    Kind {
        name: "chapter",
        bibtex: "incollection",
        fields: &["container", "booktitle", "editors", "pages", "publisher", "edition"],
    },
    Kind {
        name: "thesis",
        bibtex: "thesis",
        fields: &["degree", "institution", "school", "publisher"],
    },
    Kind {
        name: "report",
        bibtex: "report",
        fields: &["number", "institution", "publisher"],
    },
    Kind {
        name: "web",
        bibtex: "misc",
        fields: &["site", "publisher"],
    },
];
const ALIASES: &[(&str, &str)] = &[("incollection", "chapter"), ("misc", "web"), ("online", "web")];
const COMMON: &[&str] = &[
    "type", "authors", "year", "month", "title", "doi", "url", "key", "summary", "abstract",
];
const UNESCAPED: &[&str] = &["url", "doi"];
const SPECIAL: &[char] = &['%', '&', '#'];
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
const AUTHOR_SEPARATORS: &[&str] = &[";", " and ", "&"];
const DEFAULT_DEGREE: &str = "Thesis";
const DOI_TIMEOUT: Duration = Duration::from_secs(15);
const BIBTEX: &str = "application/x-bibtex; charset=utf-8";

static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A\d{4}\z"));
static ENTRY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?sm)@(\w+)\s*\{\s*([^,\s]+)\s*,(.*?)(?=^@|\z)"));
static FIELD: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(\w+)\s*=\s*(?:\{([^{}]*)\}|"([^"]*)"|(\w+))"#));
static INITIAL_SPLIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\s.]+"));
static NOT_KEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^a-z0-9]"));

pub type Fields = Map<String, Value>;

struct Kind {
    name: &'static str,
    bibtex: &'static str,
    fields: &'static [&'static str],
}

enum Name {
    Person(String),
    Group(String),
}

fn text(fields: &Fields, key: &str, default: &str) -> String {
    fields.get(key).map_or_else(|| default.to_string(), py_str)
}

fn stripped(fields: &Fields, key: &str, default: &str) -> String {
    py_strip(&text(fields, key, default)).to_string()
}

fn first(fields: &Fields, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| stripped(fields, key, ""))
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

fn kind(fields: &Fields) -> Result<&'static Kind, String> {
    let wanted = text(fields, "type", DEFAULT_KIND).to_lowercase();
    let name = ALIASES
        .iter()
        .find(|(alias, _)| *alias == wanted)
        .map_or(wanted.as_str(), |(_, name)| name);
    KINDS.iter().find(|kind| kind.name == name).ok_or_else(|| {
        let known: Vec<&str> = KINDS.iter().map(|kind| kind.name).collect();
        format!("unknown type '{wanted}'; use {}", known.join(", "))
    })
}

pub fn check(fields: &Fields) -> Result<(), String> {
    kind(fields).map(|_| ())
}

pub fn ignored(fields: &Fields) -> Vec<String> {
    let used = kind(fields).map_or(&[][..], |kind| kind.fields);
    fields
        .iter()
        .filter(|(name, value)| {
            let known = COMMON.contains(&name.as_str()) || used.contains(&name.as_str());
            let bad_month = name.as_str() == "month" && truthy(value) && bib_month(value).is_empty();
            !known || bad_month
        })
        .map(|(name, _)| name.clone())
        .collect()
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

fn split_outside_braces(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut cursor = 0;
    let mut index = 0;
    while index < value.len() {
        let rest = &value[index..];
        let ch = rest.chars().next().unwrap_or_default();
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0
            && let Some(separator) = AUTHOR_SEPARATORS.iter().find(|separator| rest.starts_with(**separator))
        {
            parts.push(value[cursor..index].to_string());
            index += separator.len();
            cursor = index;
            continue;
        }
        index += ch.len_utf8();
    }
    parts.push(value[cursor..].to_string());
    parts
}

fn unbraced(name: &str) -> Option<String> {
    let mut inner = py_strip(name);
    if !(inner.starts_with('{') && inner.ends_with('}')) {
        return None;
    }
    while inner.len() >= 2 && inner.starts_with('{') && inner.ends_with('}') {
        inner = py_strip(&inner[1..inner.len() - 1]);
    }
    Some(inner.to_string())
}

fn name_of(value: &Value) -> Option<Name> {
    if let Value::Object(map) = value {
        let name = py_strip(&map.get("name").map(py_str).unwrap_or_default()).to_string();
        let group = map.get("group").is_some_and(truthy);
        return match (name.is_empty(), group) {
            (true, _) => None,
            (false, true) => Some(Name::Group(unbraced(&name).unwrap_or(name))),
            (false, false) => Some(Name::Person(name)),
        };
    }
    let name = py_strip(&py_str(value)).to_string();
    if name.is_empty() {
        return None;
    }
    Some(match unbraced(&name) {
        Some(group) => Name::Group(group),
        None => Name::Person(name),
    })
}

fn names(value: Option<&Value>) -> Vec<Name> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(name_of).collect(),
        Some(Value::Object(_)) => value.and_then(name_of).into_iter().collect(),
        Some(value) if truthy(value) => split_outside_braces(&py_str(value))
            .iter()
            .filter_map(|part| name_of(&Value::String(part.clone())))
            .collect(),
        _ => Vec::new(),
    }
}

fn person_surname(name: &str) -> String {
    if let Some((before, _)) = name.split_once(',') {
        return py_strip(before).to_string();
    }
    compat::py_split(name)
        .last()
        .map_or_else(|| name.to_string(), |last| last.to_string())
}

fn surname(name: &Name) -> String {
    match name {
        Name::Person(person) => person_surname(person),
        Name::Group(group) => group.clone(),
    }
}

fn initials(given: &str) -> String {
    split(&INITIAL_SPLIT, py_strip(given))
        .iter()
        .filter_map(|part| part.chars().next())
        .map(|first| format!("{}.", first.to_uppercase()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn given_and_surname(person: &str) -> (String, String) {
    if let Some((before, after)) = person.split_once(',') {
        return (py_strip(after).to_string(), py_strip(before).to_string());
    }
    let parts = compat::py_split(person);
    match parts.split_last() {
        Some((last, rest)) => (rest.join(" "), last.to_string()),
        None => (String::new(), person.to_string()),
    }
}

fn reference_name(name: &Name) -> String {
    match name {
        Name::Group(group) => group.clone(),
        Name::Person(person) => {
            let (given, surname) = given_and_surname(person);
            if given.is_empty() {
                surname
            } else {
                format!("{surname}, {}", initials(&given))
            }
        }
    }
}

fn editor_name(name: &Name) -> String {
    match name {
        Name::Group(group) => group.clone(),
        Name::Person(person) => {
            let (given, surname) = given_and_surname(person);
            if given.is_empty() {
                surname
            } else {
                format!("{} {surname}", initials(&given))
            }
        }
    }
}

fn join_authors(names: &[Name]) -> String {
    let mut formatted: Vec<String> = names.iter().map(reference_name).collect();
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

fn join_editors(names: &[Name]) -> String {
    let formatted: Vec<String> = names.iter().map(editor_name).collect();
    match formatted.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} & {second}"),
        [rest @ .., last] => format!("{}, & {last}", rest.join(", ")),
    }
}

pub fn bibtex_key(fields: &Fields) -> String {
    let name = names(fields.get("authors")).first().map_or_else(
        || "anon".to_string(),
        |first| match first {
            Name::Person(person) => person_surname(person),
            Name::Group(group) => compat::py_split(group)
                .first()
                .map_or_else(String::new, |word| word.to_string()),
        },
    );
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

fn year(fields: &Fields) -> String {
    let year = stripped(fields, "year", "n.d.");
    if year.is_empty() { "n.d.".to_string() } else { year }
}

pub fn in_text_citation(fields: &Fields) -> String {
    let authors: Vec<String> = names(fields.get("authors")).iter().map(surname).collect();
    let year = year(fields);
    let names = match authors.len() {
        0 => return format!("(Anonymous, {year})"),
        1 => authors[0].clone(),
        2 => format!("{} & {}", authors[0], authors[1]),
        _ => format!("{} et al.", authors[0]),
    };
    format!("({names}, {year})")
}

fn joined(parts: &[String], separator: &str) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(separator)
}

fn join(parts: &[String]) -> String {
    joined(parts, " ")
}

fn closes(text: &str) -> bool {
    text.ends_with(['.', '?', '!'])
}

fn closed(text: &str) -> String {
    match text {
        "" => String::new(),
        _ if closes(text) => text.to_string(),
        _ => format!("{text}."),
    }
}

fn italic(title: &str, after: &str) -> String {
    match (title.is_empty(), after.is_empty()) {
        (true, _) => String::new(),
        (false, true) if closes(title) => format!("*{title}*"),
        (false, _) => format!("*{title}*{after}."),
    }
}

fn link(fields: &Fields) -> String {
    let doi = stripped(fields, "doi", "");
    if doi.is_empty() {
        stripped(fields, "url", "")
    } else {
        format!("https://doi.org/{doi}")
    }
}

fn head(fields: &Fields) -> String {
    let authors = join_authors(&names(fields.get("authors")));
    let year = year(fields);
    if authors.is_empty() {
        format!("({year}).")
    } else {
        format!("{} ({year}).", closed(&authors))
    }
}

fn parenthesized(label: &str, value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        format!(" ({label}{value})")
    }
}

pub fn format_citation(fields: &Fields) -> String {
    let Ok(kind) = kind(fields) else {
        return String::new();
    };
    let title = stripped(fields, "title", "");
    let publisher = first(fields, &["publisher"]);
    let body = match kind.name {
        "book" => join(&[
            italic(&title, &parenthesized("", &stripped(fields, "edition", ""))),
            closed(&publisher),
        ]),
        "chapter" => {
            let editors = names(fields.get("editors"));
            let editor_part = match editors.len() {
                0 => String::new(),
                1 => format!("In {} (Ed.),", join_editors(&editors)),
                _ => format!("In {} (Eds.),", join_editors(&editors)),
            };
            let container = first(fields, &["container", "booktitle"]);
            let pages = parenthesized("pp. ", &stripped(fields, "pages", ""));
            let book = match (container.is_empty(), pages.is_empty()) {
                (true, true) => String::new(),
                (true, false) => format!("{}.", pages.trim_start()),
                (false, _) => format!("*{container}*{pages}."),
            };
            join(&[closed(&title), editor_part, book, closed(&publisher)])
        }
        "thesis" => {
            let degree = first(fields, &["degree"]);
            let degree = if degree.is_empty() {
                DEFAULT_DEGREE.to_string()
            } else {
                degree
            };
            let label = joined(&[degree, first(fields, &["institution", "school", "publisher"])], ", ");
            if title.is_empty() {
                format!("[{label}].")
            } else {
                format!("*{title}* [{label}].")
            }
        }
        "report" => join(&[
            italic(&title, &parenthesized("Report No. ", &stripped(fields, "number", ""))),
            closed(&first(fields, &["institution", "publisher"])),
        ]),
        "web" => join(&[italic(&title, ""), closed(&first(fields, &["site", "publisher"]))]),
        _ => {
            let journal = first(fields, &["journal", "container"]);
            let volume = stripped(fields, "volume", "");
            let issue = first(fields, &["issue", "number"]);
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
            join(&[
                closed(&title),
                if locator.is_empty() {
                    String::new()
                } else {
                    format!("{locator}.")
                },
            ])
        }
    };
    join(&[head(fields), body, link(fields)])
}

fn bib_escape(value: &str) -> String {
    let mut out = String::new();
    let mut previous = None;
    for ch in value.chars() {
        if SPECIAL.contains(&ch) && previous != Some('\\') {
            out.push('\\');
        }
        out.push(ch);
        previous = Some(ch);
    }
    out
}

fn bib_name(name: &Name) -> String {
    match name {
        Name::Person(person) => person.clone(),
        Name::Group(group) => format!("{{{group}}}"),
    }
}

fn bib_names(names: &[Name]) -> String {
    names.iter().map(bib_name).collect::<Vec<_>>().join(" and ")
}

fn bib_rows(fields: &Fields, kind: &Kind) -> Vec<(&'static str, String)> {
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    let mut push = |name: &'static str, value: String| {
        if !value.is_empty() {
            rows.push((name, value));
        }
    };
    let authors = names(fields.get("authors"));
    push("author", bib_names(&authors));
    push("title", stripped(fields, "title", ""));
    let year = stripped(fields, "year", "");
    if hit(&YEAR, &year) {
        push("year", year);
        push(
            "month",
            bib_month(fields.get("month").unwrap_or(&Value::String(String::new()))),
        );
    }
    match kind.name {
        "article" => {
            push("journal", first(fields, &["journal", "container"]));
            push("volume", stripped(fields, "volume", ""));
            push("number", first(fields, &["issue", "number"]));
            push("pages", stripped(fields, "pages", ""));
        }
        "book" => {
            push("edition", stripped(fields, "edition", ""));
            push("publisher", stripped(fields, "publisher", ""));
        }
        "chapter" => {
            push("booktitle", first(fields, &["container", "booktitle"]));
            push("editor", bib_names(&names(fields.get("editors"))));
            push("edition", stripped(fields, "edition", ""));
            push("pages", stripped(fields, "pages", ""));
            push("publisher", stripped(fields, "publisher", ""));
        }
        "thesis" => {
            push("type", first(fields, &["degree"]));
            push("institution", first(fields, &["institution", "school", "publisher"]));
        }
        "report" => {
            push("number", stripped(fields, "number", ""));
            push("institution", first(fields, &["institution", "publisher"]));
        }
        _ => {
            push("publisher", stripped(fields, "publisher", ""));
        }
    }
    push("doi", stripped(fields, "doi", ""));
    push("url", stripped(fields, "url", ""));
    if kind.name == "web" {
        push("howpublished", stripped(fields, "site", ""));
    }
    rows
}

pub fn bibtex_entry(fields: &Fields) -> String {
    let kind = kind(fields).unwrap_or(&KINDS[KINDS.len() - 1]);
    let key = stripped(fields, "key", "");
    let key = if key.is_empty() { bibtex_key(fields) } else { key };
    let lines = bib_rows(fields, kind)
        .iter()
        .map(|(name, value)| {
            let value = if UNESCAPED.contains(name) {
                value.clone()
            } else {
                bib_escape(value)
            };
            format!("  {name} = {{{value}}}")
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!("@{}{{{key},\n{lines}\n}}", kind.bibtex)
}

pub fn doi_to_bibtex(doi: &str) -> Result<String, String> {
    let trimmed = py_strip(doi);
    let clean = trimmed.strip_prefix("https://doi.org/").unwrap_or(trimmed);
    let clean = py_strip(clean.strip_prefix("doi:").unwrap_or(clean));
    let mut opened =
        net::open(&format!("https://doi.org/{clean}"), DOI_TIMEOUT, BIBTEX).map_err(|failure| match failure {
            Failure::Status { code, .. } => net::status_error(code),
            Failure::Reason(reason) => reason,
        })?;
    let bytes = opened
        .response
        .body_mut()
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    Ok(py_strip(&String::from_utf8_lossy(&bytes)).to_string())
}

pub fn bib_month(value: &Value) -> String {
    let raw = if truthy(value) { py_str(value) } else { String::new() };
    let lowered = py_strip(&raw).to_lowercase();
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
                .map_or("", |m| py_strip(m.as_str()));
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
        assert_eq!(format_citation(&book), "Doe, J. (2019). *A Book*. Press.");
        let accented = fields(
            json!({"type": "article", "authors": ["Lefèvre, Jane"], "year": 2021, "title": "Thing", "journal": "Rev"}),
        );
        assert_eq!(bibtex_key(&accented), "lefevre2021");
        let entry = bibtex_entry(&accented);
        assert!(entry.starts_with("@article{lefevre2021,") && entry.contains("author = {Lefèvre, Jane}"));
    }

    #[test]
    fn groups_keep_their_whole_name() {
        let expected = "Ministry of Education of Freedonia. (2016). *Curriculum*. MoE.";
        for authors in [
            json!(["{Ministry of Education of Freedonia}"]),
            json!([{"name": "Ministry of Education of Freedonia", "group": true}]),
            json!("{{Ministry of Education of Freedonia}}"),
        ] {
            let book = fields(
                json!({"type": "book", "authors": authors, "year": 2016, "title": "Curriculum",
                "publisher": "MoE"}),
            );
            assert_eq!(format_citation(&book), expected);
            assert_eq!(in_text_citation(&book), "(Ministry of Education of Freedonia, 2016)");
            assert_eq!(bibtex_key(&book), "ministry2016");
            assert!(bibtex_entry(&book).contains("author = {{Ministry of Education of Freedonia}}"));
        }
        let mixed = fields(
            json!({"type": "web", "authors": "Doe, Jane; {Food and Agriculture Organization}",
            "year": 2020, "title": "Data"}),
        );
        assert!(format_citation(&mixed).starts_with("Doe, J., & Food and Agriculture Organization. (2020)."));
    }

    #[test]
    fn punctuation_follows_apa() {
        let question = fields(json!({"type": "article", "authors": ["Doe, Jane"], "year": 2020,
            "title": "What to teach?", "journal": "Journal"}));
        assert_eq!(format_citation(&question), "Doe, J. (2020). What to teach? *Journal*.");
        let single = fields(json!({"type": "book", "authors": ["UNICEF"], "title": "Play"}));
        assert_eq!(format_citation(&single), "UNICEF. (n.d.). *Play*.");
        let untitled = fields(json!({"type": "book", "authors": ["Doe, Jane"], "year": 2020}));
        assert!(!format_citation(&untitled).contains("**"));
    }

    #[test]
    fn chapters_carry_their_editors_and_book() {
        let chapter = fields(
            json!({"type": "chapter", "authors": ["Doe, Jane"], "year": 2020, "title": "Chapter",
            "container": "Book", "editors": ["Roe, Mary", "Paul Poe"], "pages": "1-9", "publisher": "Press"}),
        );
        assert_eq!(
            format_citation(&chapter),
            "Doe, J. (2020). Chapter. In M. Roe & P. Poe (Eds.), *Book* (pp. 1-9). Press."
        );
        let entry = bibtex_entry(&chapter);
        assert!(entry.starts_with("@incollection{doe2020,"));
        assert!(entry.contains("booktitle = {Book}") && entry.contains("editor = {Roe, Mary and Paul Poe}"));
        assert!(!entry.contains("journal"));
        let one = fields(json!({"type": "chapter", "title": "C", "container": "B", "editors": "Roe, Mary"}));
        assert!(format_citation(&one).contains("In M. Roe (Ed.), *B*."));
    }

    #[test]
    fn theses_and_reports_have_their_own_form() {
        let thesis = fields(
            json!({"type": "thesis", "authors": ["Doe, Jane"], "year": 2026, "title": "Thesis",
            "degree": "Doctoral dissertation", "institution": "University"}),
        );
        assert_eq!(
            format_citation(&thesis),
            "Doe, J. (2026). *Thesis* [Doctoral dissertation, University]."
        );
        let entry = bibtex_entry(&thesis);
        assert!(entry.starts_with("@thesis{doe2026,") && entry.contains("type = {Doctoral dissertation}"));
        let plain = fields(json!({"type": "thesis", "title": "T", "publisher": "University"}));
        assert!(format_citation(&plain).contains("*T* [Thesis, University]."));
        let report = fields(
            json!({"type": "report", "authors": ["{Agency}"], "year": 2024, "title": "Survey",
            "number": 7, "publisher": "Agency"}),
        );
        assert_eq!(
            format_citation(&report),
            "Agency. (2024). *Survey* (Report No. 7). Agency."
        );
        assert!(bibtex_entry(&report).contains("number = {7},\n  institution = {Agency}"));
        let online = fields(json!({"type": "online", "title": "Page", "site": "Site"}));
        assert!(bibtex_entry(&online).starts_with("@misc{"));
    }

    #[test]
    fn special_characters_are_escaped_outside_links() {
        let entry = bibtex_entry(&fields(
            json!({"type": "web", "title": "Undated & symbols 100% {odd} #1",
            "publisher": "Already 50\\% off", "url": "https://example.org/a%20b#c"}),
        ));
        assert!(entry.contains("title = {Undated \\& symbols 100\\% {odd} \\#1}"));
        assert!(entry.contains("publisher = {Already 50\\% off}"));
        assert!(entry.contains("url = {https://example.org/a%20b#c}"));
    }

    #[test]
    fn unknown_types_fail_and_unused_fields_are_named() {
        assert!(check(&fields(json!({"type": "poem"}))).is_err_and(|error| error.contains("unknown type 'poem'")));
        let article = fields(
            json!({"type": "article", "title": "T", "journal": "J", "volume": 4, "number": 3,
            "month": "juillet", "headers": 1, "edition": "2"}),
        );
        assert_eq!(ignored(&article), ["month", "headers", "edition"]);
        assert!(bibtex_entry(&article).contains("number = {3}"));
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
