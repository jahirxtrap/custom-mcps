use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use compat::{PyText, clip, file_name, py_join, py_path, read_text, relative_native, splitlines, suffix};
use fancy_regex::Regex;
use serde_json::{Map, Value, json};

use crate::analyze::{DETAIL_LIMIT, SUMMARY_LIMIT, fragments, skipped, vendored};

const EXTENSIONS: [&str; 19] = [
    ".py", ".sql", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".java", ".kt", ".kts", ".go", ".rs", ".cs",
    ".prisma", ".rb", ".php", ".dart", ".swift",
];
const MIGRATION_DIRS: [&str; 6] = [
    "migrations",
    "migration",
    "alembic",
    "versions",
    "migrate",
    "db_migrations",
];
const KINDS: [&str; 6] = [
    "truncating_pad",
    "two_digit_year",
    "short_identifier",
    "small_int",
    "fixed_batch",
    "count_next",
];
const UNREACHABLE_WIDTH: usize = 8;
const CONTEXT: usize = 12;
const TEXT_LIMIT: usize = 140;
const SMALL_CAPACITY: u64 = 32767;
const TINY_CAPACITY: u64 = 127;
const TYPE_WORDS: [&str; 49] = [
    "alter",
    "column",
    "type",
    "add",
    "varchar",
    "string",
    "charfield",
    "char",
    "character",
    "varying",
    "mapped",
    "mapped_column",
    "models",
    "sa",
    "db",
    "str",
    "if",
    "not",
    "exists",
    "table",
    "max_length",
    "field",
    "optional",
    "nullable",
    "true",
    "false",
    "none",
    "default",
    "constr",
    "annotated",
    "self",
    "create",
    "smallint",
    "tinyint",
    "smallinteger",
    "int2",
    "int16",
    "integer",
    "int",
    "declare",
    "const",
    "let",
    "var",
    "val",
    "public",
    "private",
    "short",
    "unsigned",
    "null",
];

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

static OUTSIDE: LazyLock<[(&str, Regex, u64); 4]> = LazyLock::new(|| {
    [
        (
            "people's names, emails and user names",
            pattern(
                r"(?i)e_?mail|user_?name|handle|login|(?:customer|contact|client|profile|sender|recipient|user|display)_?(?:full_|first_|last_)?name",
            ),
            255,
        ),
        (
            "any *_id stored as text, which another system issued",
            pattern(r"(?i)external|(?:^|_)id$|_id_"),
            64,
        ),
        ("phones", pattern(r"(?i)phone|mobile|cellular"), 32),
        (
            "ticket, invoice and order numbers",
            pattern(
                r"(?i)ticket_?(?:number|no|code)|folio|invoice_?(?:number|no)|order_?(?:number|no)|serial|tracking",
            ),
            32,
        ),
    ]
});
static NOT_ISSUED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)tax|vat|national|passport|document|_(?:type|kind|status)$"));
static RANDOM_BOUND: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)random\(\)\s*\*\s*(\d+)"));
static LITERAL: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\A(?:'[^']*'|"[^"]*"|\d+)(?=\n?\z)"#));
static EXERCISE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)(?:^|[\\/_.-])(?:tests?|specs?|fixtures?|seeds?|seeder|seeding|smoke|mocks?|stubs?|e2e)(?:$|[\\/_.-])",
    )
});
static SELECT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bSELECT\b"));
static GROWING: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?:^|_)(?:count|counter|total|seq|sequence|number|num|qty|quantity|amount|size|length|views|hits|attempts|retries|id)(?:$|_)|(?:Count|Counter|Total|Number|Id)$",
    )
});
static PAD: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(?:lpad|rpad)\s*\(\s*([^,]{1,80}?)\s*,\s*(\d+)\s*(?:,\s*'([^']*)')?\s*\)"));
static TO_CHAR: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\bto_char\s*\(\s*([^,]{1,80}?)\s*,\s*'(?:FM)?([09]{2,})'"));
static YEAR_MOD: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)(?:\b\w*(?:year|yr)\w*|EXTRACT\s*\(\s*YEAR[^)]*\)(?:\s*::\s*\w+)?)\s*%\s*100\b"));
static YEAR_SHORT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"\bto_char\s*\([^,]+,\s*'[^']*(?<!Y)YY(?!Y)|strftime\(\s*['"][^'"]*%y"#));
static ID_WORDS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)number|code|ticket|folio|serial|seq|counter|ref|invoice"));
static SMALL: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\b(SMALLINT|TINYINT|SmallInteger|SmallAutoField|smallint|tinyint|int2|Int16|SmallInt)\b")
});
static VARCHAR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:VARCHAR|varchar|VarChar|CHARACTER VARYING|character varying|String|CharField|Char)\s*\(\s*(?:max_length\s*=\s*)?(\d+)\s*\)|\bmax_length\s*=\s*(\d+)",
    )
});
static WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b([A-Za-z_][A-Za-z0-9_]*)\b"));
static LIMIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bLIMIT\s+(\d+)\b(?!\s*OFFSET)"));
static PAGED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\bOFFSET\b|:after|after_key|cursor|>\s*:\w+|\bkeyset\b"));
static JOB: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?<![a-z])(?:daemons?|workers?|jobs?|cron|schedul\w*|tasks?|sweep\w*|cleanup|purge\w*|expir\w*|timeouts?|poll\w*|consumers?|queues?|batch\w*|pending|reminders?|retry|retries|sync|ticks?|periodic|background)(?![a-z])",
    )
});
static CAMEL: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?<=[a-z0-9])(?=[A-Z])"));
static COUNT_NEXT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\bCOUNT\s*\(\s*\*?\s*\w*\s*\)\s*\+\s*1\b|\.count\(\s*\)\s*\+\s*1\b"));
static DEF: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\A(?:\s*(?:async\s+)?def\s+(\w+)|\s*(?:export\s+)?(?:async\s+)?function\s+(\w+)|\s*fun\s+(\w+))")
});
static ROLLBACK: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)(?:^|_)(?:down|downgrade|rollback|revert)(?:_|$)|^(?:down|downgrade|rollback)"));
static FUNCTION_DEF: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)\bCREATE\s+(?:OR\s+REPLACE\s+)?FUNCTION\s+(?:[\w{}"]+\.)?"?(\w+)"#));
static FUNCTION_END: LazyLock<Regex> = LazyLock::new(|| pattern(r"\$\w*\$\s*;|\bLANGUAGE\s+\w+\s*;"));
static TABLE_DEF: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)\b(?:CREATE\s+TABLE(?:\s+IF\s+NOT\s+EXISTS)?|ALTER\s+TABLE(?:\s+IF\s+EXISTS)?(?:\s+ONLY)?)\s+(?:[\w{}"]+\.)?"?(\w+)"#,
    )
});
static COLUMN_DEF: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)\bALTER\s+COLUMN\s+"?(\w+)"?\s+(?:SET\s+DATA\s+)?TYPE\b|\bADD\s+COLUMN\s+(?:IF\s+NOT\s+EXISTS\s+)?"?(\w+)|^\s*"?(\w+)"?\s+(?:VARCHAR|CHARACTER\s+VARYING|TEXT|CHAR|SMALLINT|INTEGER|BIGINT|NUMERIC|INT)\b"#,
    )
});
static VERSION: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A(\d[\d_]*)"));
static DROP_TABLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)\bDROP\s+TABLE\s+(?:IF\s+EXISTS\s+)?(?:[\w{}"]+\.)?"?(\w+)"#));

type Key = Vec<String>;
type Position = (u128, String, usize);
type Collected = (Map<String, Value>, Option<Key>, Option<Position>);

pub fn floors() -> String {
    OUTSIDE
        .iter()
        .map(|(label, _, floor)| format!("{label} {floor}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn hit(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

fn digits(width: usize) -> u64 {
    10u64.pow(width as u32) - 1
}

fn exact_number(digits_text: &str) -> Value {
    let trimmed = digits_text.trim_start_matches('0');
    serde_json::from_str(if trimmed.is_empty() { "0" } else { trimmed }).unwrap_or(Value::Null)
}

fn parse_big(digits_text: &str) -> Option<u128> {
    digits_text.parse().ok()
}

fn is_job(name: &str) -> bool {
    hit(&JOB, &CAMEL.replace_all(name, "_").to_lowercase())
}

fn column(line: &str, start: usize) -> String {
    WORD.captures_iter(&line[..start])
        .filter_map(Result::ok)
        .filter_map(|captures| captures.get(1).map(|name| name.as_str().to_string()))
        .filter(|name| !TYPE_WORDS.contains(&name.to_lowercase().as_str()))
        .last()
        .unwrap_or_default()
}

fn guarded(line: &str, width: usize) -> bool {
    let bound = format!(
        r"(?:<\s*1{zeros}\b|<=\s*{nines}\b|BETWEEN\s+\d+\s+AND\s+{nines}\b)",
        zeros = "0".repeat(width),
        nines = "9".repeat(width)
    );
    Regex::new(&format!(r"(?i)\bCASE\s+WHEN\b.*{bound}")).is_ok_and(|regex| hit(&regex, line))
}

fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(listing) = fs::read_dir(folder) else { return };
    let children: Vec<fs::DirEntry> = listing.filter_map(Result::ok).collect();
    let mut folders = Vec::new();
    for entry in &children {
        let path = entry.path();
        if path.is_dir() {
            if !entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                folders.push((entry.file_name().to_string_lossy().into_owned(), path));
            }
        } else {
            found.push(path);
        }
    }
    for (name, path) in folders {
        if !skipped(&name) {
            walk(&path, found);
        }
    }
}

fn files(base: &Path) -> Vec<PathBuf> {
    if base.is_file() {
        return vec![base.to_path_buf()];
    }
    let mut found = Vec::new();
    walk(base, &mut found);
    found
}

fn version(name: &str) -> u128 {
    VERSION
        .captures(name)
        .ok()
        .flatten()
        .and_then(|found| found.get(1))
        .and_then(|value| value.as_str().replace('_', "").parse().ok())
        .unwrap_or(0)
}

struct Finding {
    line: usize,
    kind: &'static str,
    text: String,
    key: Option<Key>,
    extra: Vec<(&'static str, Value)>,
}

struct Scanner<'a> {
    lines: &'a [&'a str],
    found: Vec<Finding>,
    definitions: Vec<(Key, usize)>,
    sql_function: String,
    table: String,
}

impl Scanner<'_> {
    fn add(&mut self, kind: &'static str, number: usize, extra: Vec<(&'static str, Value)>) {
        let column = extra
            .iter()
            .find(|(name, _)| *name == "column")
            .and_then(|(_, value)| value.as_str());
        let key = if !self.sql_function.is_empty() {
            Some(vec!["function".to_string(), self.sql_function.to_lowercase()])
        } else {
            match column {
                Some(column) if !column.is_empty() && !self.table.is_empty() => Some(vec![
                    "column".to_string(),
                    self.table.to_lowercase(),
                    column.to_lowercase(),
                ]),
                _ => None,
            }
        };
        let text = clip(self.lines[number - 1].py_strip(), TEXT_LIMIT);
        self.found.push(Finding {
            line: number,
            kind,
            text,
            key,
            extra,
        });
    }
}

fn scan(lines: &[&str], path: &str) -> (Vec<Finding>, Vec<(Key, usize)>) {
    let mut scanner = Scanner {
        lines,
        found: Vec::new(),
        definitions: Vec::new(),
        sql_function: String::new(),
        table: String::new(),
    };
    let mut function = String::new();
    let job_file = is_job(path);
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        if let Ok(Some(declared)) = DEF.captures(line) {
            function = (1..=3)
                .find_map(|group| declared.get(group))
                .map(|name| name.as_str().to_string())
                .unwrap_or_default();
        }
        if !function.is_empty() && hit(&ROLLBACK, &function) {
            continue;
        }
        if let Ok(Some(created)) = FUNCTION_DEF.captures(line) {
            scanner.sql_function = created.get(1).map(|name| name.as_str().to_string()).unwrap_or_default();
            scanner
                .definitions
                .push((vec!["function".into(), scanner.sql_function.to_lowercase()], number));
        }
        if let Ok(Some(named)) = TABLE_DEF.captures(line) {
            scanner.table = named.get(1).map(|name| name.as_str().to_string()).unwrap_or_default();
        }
        if let Ok(Some(dropped)) = DROP_TABLE.captures(line) {
            let name = dropped
                .get(1)
                .map(|name| name.as_str().to_lowercase())
                .unwrap_or_default();
            scanner.definitions.push((vec!["drop".into(), name], number));
        }
        if let Ok(Some(defined)) = COLUMN_DEF.captures(line)
            && !scanner.table.is_empty()
            && scanner.sql_function.is_empty()
        {
            let name = (1..=3)
                .find_map(|group| defined.get(group))
                .map(|name| name.as_str().to_lowercase())
                .unwrap_or_default();
            scanner
                .definitions
                .push((vec!["column".into(), scanner.table.to_lowercase(), name], number));
        }
        for found in PAD.captures_iter(line).filter_map(Result::ok) {
            let inner = found.get(1).map(|value| value.as_str()).unwrap_or_default();
            let width_text = found.get(2).map(|value| value.as_str()).unwrap_or_default();
            let width = parse_big(width_text)
                .filter(|width| *width <= UNREACHABLE_WIDTH as u128)
                .map(|width| width as usize);
            let Some(width) = width else { continue };
            let bounded = RANDOM_BOUND
                .captures(inner)
                .ok()
                .flatten()
                .and_then(|bound| bound.get(1))
                .is_some_and(|bound| parse_big(bound.as_str()).is_some_and(|value| value <= 10u128.pow(width as u32)));
            let growing = !hit(&LITERAL, inner);
            let fill = found.get(3).map(|value| value.as_str());
            if matches!(fill, None | Some("0") | Some(" ")) && !bounded && growing && !guarded(line, width) {
                scanner.add("truncating_pad", number, vec![("capacity", json!(digits(width)))]);
            }
        }
        for found in TO_CHAR.captures_iter(line).filter_map(Result::ok) {
            let width = found.get(2).map(|value| value.as_str().len()).unwrap_or_default();
            let inner = found.get(1).map(|value| value.as_str()).unwrap_or_default();
            if width <= UNREACHABLE_WIDTH && !hit(&LITERAL, inner) {
                scanner.add("truncating_pad", number, vec![("capacity", json!(digits(width)))]);
            }
        }
        if hit(&YEAR_MOD, line) || (hit(&YEAR_SHORT, line) && hit(&ID_WORDS, line)) {
            scanner.add("two_digit_year", number, vec![("capacity", json!("year 2099"))]);
        }
        for found in VARCHAR.captures_iter(line).filter_map(Result::ok) {
            let size_text = found
                .get(1)
                .or_else(|| found.get(2))
                .map(|value| value.as_str())
                .unwrap_or_default();
            let start = found.get(0).map(|whole| whole.start()).unwrap_or_default();
            let name = column(line, start);
            let floor = OUTSIDE
                .iter()
                .find(|(_, regex, _)| hit(regex, &name))
                .map(|(_, _, floor)| *floor)
                .unwrap_or(0);
            let below = parse_big(size_text).is_some_and(|size| size < floor as u128);
            if below && !hit(&NOT_ISSUED, &name) {
                scanner.add(
                    "short_identifier",
                    number,
                    vec![("column", json!(name)), ("capacity", exact_number(size_text))],
                );
            }
        }
        for found in SMALL.captures_iter(line).filter_map(Result::ok) {
            let start = found.get(0).map(|whole| whole.start()).unwrap_or_default();
            let name = column(line, start);
            if !name.is_empty() && hit(&GROWING, &name) {
                let tiny = found
                    .get(1)
                    .is_some_and(|kind| kind.as_str().eq_ignore_ascii_case("tinyint"));
                let capacity = if tiny { TINY_CAPACITY } else { SMALL_CAPACITY };
                scanner.add(
                    "small_int",
                    number,
                    vec![("column", json!(name)), ("capacity", json!(capacity))],
                );
            }
        }
        for found in LIMIT.captures_iter(line).filter_map(Result::ok) {
            let size_text = found.get(1).map(|value| value.as_str()).unwrap_or_default();
            let window = lines[number.saturating_sub(CONTEXT)..(number + 3).min(lines.len())].join("\n");
            let above_one = parse_big(size_text).is_none_or(|size| size > 1);
            if above_one && (job_file || is_job(&function)) && !hit(&PAGED, &window) {
                scanner.add(
                    "fixed_batch",
                    number,
                    vec![("capacity", exact_number(size_text)), ("function", json!(function))],
                );
            }
        }
        if hit(&COUNT_NEXT, line) && hit(&SELECT, &lines[number.saturating_sub(3)..number].join("\n")) {
            scanner.add("count_next", number, Vec::new());
        }
        if !scanner.sql_function.is_empty() && hit(&FUNCTION_END, line) {
            scanner.sql_function.clear();
        }
    }
    (scanner.found, scanner.definitions)
}

pub fn find_limits(path: &str, exclude: &str, detail: bool) -> Result<Value, String> {
    let base = Path::new(path);
    let limit = if detail { DETAIL_LIMIT } else { SUMMARY_LIMIT };
    let fragments = fragments(exclude);
    let is_dir = base.is_dir();
    let mut collected: Vec<Collected> = Vec::new();
    let mut latest: HashMap<Key, Position> = HashMap::new();
    let mut scanned = 0;
    for file in files(base) {
        let name = file_name(&file);
        if !EXTENSIONS.contains(&suffix(&name).to_lowercase().as_str()) {
            continue;
        }
        let rel = if is_dir {
            relative_native(&file, base)
        } else {
            py_path(path)
        };
        let full = if is_dir { py_join(path, &rel) } else { py_path(path) };
        if vendored(&full, &fragments) || hit(&EXERCISE, &rel) {
            continue;
        }
        scanned += 1;
        let parts: Vec<&str> = rel.split(['/', '\\']).collect();
        let migration = parts[..parts.len() - 1]
            .iter()
            .any(|part| MIGRATION_DIRS.contains(&part.to_lowercase().as_str()));
        let text = read_text(&file)?;
        let lines = splitlines(&text);
        let (found, definitions) = scan(&lines, &rel);
        let file_version = version(&name);
        for finding in found {
            let mut entry = Map::new();
            entry.insert("file".into(), json!(rel));
            if migration {
                entry.insert("migration".into(), json!(true));
            }
            entry.insert("line".into(), json!(finding.line));
            entry.insert("kind".into(), json!(finding.kind));
            entry.insert("text".into(), json!(finding.text));
            for (name, value) in finding.extra {
                entry.insert(name.into(), value);
            }
            let position = migration.then(|| (file_version, rel.clone(), finding.line));
            collected.push((entry, finding.key, position));
        }
        if migration {
            for (key, number) in definitions {
                let position = (file_version, rel.clone(), number);
                let newer = latest
                    .get(&key)
                    .is_none_or(|current| (position.0, position.2) > (current.0, current.2));
                if newer {
                    latest.insert(key, position);
                }
            }
        }
    }
    let mut hits: Vec<(&str, Vec<Value>)> = KINDS.iter().map(|kind| (*kind, Vec::new())).collect();
    let (mut superseded, mut one_off) = (0, 0);
    for (entry, key, position) in collected {
        if position.is_some() && key.is_none() && !entry.contains_key("column") {
            one_off += 1;
            continue;
        }
        let mut candidates: Vec<Option<&Position>> = Vec::new();
        if let (Some(key), Some(_)) = (&key, &position) {
            candidates.push(latest.get(key));
            if key[0] == "column" {
                candidates.push(latest.get(&vec!["drop".to_string(), key[1].clone()]));
            }
        }
        let replaced = position.as_ref().is_some_and(|position| {
            candidates
                .iter()
                .flatten()
                .any(|newer| newer.0 > position.0 || (newer.1 == position.1 && newer.2 > position.2))
        });
        if replaced {
            superseded += 1;
            continue;
        }
        let kind = entry["kind"].as_str().unwrap_or_default().to_string();
        if let Some((_, list)) = hits.iter_mut().find(|(name, _)| *name == kind) {
            list.push(Value::Object(entry));
        }
    }
    let in_migrations = hits
        .iter()
        .flat_map(|(_, items)| items)
        .filter(|item| item.get("migration").is_some())
        .count();
    let total: usize = hits.iter().map(|(_, items)| items.len()).sum();
    let mut report = Map::new();
    report.insert("scanned_files".into(), json!(scanned));
    for (kind, items) in &hits {
        report.insert((*kind).into(), json!(items.iter().take(limit).collect::<Vec<_>>()));
    }
    for (kind, items) in &hits {
        report.insert(format!("{kind}_count"), json!(items.len()));
    }
    report.insert("in_code".into(), json!(total - in_migrations));
    report.insert("in_migrations".into(), json!(in_migrations));
    report.insert("superseded".into(), json!(superseded));
    report.insert("one_off".into(), json!(one_off));
    report.insert("detail".into(), json!(detail));
    report.insert("note".into(), json!(format!(
        "Places to look, not verdicts. truncating_pad = lpad/rpad/to_char to a fixed width, which cuts a longer value \
        instead of growing (a CASE that keeps the value under the width clears it); two_digit_year = a year reduced to \
        two digits (% 100, YY), which wraps in 2100; short_identifier = a length cap on a value that comes from outside \
        or keeps growing, under its realistic floor ({}); small_int = a 16-bit or 8-bit integer on a counter, total or \
        id; fixed_batch = a LIMIT in a job or daemon with no paging, which handles only the first N rows each run; \
        count_next = the next number taken from COUNT(*) + 1, which repeats once a row is deleted. Hits in migrations \
        are marked: a later migration may have changed them in a way a scan cannot follow (a loop, dynamic SQL), so \
        check the live schema. Not counted: definitions a later migration redefines (superseded), data statements a \
        migration ran once (one_off), rollback functions, tests, seeds and fixtures, pads of a constant, and capacities \
        of a billion and up. Lists are cut at the limit; the counts are complete; detail=true lists more. What to do \
        with each: conventions('limits').",
        floors()
    )));
    Ok(Value::Object(report))
}
