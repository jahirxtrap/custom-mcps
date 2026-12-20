use std::collections::HashSet;
use std::sync::LazyLock;

use compat::{PyText, py_strip, read_text, splitlines};
use fancy_regex::Regex;
use ruff_python_ast::statement_visitor::{StatementVisitor, walk_stmt};
use ruff_python_ast::{Expr, PythonVersion, Stmt};
use ruff_python_parser::{Mode, ParseOptions, parse_unchecked};
use ruff_text_size::Ranged;
use serde_json::{Map, Value, json};

use crate::analyze::{DETAIL_LIMIT, SUMMARY_LIMIT, fragments, tree, vendored};
use crate::lexer::literal_lines;
use crate::pytokenize;

const HASH_EXT: [&str; 3] = [".gd", ".sh", ".ps1"];
const SLASH_EXT: [&str; 21] = [
    ".java", ".kt", ".kts", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".rs", ".go", ".cs", ".dart", ".swift", ".c",
    ".h", ".cpp", ".hpp", ".css", ".scss", ".less",
];
const MARKUP_EXT: [&str; 3] = [".html", ".svelte", ".vue"];
const SQL_EXT: [&str; 1] = [".sql"];
const JS_EXT: [&str; 8] = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".svelte", ".vue"];
const MARKERS: [(&str, &str); 6] = [
    ("{/*", "slash"),
    ("/*", "slash"),
    ("//", "slash"),
    ("<!--", "markup"),
    ("--", "sql"),
    ("#", "hash"),
];
const GENERATED_HEADER: usize = 10;
const COMMENT_START: [&str; 8] = ["#", "//", "/*", "*", "<!--", "--", "\"\"\"", "'''"];
const COMPONENT: &str = "@component";
const STOP: [&str; 39] = [
    "the", "a", "an", "of", "to", "for", "and", "or", "in", "on", "its", "this", "that", "it", "is", "are", "be",
    "with", "by", "from", "as", "at", "one", "all", "every", "each", "into", "under", "over", "return", "returns",
    "get", "gets", "set", "sets", "given", "when", "if", "then",
];
const DOC_MARKERS: [&str; 5] = ["/**", "*/", "///", "//!", "##"];
const MATCH_PREFIX: usize = 4;
const CLIP: usize = 120;
const DOC_MAX: usize = 100;
pub const KINDS: [&str; 5] = ["comment", "doc_lines", "doc_long", "doc_repeats_name", "doc_rationale"];

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

static RAW_DIRECTIVE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)\A(?:#!|#\[|#requires|#region|#endregion|#(?:include|define|if|ifdef|ifndef|endif|else|elif|pragma|undef|error|import)\b|/// ?<reference|//go:|//line |//export |//nolint|// ?\+build|(?://|/\*)# sourceMappingURL|/\*!|<!DOCTYPE|<!--\s*\[if|<!\[endif|<!--\s*#|--sql\b)",
    )
});
const SPDX: &str = r"spdx-(?:license-identifier|filecopyrighttext):";
static TOOLS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        (
            "hash",
            r"noqa\b|type:|pragma\b|fmt:|pylint:|ruff:|mypy:|isort:|pyright:|pyre-|nosec\b|flake8:|pytype:|yapf:|autopep8:|codespell:|ty:|pyrefly:|shellcheck\b|gdlint|gdformat|warning-ignore|%%|-\*-|vim:|coding[:=]",
        ),
        (
            "slash",
            r"eslint|prettier-ignore|stylelint-|biome-ignore|oxlint|tslint:|jshint|deno-lint-ignore|deno-fmt-ignore|istanbul ignore|[cv]8 ignore|@ts-|@jsx|@vitest-environment|@jest-environment|@refresh|@flow\b|webpack\w+\s*:|@vite-ignore|svelte-ignore|noinspection|@formatter:|ktlint-|checkstyle:|nopmd|nosonar|nolint|clang-format|iwyu pragma|cppcheck-suppress|resharper |swiftlint:|swiftformat:|ignore:|ignore_for_file:|coverage:ignore|region\b|endregion\b|@license|@preserve",
        ),
        ("js", r"globals?\s|exported\s"),
        ("markup", r"svelte-ignore|prettier-ignore|eslint|htmlmin:"),
        (
            "sql",
            r"migrate:(?:up|down)|\+goose\s|\+migrate\s|liquibase formatted sql|changeset\s|rollback\b|precondition|atlas:|name:|noqa\b|sqlfluff:|squawk-ignore",
        ),
    ]
    .into_iter()
    .map(|(family, words)| (family, pattern(&format!(r"(?i)\A(?:{words}|{SPDX})"))))
    .collect()
});
static TYPE_TAG: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\A@(?:type|satisfies|typedef|callback|import|template|enum|jsx\w*|license|preserve|vitest-environment|jest-environment)\b",
    )
});
static SCRIPT_METADATA: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?m)^# /// [a-zA-Z0-9-]+$\s(?:^#(?:| .*)$\s)+^# ///$"));
static GENERATED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)@generated|do not edit|should not be edited|auto-?generated (?:file|code)\b"));
static GO_DECLARATION: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A(?:func|type|var|const|package)\b"));
static RATIONALE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?i)\b(?:because|so that|to avoid|in order to|due to|workaround|hack|todo|fixme)\b|note:")
});
static DECLARED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:class|interface|object|fun|fn|function|def|struct|enum|trait|type|record|val|var|let|const|mod|func)\s+([A-Za-z_]\w*)",
    )
});
static NAMED: LazyLock<Regex> = LazyLock::new(|| pattern(r"([A-Za-z_]\w*)\s*(?:\(|=|:|;)"));
static WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"[A-Z]?[a-z]+|[A-Z]+(?![a-z])"));
static DOC_WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"[A-Za-z]+"));

fn hit(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

fn words(regex: &Regex, text: &str) -> Vec<String> {
    regex
        .find_iter(text)
        .filter_map(Result::ok)
        .map(|found| found.as_str().to_lowercase())
        .collect()
}

pub fn families(suffix: &str) -> HashSet<&'static str> {
    let suffix = suffix.to_lowercase();
    let suffix = suffix.as_str();
    let js: &[&str] = if JS_EXT.contains(&suffix) { &["js"] } else { &[] };
    let base: &[&str] = match suffix {
        ".py" => &["python"],
        ".gd" => &["hash", "gddoc"],
        ".go" => &["slash", "godoc"],
        _ if HASH_EXT.contains(&suffix) => &["hash"],
        _ if SLASH_EXT.contains(&suffix) => &["slash"],
        _ if MARKUP_EXT.contains(&suffix) => &["markup", "slash"],
        _ if SQL_EXT.contains(&suffix) => &["sql", "slash"],
        _ => return HashSet::new(),
    };
    let only_base = matches!(suffix, ".py" | ".gd" | ".go") || HASH_EXT.contains(&suffix);
    base.iter()
        .chain(if only_base { &[][..] } else { js })
        .copied()
        .collect()
}

fn directive(stripped: &str, kinds: &HashSet<&str>) -> bool {
    if hit(&RAW_DIRECTIVE, stripped) {
        return true;
    }
    for (marker, family) in MARKERS {
        if stripped.starts_with(marker) && kinds.contains(family) {
            let body = py_strip(stripped[marker.len()..].trim_start_matches(['*', '!', ' ']));
            let checked: &[&str] = if family == "slash" && kinds.contains("js") {
                &["slash", "js"]
            } else {
                &[family]
            };
            return TOOLS
                .iter()
                .filter(|(name, _)| checked.contains(name))
                .any(|(_, regex)| hit(regex, body));
        }
    }
    false
}

fn generated(lines: &[&str]) -> bool {
    lines.iter().take(GENERATED_HEADER).any(|line| {
        let stripped = py_strip(line);
        COMMENT_START.iter().any(|start| stripped.starts_with(start)) && hit(&GENERATED, line)
    })
}

fn clip(text: &str) -> String {
    let text = py_strip(text);
    if text.chars().count() <= CLIP {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(CLIP - 1).collect::<String>())
    }
}

fn same_word(a: &str, b: &str) -> bool {
    a == b || (a.chars().count().min(b.chars().count()) >= MATCH_PREFIX && (a.starts_with(b) || b.starts_with(a)))
}

fn repeats_name(doc: &str, name: &str) -> bool {
    let identifier = words(&WORD, name);
    let content: Vec<String> = words(&DOC_WORD, doc)
        .into_iter()
        .filter(|word| !STOP.contains(&word.as_str()))
        .collect();
    !content.is_empty()
        && !identifier.is_empty()
        && content
            .iter()
            .all(|word| identifier.iter().any(|part| same_word(word, part)))
}

fn finding(line: usize, kind: &str, fields: Vec<(&str, Value)>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("line".into(), json!(line));
    map.insert("kind".into(), json!(kind));
    for (name, value) in fields {
        map.insert(name.into(), value);
    }
    map
}

fn doc_findings(content: &[String], line: usize, name: &str, source_line: &str) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    let text = clip(source_line);
    let joined = content.join(" ");
    if content.len() > 1 {
        out.push(finding(
            line,
            "doc_lines",
            vec![
                ("lines", json!(content.len())),
                ("name", json!(name)),
                ("text", json!(text)),
            ],
        ));
    } else if joined.chars().count() > DOC_MAX {
        let chars = joined.chars().count();
        out.push(finding(
            line,
            "doc_long",
            vec![("chars", json!(chars)), ("name", json!(name)), ("text", json!(text))],
        ));
    }
    if hit(&RATIONALE, &joined) {
        out.push(finding(
            line,
            "doc_rationale",
            vec![("name", json!(name)), ("text", json!(text))],
        ));
    }
    if !name.is_empty() && repeats_name(&joined, name) {
        out.push(finding(
            line,
            "doc_repeats_name",
            vec![("name", json!(name)), ("text", json!(text))],
        ));
    }
    out
}

fn declared_name(lines: &[&str], start: usize) -> String {
    for line in lines.iter().skip(start) {
        let stripped = py_strip(line);
        let declared = DECLARED.captures(stripped).ok().flatten();
        let closing = ["@", "}", ")", "]"].iter().any(|prefix| stripped.starts_with(prefix));
        if stripped.is_empty() || (closing && declared.is_none()) {
            continue;
        }
        let found = declared.or_else(|| NAMED.captures(stripped).ok().flatten());
        return found
            .and_then(|captures| captures.get(1))
            .map(|name| name.as_str().to_string())
            .unwrap_or_default();
    }
    String::new()
}

fn comment_blocks(numbers: &[usize], lines: &[&str]) -> Result<Vec<Map<String, Value>>, String> {
    let mut out: Vec<Map<String, Value>> = Vec::new();
    let mut previous_whole: Option<usize> = None;
    for number in numbers {
        let line = lines.get(number - 1).ok_or("list index out of range")?;
        let whole = line.py_lstrip().starts_with('#');
        if whole && previous_whole == Some(number - 1) {
            let last = out.last_mut().expect("a block to extend");
            let count = last["lines"].as_u64().unwrap_or(1) + 1;
            last.insert("lines".into(), json!(count));
        } else {
            out.push(finding(
                *number,
                "comment",
                vec![("lines", json!(1)), ("text", json!(clip(line)))],
            ));
        }
        previous_whole = whole.then_some(*number);
    }
    Ok(out)
}

fn metadata_lines(text: &str) -> HashSet<usize> {
    let mut covered = HashSet::new();
    for found in SCRIPT_METADATA.find_iter(text).filter_map(Result::ok) {
        let first = text[..found.start()].matches('\n').count() + 1;
        covered.extend(first..first + found.as_str().matches('\n').count() + 1);
    }
    covered
}

struct Definitions<'a> {
    found: Vec<(&'a [Stmt], String)>,
}

impl<'a> StatementVisitor<'a> for Definitions<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(def) if def.decorator_list.is_empty() => {
                self.found.push((&def.body, def.name.to_string()))
            }
            Stmt::ClassDef(def) if def.decorator_list.is_empty() => self.found.push((&def.body, def.name.to_string())),
            _ => {}
        }
        walk_stmt(self, stmt);
    }
}

fn docstring(body: &[Stmt]) -> Option<(String, usize)> {
    let Some(Stmt::Expr(statement)) = body.first() else {
        return None;
    };
    let Expr::StringLiteral(literal) = statement.value.as_ref() else {
        return None;
    };
    Some((literal.value.to_str().to_string(), statement.range().start().to_usize()))
}

fn python(text: &str, lines: &[&str]) -> Result<Vec<Map<String, Value>>, String> {
    let metadata = metadata_lines(text);
    let mut out = match pytokenize::comments(text) {
        Ok(found) => {
            let numbers: Vec<usize> = found
                .iter()
                .filter(|comment| {
                    !metadata.contains(&comment.line) && !directive(&comment.text, &HashSet::from(["hash"]))
                })
                .map(|comment| comment.line)
                .collect();
            comment_blocks(&numbers, lines)?
        }
        Err(()) => by_lines(lines, &HashSet::from(["hash"]), &vec![false; lines.len()]),
    };
    if text.contains('\0') {
        return Ok(out);
    }
    let options = ParseOptions::from(Mode::Module).with_target_version(PythonVersion::PY311);
    let parsed = parse_unchecked(text, options);
    if !parsed.errors().is_empty() || !parsed.unsupported_syntax_errors().is_empty() {
        return Ok(out);
    }
    let Some(module) = parsed.try_into_module() else {
        return Ok(out);
    };
    let mut definitions = Definitions {
        found: vec![(&module.syntax().body, String::new())],
    };
    for statement in &module.syntax().body {
        definitions.visit_stmt(statement);
    }
    for (body, name) in &definitions.found {
        let Some((doc, offset)) = docstring(body) else { continue };
        let line = text[..offset].matches('\n').count() + 1;
        let content: Vec<String> = splitlines(&doc)
            .into_iter()
            .map(py_strip)
            .filter(|item| !item.is_empty())
            .map(String::from)
            .collect();
        let source_line = lines.get(line - 1).ok_or("list index out of range")?;
        out.extend(doc_findings(&content, line, name, source_line));
    }
    out.sort_by_key(|item| item["line"].as_u64().unwrap_or(0));
    Ok(out)
}

fn block_end(lines: &[&str], start: usize, opener: usize, closer: &str) -> usize {
    let first = py_strip(lines[start]);
    if first.get(opener..).is_some_and(|rest| rest.contains(closer)) {
        return start;
    }
    (start + 1..lines.len())
        .find(|index| lines[*index].contains(closer))
        .unwrap_or(lines.len() - 1)
}

fn run(lines: &[&str], start: usize, prefix: &str) -> usize {
    let mut index = start;
    while index + 1 < lines.len() && py_strip(lines[index + 1]).starts_with(prefix) {
        index += 1;
    }
    index
}

fn doc_content(raw: &[&str]) -> Vec<String> {
    raw.iter()
        .filter_map(|item| {
            let mut stripped = py_strip(item).to_string();
            for marker in DOC_MARKERS {
                stripped = stripped.replace(marker, " ");
            }
            let cleaned = py_strip(py_strip(&stripped).trim_start_matches('*')).to_string();
            (!cleaned.is_empty()).then_some(cleaned)
        })
        .collect()
}

fn doc_prefix<'a>(stripped: &'a str, kinds: &HashSet<&str>) -> Option<&'a str> {
    if kinds.contains("slash") && (stripped.starts_with("///") || stripped.starts_with("//!")) {
        return Some(&stripped[..3]);
    }
    if kinds.contains("gddoc") && stripped.starts_with("##") {
        return Some("##");
    }
    None
}

fn comment_end(lines: &[&str], index: usize, stripped: &str, kinds: &HashSet<&str>) -> Option<usize> {
    if kinds.contains("slash") && stripped.starts_with("{/*") {
        return Some(block_end(lines, index, 3, "*/"));
    }
    if kinds.contains("slash") && stripped.starts_with("/*") {
        return Some(block_end(lines, index, 2, "*/"));
    }
    if kinds.contains("markup") && stripped.starts_with("<!--") {
        return Some(block_end(lines, index, 4, "-->"));
    }
    if kinds.contains("slash") && stripped.starts_with("//") {
        return Some(run(lines, index, "//"));
    }
    if kinds.contains("hash") && stripped.starts_with('#') {
        return Some(run(lines, index, "#"));
    }
    if kinds.contains("sql") && stripped.starts_with("--") {
        return Some(run(lines, index, "--"));
    }
    None
}

fn component_doc(lines: &[&str], index: usize, stripped: &str, kinds: &HashSet<&str>) -> Option<usize> {
    if !kinds.contains("markup") || !stripped.starts_with("<!--") {
        return None;
    }
    if !stripped[4..].py_lstrip().starts_with(COMPONENT) {
        return None;
    }
    Some(block_end(lines, index, 4, "-->"))
}

fn component_content(raw: &[&str]) -> Vec<String> {
    raw.iter()
        .map(|item| py_strip(&item.replace("<!--", " ").replace("-->", " ").replace(COMPONENT, " ")).to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

fn go_doc(lines: &[&str], index: usize, stripped: &str, kinds: &HashSet<&str>) -> Option<usize> {
    if !kinds.contains("godoc") || !stripped.starts_with("//") || stripped.starts_with("///") {
        return None;
    }
    let end = run(lines, index, "//");
    let following = lines.get(end + 1).map(|line| py_strip(line)).unwrap_or_default();
    hit(&GO_DECLARATION, following).then_some(end)
}

fn by_lines(lines: &[&str], kinds: &HashSet<&str>, literal: &[bool]) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let stripped = py_strip(lines[index]);
        if stripped.is_empty() || literal[index] || directive(stripped, kinds) {
            index += 1;
            continue;
        }
        let number = index + 1;
        if let Some(end) = component_doc(lines, index, stripped, kinds) {
            out.extend(doc_findings(
                &component_content(&lines[index..=end]),
                number,
                "",
                lines[index],
            ));
            index = end + 1;
            continue;
        }
        if let Some(end) = go_doc(lines, index, stripped, kinds) {
            let content: Vec<String> = lines[index..=end]
                .iter()
                .map(|line| py_strip(py_strip(line).get(2..).unwrap_or_default()).to_string())
                .filter(|line| !line.is_empty())
                .collect();
            out.extend(doc_findings(
                &content,
                number,
                &declared_name(lines, end + 1),
                lines[index],
            ));
            index = end + 1;
            continue;
        }
        let end = if kinds.contains("slash") && stripped.starts_with("/**") && !stripped.starts_with("/**/") {
            Some(block_end(lines, index, 3, "*/"))
        } else {
            doc_prefix(stripped, kinds).map(|prefix| run(lines, index, prefix))
        };
        if let Some(end) = end {
            let content = doc_content(&lines[index..=end]);
            if !(content.first().is_some_and(|first| hit(&TYPE_TAG, first))) {
                out.extend(doc_findings(
                    &content,
                    number,
                    &declared_name(lines, end + 1),
                    lines[index],
                ));
            }
            index = end + 1;
            continue;
        }
        let Some(end) = comment_end(lines, index, stripped, kinds) else {
            index += 1;
            continue;
        };
        out.push(finding(
            number,
            "comment",
            vec![("lines", json!(end - index + 1)), ("text", json!(clip(lines[index])))],
        ));
        index = end + 1;
    }
    out
}

pub fn review_text(text: &str, suffix: &str) -> Result<Vec<Map<String, Value>>, String> {
    let kinds = families(suffix);
    if kinds.is_empty() {
        return Ok(Vec::new());
    }
    let lines = splitlines(text);
    if generated(&lines) {
        return Ok(Vec::new());
    }
    if kinds.contains("python") {
        return python(text, &lines);
    }
    Ok(by_lines(&lines, &kinds, &literal_lines(text, &lines, suffix)))
}

pub fn find_comments(path: &str, exclude: &str, detail: bool) -> Result<Value, String> {
    let limit = if detail { DETAIL_LIMIT } else { SUMMARY_LIMIT };
    let fragments = fragments(exclude);
    let mut hits: Vec<(&str, Vec<Value>)> = KINDS.iter().map(|kind| (*kind, Vec::new())).collect();
    let mut scanned = 0;
    for entry in tree(path) {
        if !entry.path.is_file() || vendored(&entry.full, &fragments) || families(&entry.suffix).is_empty() {
            continue;
        }
        scanned += 1;
        for item in review_text(&read_text(&entry.path)?, &entry.suffix)? {
            let kind = item["kind"].as_str().unwrap_or_default().to_string();
            let mut row = Map::new();
            row.insert("file".into(), json!(entry.rel));
            row.extend(item);
            if let Some((_, list)) = hits.iter_mut().find(|(name, _)| *name == kind) {
                list.push(Value::Object(row));
            }
        }
    }
    let mut report = Map::new();
    report.insert("scanned_files".into(), json!(scanned));
    for (kind, items) in &hits {
        report.insert((*kind).into(), json!(items.iter().take(limit).collect::<Vec<_>>()));
    }
    for (kind, items) in &hits {
        report.insert(format!("{kind}_count"), json!(items.len()));
    }
    report.insert("detail".into(), json!(detail));
    report.insert(
        "note".into(),
        json!(
            "comment = a comment line or block, except what a tool reads: linter and type-checker pragmas in line or \
            block form, migration markers (dbmate, goose, sql-migrate, Liquibase, Atlas), PEP 723 script metadata, \
            JSDoc type annotations, shebangs, attributes, SPDX lines and source maps; doc_lines = a docstring over one \
            line; doc_long = a one-line docstring over 100 characters; doc_repeats_name = a docstring whose words are \
            all in the name it describes; doc_rationale = a docstring explaining why. A generated file (a header saying \
            do not edit, @generated) is not read. Python is read with its tokenizer and ast, the other \
            families (// and /* */, <!-- -->, --, #) by line; Go doc comments and Svelte @component blocks count as docstrings. The \
            docstring of a decorated definition is data for the decorator (a tool's or a route's description) and is \
            not checked. Lists are cut at the limit; the counts are complete; detail=true lists more."
        ),
    );
    Ok(Value::Object(report))
}
