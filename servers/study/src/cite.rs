use std::collections::HashSet;
use std::ptr;
use std::sync::LazyLock;
use std::time::Duration;

use compat::{py_str, py_strip, truthy};
use fancy_regex::Regex;
use hayagriva::archive::locales;
use hayagriva::citationberg::taxonomy::{Kind as Genre, Locator, NameVariable, NumberVariable, OtherTerm, Term};
use hayagriva::citationberg::{Locale, LocaleCode, TermForm};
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
const BIB_MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const ENGLISH: &str = "en-US";
const AMBIGUOUS_WORDS: usize = 3;
const AUTHOR_SEPARATORS: &[&str] = &[";", " and ", "&"];
const DOI_TIMEOUT: Duration = Duration::from_secs(15);
const BIBTEX: &str = "application/x-bibtex; charset=utf-8";

static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A\d{4}\z"));
static ENTRY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?sm)@(\w+)\s*\{\s*([^,\s]+)\s*,(.*?)(?=^@|\z)"));
static FIELD: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(\w+)\s*=\s*(?:\{([^{}]*)\}|"([^"]*)"|(\w+))"#));
static INITIAL_SPLIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\s.]+"));
static NOT_KEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^a-z0-9]"));
static LOCALES: LazyLock<Vec<Locale>> = LazyLock::new(locales);

pub type Fields = Map<String, Value>;

pub struct Language(Vec<&'static Locale>);

impl Language {
    fn english() -> Self {
        Self(locale(ENGLISH).into_iter().collect())
    }

    fn word(&self, term: Term, form: TermForm, plural: bool) -> String {
        self.0
            .iter()
            .flat_map(|locale| [form, TermForm::Long].map(|form| locale.term(term, form)))
            .flatten()
            .find_map(|found| if plural { found.multiple() } else { found.single() })
            .unwrap_or_default()
            .to_string()
    }

    fn label(&self, term: Term, form: TermForm, plural: bool) -> String {
        let word = self.word(term, form, plural);
        let mut chars = word.chars();
        chars
            .next()
            .map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
    }

    fn month(&self, text: &str) -> Option<usize> {
        let name = |locale: &Locale, index: usize, form: TermForm| {
            OtherTerm::month(index as u8)
                .and_then(|term| locale.term(Term::Other(term), form))
                .and_then(|found| found.single())
                .map_or_else(String::new, |found| {
                    found.to_lowercase().trim_end_matches('.').to_string()
                })
        };
        self.0.iter().find_map(|locale| {
            (0..BIB_MONTHS.len()).find(|index| {
                let short = name(locale, *index, TermForm::Short);
                let long = name(locale, *index, TermForm::Long);
                (!short.is_empty() && short == text) || (text.chars().count() >= 3 && long.starts_with(text))
            })
        })
    }
}

fn locale(code: &str) -> Option<&'static Locale> {
    LOCALES.iter().find(|locale| {
        locale
            .lang
            .as_ref()
            .is_some_and(|lang| lang.0.eq_ignore_ascii_case(code))
    })
}

pub fn language(code: &str) -> Result<Language, String> {
    let wanted = match py_strip(code) {
        "" => ENGLISH.to_string(),
        given => given.replace('_', "-"),
    };
    let primary = LocaleCode(wanted.clone()).fallback().and_then(|code| locale(&code.0));
    let found = locale(&wanted)
        .or(primary)
        .ok_or_else(|| format!("unknown language '{wanted}'; use a CSL locale code such as en, es, de, fr or pt-BR"))?;
    let mut chain = vec![found];
    for next in [primary, locale(ENGLISH)].into_iter().flatten() {
        if !chain.iter().any(|known| ptr::eq(*known, next)) {
            chain.push(next);
        }
    }
    Ok(Language(chain))
}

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

pub fn ignored(fields: &Fields, language: &Language) -> Vec<String> {
    let used = kind(fields).map_or(&[][..], |kind| kind.fields);
    fields
        .iter()
        .filter(|(name, value)| {
            let known = COMMON.contains(&name.as_str()) || used.contains(&name.as_str());
            let bad_month = name.as_str() == "month" && truthy(value) && bib_month(value, language).is_empty();
            !known || bad_month
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn ambiguous(name: &str) -> bool {
    !name.contains(',') && compat::py_split(name).len() >= AMBIGUOUS_WORDS
}

fn ambiguity(name: &str) -> String {
    format!(
        "'{name}' has no comma, so it reads as given names and one surname; write 'Surname, Given' \
        for a person or put an institution in braces"
    )
}

pub fn warnings(fields: &Fields) -> Vec<String> {
    ["authors", "editors"]
        .iter()
        .flat_map(|key| names(fields.get(*key)))
        .filter_map(|name| match name {
            Name::Person(person) if ambiguous(&person) => Some(ambiguity(&person)),
            _ => None,
        })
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

fn year(fields: &Fields, language: &Language) -> String {
    let year = stripped(fields, "year", "");
    if year.is_empty() {
        language.word(Term::Other(OtherTerm::NoDate), TermForm::Short, false)
    } else {
        year
    }
}

pub fn in_text_citation(fields: &Fields, language: &Language) -> String {
    let authors: Vec<String> = names(fields.get("authors")).iter().map(surname).collect();
    let year = year(fields, language);
    let names = match authors.len() {
        0 => language.label(Term::Other(OtherTerm::Anonymous), TermForm::Long, false),
        1 => authors[0].clone(),
        2 => format!("{} & {}", authors[0], authors[1]),
        _ => format!(
            "{} {}",
            authors[0],
            language.word(Term::Other(OtherTerm::EtAl), TermForm::Long, false)
        ),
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

fn head(fields: &Fields, language: &Language) -> String {
    let authors = join_authors(&names(fields.get("authors")));
    let year = year(fields, language);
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

pub fn format_citation(fields: &Fields, language: &Language) -> String {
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
            let editor_part = if editors.is_empty() {
                String::new()
            } else {
                format!(
                    "{} {} ({}),",
                    language.label(Term::Other(OtherTerm::In), TermForm::Long, false),
                    join_editors(&editors),
                    language.label(
                        Term::NameVariable(NameVariable::Editor),
                        TermForm::Short,
                        editors.len() > 1
                    )
                )
            };
            let container = first(fields, &["container", "booktitle"]);
            let pages_label = language.word(Term::Locator(Locator::Page), TermForm::Short, true);
            let pages = parenthesized(&format!("{pages_label} "), &stripped(fields, "pages", ""));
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
                language.label(Term::Kind(Genre::Thesis), TermForm::Long, false)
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
        "report" => {
            let label = format!(
                "{} {} ",
                language.label(Term::Kind(Genre::Report), TermForm::Long, false),
                language.label(Term::NumberVariable(NumberVariable::Number), TermForm::Short, false)
            );
            join(&[
                italic(&title, &parenthesized(&label, &stripped(fields, "number", ""))),
                closed(&first(fields, &["institution", "publisher"])),
            ])
        }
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
    join(&[head(fields, language), body, link(fields)])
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

fn bib_rows(fields: &Fields, kind: &Kind, language: &Language) -> Vec<(&'static str, String)> {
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
            bib_month(fields.get("month").unwrap_or(&Value::String(String::new())), language),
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

pub fn bibtex_entry(fields: &Fields, language: &Language) -> String {
    let kind = kind(fields).unwrap_or(&KINDS[KINDS.len() - 1]);
    let key = stripped(fields, "key", "");
    let key = if key.is_empty() { bibtex_key(fields) } else { key };
    let lines = bib_rows(fields, kind, language)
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

pub fn bib_month(value: &Value, language: &Language) -> String {
    let raw = if truthy(value) { py_str(value) } else { String::new() };
    let lowered = py_strip(&raw).to_lowercase();
    let text = lowered.trim_end_matches('.');
    let index = if !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit()) {
        text.parse::<usize>()
            .ok()
            .filter(|number| (1..=BIB_MONTHS.len()).contains(number))
            .map(|number| number - 1)
    } else if text.is_empty() {
        None
    } else {
        language.month(text)
    };
    index.map_or_else(String::new, |index| BIB_MONTHS[index].to_string())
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
    let english = Language::english();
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
            if name == "month" && bib_month(&Value::String(value.to_string()), &english).is_empty() {
                issues.push(format!("{key}: month '{value}' is not a month number or name"));
            }
            if name == "author" || name == "editor" {
                let people = value.split(" and ").map(py_strip);
                for person in people.filter(|person| unbraced(person).is_none() && ambiguous(person)) {
                    issues.push(format!("{key}: {name} {}", ambiguity(person)));
                }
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

    fn english() -> Language {
        language("").expect("english")
    }

    fn apa(fields: &Fields) -> String {
        format_citation(fields, &english())
    }

    fn in_text(fields: &Fields) -> String {
        in_text_citation(fields, &english())
    }

    fn bib(fields: &Fields) -> String {
        bibtex_entry(fields, &english())
    }

    #[test]
    fn formats_articles_books_and_keys() {
        let article = fields(json!({
            "type": "article", "authors": ["Smith, John", "Lee, Ana"], "year": 2020, "title": "On something",
            "journal": "Journal of Things", "volume": 3, "issue": 2, "pages": "10-20", "doi": "10.1/x",
        }));
        let reference = apa(&article);
        assert!(
            reference.contains("Smith, J.")
                && reference.contains("(2020)")
                && reference.contains("https://doi.org/10.1/x")
        );
        assert_eq!(in_text(&article), "(Smith & Lee, 2020)");
        let book = fields(
            json!({"type": "book", "authors": ["Doe, Jane"], "year": 2019, "title": "A Book", "publisher": "Press"}),
        );
        assert_eq!(apa(&book), "Doe, J. (2019). *A Book*. Press.");
        let accented = fields(
            json!({"type": "article", "authors": ["Lefèvre, Jane"], "year": 2021, "title": "Thing", "journal": "Rev"}),
        );
        assert_eq!(bibtex_key(&accented), "lefevre2021");
        let entry = bib(&accented);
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
            assert_eq!(apa(&book), expected);
            assert_eq!(in_text(&book), "(Ministry of Education of Freedonia, 2016)");
            assert_eq!(bibtex_key(&book), "ministry2016");
            assert!(bib(&book).contains("author = {{Ministry of Education of Freedonia}}"));
        }
        let mixed = fields(
            json!({"type": "web", "authors": "Doe, Jane; {Food and Agriculture Organization}",
            "year": 2020, "title": "Data"}),
        );
        assert!(apa(&mixed).starts_with("Doe, J., & Food and Agriculture Organization. (2020)."));
    }

    #[test]
    fn punctuation_follows_apa() {
        let question = fields(json!({"type": "article", "authors": ["Doe, Jane"], "year": 2020,
            "title": "What to teach?", "journal": "Journal"}));
        assert_eq!(apa(&question), "Doe, J. (2020). What to teach? *Journal*.");
        let single = fields(json!({"type": "book", "authors": ["UNICEF"], "title": "Play"}));
        assert_eq!(apa(&single), "UNICEF. (n.d.). *Play*.");
        let untitled = fields(json!({"type": "book", "authors": ["Doe, Jane"], "year": 2020}));
        assert!(!apa(&untitled).contains("**"));
    }

    #[test]
    fn chapters_carry_their_editors_and_book() {
        let chapter = fields(
            json!({"type": "chapter", "authors": ["Doe, Jane"], "year": 2020, "title": "Chapter",
            "container": "Book", "editors": ["Roe, Mary", "Paul Poe"], "pages": "1-9", "publisher": "Press"}),
        );
        assert_eq!(
            apa(&chapter),
            "Doe, J. (2020). Chapter. In M. Roe & P. Poe (Eds.), *Book* (pp. 1-9). Press."
        );
        let entry = bib(&chapter);
        assert!(entry.starts_with("@incollection{doe2020,"));
        assert!(entry.contains("booktitle = {Book}") && entry.contains("editor = {Roe, Mary and Paul Poe}"));
        assert!(!entry.contains("journal"));
        let one = fields(json!({"type": "chapter", "title": "C", "container": "B", "editors": "Roe, Mary"}));
        assert!(apa(&one).contains("In M. Roe (Ed.), *B*."));
    }

    #[test]
    fn theses_and_reports_have_their_own_form() {
        let thesis = fields(
            json!({"type": "thesis", "authors": ["Doe, Jane"], "year": 2026, "title": "Thesis",
            "degree": "Doctoral dissertation", "institution": "University"}),
        );
        assert_eq!(
            apa(&thesis),
            "Doe, J. (2026). *Thesis* [Doctoral dissertation, University]."
        );
        let entry = bib(&thesis);
        assert!(entry.starts_with("@thesis{doe2026,") && entry.contains("type = {Doctoral dissertation}"));
        let plain = fields(json!({"type": "thesis", "title": "T", "publisher": "University"}));
        assert!(apa(&plain).contains("*T* [Thesis, University]."));
        let report = fields(
            json!({"type": "report", "authors": ["{Agency}"], "year": 2024, "title": "Survey",
            "number": 7, "publisher": "Agency"}),
        );
        assert_eq!(apa(&report), "Agency. (2024). *Survey* (Report No. 7). Agency.");
        assert!(bib(&report).contains("number = {7},\n  institution = {Agency}"));
        let online = fields(json!({"type": "online", "title": "Page", "site": "Site"}));
        assert!(bib(&online).starts_with("@misc{"));
    }

    #[test]
    fn special_characters_are_escaped_outside_links() {
        let entry = bib(&fields(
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
        assert_eq!(ignored(&article, &english()), ["month", "headers", "edition"]);
        assert!(bib(&article).contains("number = {3}"));
    }

    #[test]
    fn writes_only_years_and_months_a_strict_reader_accepts() {
        let dated = bib(&fields(
            json!({"type": "web", "authors": ["Doe, Jane"], "year": 2024, "month": "March", "title": "T"}),
        ));
        assert!(dated.contains("  year = {2024},\n  month = {mar}"));
        let undated = bib(&fields(
            json!({"type": "web", "authors": ["Doe, Jane"], "year": "n.d.", "month": "3", "title": "T"}),
        ));
        assert!(!undated.contains("year") && !undated.contains("month"));
        let month = |value: Value| bib_month(&value, &english());
        assert_eq!(
            (month(json!("12")), month(json!("Sept."))),
            ("dec".to_string(), "sep".to_string())
        );
        assert!(month(json!("13")).is_empty() && month(json!("ma")).is_empty());
    }

    #[test]
    fn the_language_comes_from_the_csl_locales() {
        let german = language("de").expect("german");
        let report = fields(json!({"type": "report", "authors": ["{Agency}"], "title": "Survey", "number": 7}));
        let chapter = fields(
            json!({"type": "chapter", "authors": ["Doe, Jane"], "year": 2020, "title": "C",
            "container": "B", "editors": ["Roe, Mary", "Poe, Paul"], "pages": "1-9"}),
        );
        let thesis = fields(json!({"type": "thesis", "title": "T", "institution": "University"}));
        assert_eq!(
            format_citation(&report, &german),
            "Agency. (o.\u{a0}J.). *Survey* (Bericht Nr. 7)."
        );
        assert_eq!(
            format_citation(&chapter, &german),
            "Doe, J. (2020). C. In M. Roe & P. Poe (Hrsg.), *B* (S. 1-9)."
        );
        assert_eq!(
            format_citation(&thesis, &german),
            "(o.\u{a0}J.). *T* [Abschlussarbeit, University]."
        );
        assert_eq!(
            in_text_citation(&fields(json!({"title": "T"})), &german),
            "(Ohne Autor, o.\u{a0}J.)"
        );
        let months = ["Juli", "Jul.", "Dezember", "Mär", "July", "13"].map(|month| bib_month(&json!(month), &german));
        assert_eq!(months, ["jul", "jul", "dec", "mar", "jul", ""]);
        let dated = fields(json!({"type": "web", "year": 2024, "month": "Juli", "title": "T"}));
        assert!(ignored(&dated, &english()) == ["month"] && ignored(&dated, &german).is_empty());
        assert!(bibtex_entry(&dated, &german).contains("month = {jul}"));
        assert!(language("de_AT").is_ok() && language("pt-BR").is_ok());
        assert!(language("xx-nowhere").is_err_and(|error| error.contains("unknown language 'xx-nowhere'")));
    }

    #[test]
    fn names_without_a_comma_and_three_words_are_flagged() {
        let book = fields(
            json!({"type": "chapter", "authors": ["Ministry of Education of Freedonia", "Jane Doe",
            "{Agency of Things}", "Doe, Jane Mary"], "editors": "Mary Ann Roe", "title": "T"}),
        );
        let flagged = warnings(&book);
        assert_eq!(flagged.len(), 2);
        assert!(flagged[0].starts_with("'Ministry of Education of Freedonia' has no comma"));
        assert!(flagged[1].starts_with("'Mary Ann Roe' has no comma"));
        let text = "@book{a2020,\n  author = {Ministry of Education of Freedonia and Doe, Jane},\n\
            editor = \"{Agency of Things} and Jane Doe\"\n}\n";
        assert_eq!(
            bib_issues(text),
            [format!(
                "a2020: author {}",
                ambiguity("Ministry of Education of Freedonia")
            )]
        );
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
