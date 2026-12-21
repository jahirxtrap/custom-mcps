use std::collections::HashSet;
use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use compat::{path_text, py_str, py_strip};
use fancy_regex::Regex;
use indexmap::IndexMap;
use pyworker::Answer;
use ruff_python_ast::{Expr, PythonVersion, Stmt};
use ruff_python_parser::{Mode, ParseOptions, parse_unchecked};
use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::WORKER;
use crate::assets::{
    APA_CSL_README, BIB_HEADER, CITATION_APA, CONCEPT_MAP_EXAMPLE, INDEX_TEMPLATE, KNOWLEDGE_TEMPLATE, MEMORY_LOG,
    MEMORY_PROFILE, PAPER_APA7_TYP, REQUIREMENTS, TOOLS_PATHS, TOOLS_README, VISUAL_GUIDE, WORKS_README,
    WORKSPACE_CLAUDE, WRITING_RULES,
};
use crate::cite::{
    Fields, bib_issues, bib_keys, bibtex_entry, bibtex_key, check, ignored, language, unique_key, warnings,
};
use crate::normalize::{PAGE_BREAK, normalize_extracted};
use crate::re::{captures, pattern};

const PLAINTEXT: &[&str] = &["md", "markdown", "txt"];
const PANDOC: &[&str] = &["docx", "odt", "rtf", "html", "htm", "epub", "tex"];
const WORK_FOLDERS: &[&str] = &["documents", "slides"];
const OUT: &str = "out";
const LIBRARY: &str = "library";
const TAB_SIZE: usize = 8;
const SUMMARY_CHARS: usize = 120;

static NOT_SLUG: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^a-z0-9]+"));
static FRONTMATTER: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)\A---\n(.*?)\n---"));
static ENTRY_START: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^@"));

fn slug(name: &str) -> String {
    let ascii: String = name.nfkd().filter(char::is_ascii).collect();
    let lowered = py_strip(&ascii).to_lowercase();
    let replaced = NOT_SLUG.replace_all(&lowered, "-");
    let norm = replaced.trim_matches('-');
    if norm.is_empty() { "area".into() } else { norm.into() }
}

fn suffix_of(path: &Path) -> String {
    compat::suffix(&compat::file_name(path))
        .to_lowercase()
        .trim_start_matches('.')
        .to_string()
}

fn stem_of(path: &Path) -> String {
    compat::stem(&compat::file_name(path)).to_string()
}

fn io_error(path: &Path, error: std::io::Error) -> String {
    format!("{}: {error}", path_text(path))
}

fn write_if_absent(path: &Path, content: &str) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    fs::write(path, content).map_err(|error| io_error(path, error))?;
    Ok(true)
}

fn make_dirs(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| io_error(path, error))
}

fn append(path: &Path, text: &str) -> Result<(), String> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .and_then(|mut handle| handle.write_all(text.as_bytes()))
        .map_err(|error| io_error(path, error))
}

fn read_strict(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| io_error(path, error))?;
    let text = String::from_utf8(bytes).map_err(|error| format!("{}: {error}", path_text(path)))?;
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

fn copy_with_times(source: &Path, destination: &Path) -> Result<(), String> {
    fs::copy(source, destination).map_err(|error| io_error(source, error))?;
    let metadata = fs::metadata(source).map_err(|error| io_error(source, error))?;
    let mut times = FileTimes::new();
    if let Ok(modified) = metadata.modified() {
        times = times.set_modified(modified);
    }
    if let Ok(accessed) = metadata.accessed() {
        times = times.set_accessed(accessed);
    }
    File::options()
        .write(true)
        .open(destination)
        .and_then(|file| file.set_times(times))
        .map_err(|error| io_error(destination, error))
}

fn pandoc(source: &Path, media: &Path, out: &Path) -> bool {
    Command::new("pandoc")
        .arg(path_text(source))
        .args(["-t", "gfm", "--wrap=none"])
        .arg(format!("--extract-media={}", path_text(media)))
        .arg("-o")
        .arg(path_text(out))
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|done| done.status.success())
}

fn to_markdown(source: &Path, key: &str, md_dir: &Path) -> Result<Option<String>, String> {
    make_dirs(md_dir)?;
    let ext = suffix_of(source);
    let out = md_dir.join(format!("{key}.md"));
    if PLAINTEXT.contains(&ext.as_str()) {
        fs::write(&out, compat::read_text(source)?).map_err(|error| io_error(&out, error))?;
        return Ok(Some(path_text(&out)));
    }
    if ext == "pdf" {
        let extracted = match pyworker::call(WORKER, "pdf_pages", json!({"path": path_text(source)}))? {
            Answer::Done(pages) => pages
                .as_array()
                .into_iter()
                .flatten()
                .map(py_str)
                .collect::<Vec<_>>()
                .join(PAGE_BREAK),
            Answer::Raised { kind, .. } if kind == "PdfiumError" => return Ok(None),
            Answer::Raised { message, .. } => return Err(message),
        };
        fs::write(&out, normalize_extracted(&extracted)).map_err(|error| io_error(&out, error))?;
        return Ok(Some(path_text(&out)));
    }
    if PANDOC.contains(&ext.as_str())
        && compat::which("pandoc").is_some()
        && pandoc(source, &md_dir.join(format!("media-{key}")), &out)
    {
        return Ok(Some(path_text(&out)));
    }
    Ok(None)
}

fn create_area(root: &Path, name: &str) -> Result<String, String> {
    let slug = slug(name);
    let base = root.join("areas").join(&slug);
    for folder in ["sources", "md", "images"] {
        make_dirs(&base.join(LIBRARY).join(folder))?;
    }
    make_dirs(&base.join(OUT))?;
    write_if_absent(&base.join("knowledge.md"), &KNOWLEDGE_TEMPLATE.replace("{area}", name))?;
    write_if_absent(&base.join("references.bib"), &BIB_HEADER.replace("{area}", name))?;
    write_if_absent(
        &base.join(LIBRARY).join("INDEX.md"),
        &INDEX_TEMPLATE.replace("{area}", name),
    )?;
    Ok(slug)
}

pub fn workspace_init(path: &str, areas: &[String]) -> Result<Value, String> {
    let root = PathBuf::from(path);
    for name in ["conventions", "styles", "memory/works", "areas", "templates", "tools"] {
        make_dirs(&root.join(name))?;
    }
    let writing = format!("{WRITING_RULES}\n\n{VISUAL_GUIDE}");
    let files: [(&str, &str); 12] = [
        ("CLAUDE.md", WORKSPACE_CLAUDE),
        ("conventions/writing-rules.md", &writing),
        ("conventions/citation-apa.md", CITATION_APA),
        ("styles/README.md", APA_CSL_README),
        ("memory/profile.md", MEMORY_PROFILE),
        ("memory/log.md", MEMORY_LOG),
        ("memory/works/README.md", WORKS_README),
        ("templates/paper-apa7.typ", PAPER_APA7_TYP),
        ("templates/concept-map-example.json", CONCEPT_MAP_EXAMPLE),
        ("tools/README.md", TOOLS_README),
        ("tools/paths.py", TOOLS_PATHS),
        ("requirements.txt", REQUIREMENTS),
    ];
    let mut created = Vec::new();
    for (name, content) in files {
        let file = root.join(name);
        if write_if_absent(&file, content)? {
            created.push(compat::relative_native(&file, &root));
        }
    }
    let slugs = areas
        .iter()
        .map(|name| create_area(&root, name))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"workspace": path_text(&root), "created": created, "areas": slugs}))
}

pub fn area_add(path: &str, name: &str) -> Result<Value, String> {
    let root = PathBuf::from(path);
    if !root.join("areas").exists() {
        return Err("not a study workspace (missing areas/); run workspace_init first".into());
    }
    Ok(json!({"workspace": path_text(&root), "area": create_area(&root, name)?}))
}

fn field_text(data: &Fields, key: &str) -> String {
    data.get(key).map(py_str).unwrap_or_default()
}

pub fn reference_add(path: &str, area: &str, fields: Fields, file: &str, code: &str) -> Result<Value, String> {
    let root = PathBuf::from(path);
    let slug = slug(area);
    let base = root.join("areas").join(&slug);
    if !base.exists() {
        return Err(format!("area '{slug}' not found; add it with area_add"));
    }
    let bib = base.join("references.bib");
    let existing = if bib.exists() {
        read_strict(&bib)?
    } else {
        String::new()
    };
    check(&fields)?;
    let language = language(code)?;
    let mut data = fields;
    let given = py_strip(&field_text(&data, "key")).to_string();
    let taken: HashSet<String> = bib_keys(&existing).into_iter().collect();
    let key = unique_key(&if given.is_empty() { bibtex_key(&data) } else { given }, &taken);
    data.insert("key".into(), json!(key));
    let entry = bibtex_entry(&data, &language);
    let prefix = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    append(&bib, &format!("{prefix}{entry}\n"))?;

    let mut source_copied = None;
    let mut markdown = None;
    if !file.is_empty() {
        let source = PathBuf::from(file);
        if source.exists() {
            let destination = base.join(LIBRARY).join("sources").join(compat::file_name(&source));
            copy_with_times(&source, &destination)?;
            source_copied = Some(path_text(&destination));
            markdown = to_markdown(&source, &key, &base.join(LIBRARY).join("md"))?;
        }
    }

    let title = py_strip(&field_text(&data, "title")).to_string();
    let summary_value = data
        .get("summary")
        .or_else(|| data.get("abstract"))
        .map(py_str)
        .unwrap_or_default();
    let summary: String = py_strip(&summary_value)
        .replace('\n', " ")
        .chars()
        .take(SUMMARY_CHARS)
        .collect();
    let md_cell = if markdown.is_some() {
        format!("md/{key}.md")
    } else {
        String::new()
    };
    let row = format!(
        "| {key} | {title} | {} | {md_cell} | {summary} |\n",
        field_text(&data, "type")
    );
    append(&base.join(LIBRARY).join("INDEX.md"), &row)?;

    Ok(json!({
        "area": slug,
        "key": key,
        "bibtex": entry,
        "ignored": ignored(&data, &language),
        "warnings": warnings(&data),
        "source_copied": source_copied,
        "markdown": markdown,
    }))
}

fn frontmatter(path: &Path) -> Result<IndexMap<String, String>, String> {
    let text = compat::read_text(path)?;
    let mut fields = IndexMap::new();
    if let Some(found) = captures(&FRONTMATTER, &text).into_iter().next() {
        for line in compat::splitlines(&found[1]) {
            if line.contains(':') && !line.starts_with([' ', '-']) {
                let (key, value) = line.split_once(':').unwrap_or((line, ""));
                fields.insert(py_strip(key).to_string(), py_strip(value).to_string());
            }
        }
    }
    Ok(fields)
}

fn expand_tabs(text: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for ch in text.chars() {
        match ch {
            '\t' => {
                let spaces = TAB_SIZE - column % TAB_SIZE;
                out.extend(std::iter::repeat_n(' ', spaces));
                column += spaces;
            }
            '\n' | '\r' => {
                out.push(ch);
                column = 0;
            }
            _ => {
                out.push(ch);
                column += 1;
            }
        }
    }
    out
}

fn cleandoc(doc: &str) -> String {
    let mut lines: Vec<String> = expand_tabs(doc).split('\n').map(String::from).collect();
    let margin = lines
        .iter()
        .skip(1)
        .filter_map(|line| {
            let content = compat::py_lstrip(line).chars().count();
            (content > 0).then(|| line.chars().count() - content)
        })
        .min();
    if let Some(first) = lines.first_mut() {
        *first = compat::py_lstrip(first).to_string();
    }
    if let Some(margin) = margin {
        for line in lines.iter_mut().skip(1) {
            *line = line.chars().skip(margin).collect();
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let start = lines.iter().position(|line| !line.is_empty()).unwrap_or(lines.len());
    lines[start..].join("\n")
}

fn docstring_line(path: &Path) -> Result<String, String> {
    let text = compat::read_text(path)?;
    if text.contains('\0') {
        return Ok(String::new());
    }
    let options = ParseOptions::from(Mode::Module).with_target_version(PythonVersion::latest());
    let parsed = parse_unchecked(&text, options);
    if !parsed.errors().is_empty() || !parsed.unsupported_syntax_errors().is_empty() {
        return Ok(String::new());
    }
    let Some(module) = parsed.try_into_module() else {
        return Ok(String::new());
    };
    let Some(Stmt::Expr(statement)) = module.syntax().body.first() else {
        return Ok(String::new());
    };
    let Expr::StringLiteral(literal) = statement.value.as_ref() else {
        return Ok(String::new());
    };
    let doc = cleandoc(literal.value.to_str());
    Ok(compat::splitlines(&doc)
        .first()
        .map_or("", |line| py_strip(line))
        .to_string())
}

fn counted(counts: IndexMap<String, usize>) -> Map<String, Value> {
    let mut sorted: Vec<(String, usize)> = counts.into_iter().collect();
    sorted.sort_by(|(left, _), (right, _)| left.cmp(right));
    sorted.into_iter().map(|(key, count)| (key, json!(count))).collect()
}

fn by_suffix(files: &[PathBuf]) -> Map<String, Value> {
    let mut counts: IndexMap<String, usize> = IndexMap::new();
    for file in files {
        let suffix = suffix_of(file);
        *counts
            .entry(if suffix.is_empty() { "none".into() } else { suffix })
            .or_default() += 1;
    }
    counted(counts)
}

fn matching(folder: &Path, suffix: &str) -> Vec<PathBuf> {
    compat::entries(folder)
        .into_iter()
        .filter(|(name, _)| compat::has_suffix(name, suffix))
        .map(|(_, path)| path)
        .collect()
}

fn works(root: &Path) -> Result<Value, String> {
    let folder = root.join("memory").join("works");
    let files: Vec<PathBuf> = if folder.exists() {
        matching(&folder, ".md")
            .into_iter()
            .filter(|path| compat::file_name(path).to_lowercase() != "readme.md")
            .collect()
    } else {
        Vec::new()
    };
    let allowed = allowed_statuses(&folder.join("README.md"));
    let mut by_status: IndexMap<String, usize> = IndexMap::new();
    let mut status_issues = Vec::new();
    for file in &files {
        let status = frontmatter(file)?
            .get("status")
            .cloned()
            .unwrap_or_else(|| "unknown".into());
        if !allowed.is_empty() && !allowed.contains(&status) {
            status_issues.push(format!(
                "{}: status '{status}' is not one of {}",
                compat::file_name(file),
                allowed.join(", ")
            ));
        }
        *by_status.entry(status).or_default() += 1;
    }
    Ok(json!({"count": files.len(), "by_status": counted(by_status), "status_issues": status_issues}))
}

fn allowed_statuses(readme: &Path) -> Vec<String> {
    let Ok(text) = compat::read_text(readme) else {
        return Vec::new();
    };
    compat::splitlines(&text)
        .into_iter()
        .find_map(|line| py_strip(line).strip_prefix("status:").map(str::to_string))
        .filter(|values| values.contains('|'))
        .map(|values| {
            values
                .split('|')
                .map(|value| py_strip(value).to_string())
                .filter(|value| !value.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn tools(root: &Path) -> Result<Vec<Value>, String> {
    let folder = root.join("tools");
    if !folder.exists() {
        return Ok(Vec::new());
    }
    matching(&folder, ".py")
        .into_iter()
        .filter(|path| stem_of(path) != "__init__")
        .map(|path| Ok(json!({"module": stem_of(&path), "does": docstring_line(&path)?})))
        .collect()
}

fn templates(root: &Path) -> Map<String, Value> {
    let mut grouped: IndexMap<String, Vec<String>> = IndexMap::new();
    for (name, path) in compat::entries(&root.join("templates")) {
        if path.is_file() {
            let suffix = suffix_of(&path);
            grouped
                .entry(if suffix.is_empty() { "none".into() } else { suffix })
                .or_default()
                .push(name);
        }
    }
    grouped
        .into_iter()
        .map(|(suffix, names)| (suffix, json!(names)))
        .collect()
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    compat::entries(folder)
        .into_iter()
        .map(|(_, path)| path)
        .filter(|path| path.is_file())
        .collect()
}

fn area_status(entry: &Path) -> Result<Value, String> {
    let bib = entry.join("references.bib");
    let bib_text = if bib.exists() {
        compat::read_text(&bib)?
    } else {
        String::new()
    };
    let references = captures(&ENTRY_START, &bib_text).len();
    let sources = entry.join(LIBRARY).join("sources");
    let source_count = if sources.exists() { files_in(&sources).len() } else { 0 };
    let mut works = Map::new();
    for name in WORK_FOLDERS {
        let folder = entry.join(name);
        if folder.exists() {
            let mut names: Vec<String> = compat::listing(&folder)?
                .into_iter()
                .filter(|(_, path)| path.is_dir())
                .map(|(name, _)| name)
                .collect();
            names.sort();
            works.insert((*name).into(), json!(names));
        }
    }
    let scripts = compat::rglob(entry, ".py")
        .into_iter()
        .filter(|path| {
            !path
                .strip_prefix(entry)
                .unwrap_or(path)
                .components()
                .any(|part| part.as_os_str() == LIBRARY)
        })
        .count();
    let out = entry.join(OUT);
    let deliverables = if out.exists() {
        by_suffix(&files_in(&out))
    } else {
        Map::new()
    };
    Ok(json!({
        "area": compat::file_name(entry),
        "references": references,
        "bib_issues": bib_issues(&bib_text),
        "sources": source_count,
        "has_knowledge": entry.join("knowledge.md").exists(),
        "works": works,
        "scripts": scripts,
        "deliverables": deliverables,
    }))
}

pub fn workspace_status(path: &str) -> Result<Value, String> {
    let root = PathBuf::from(path);
    let area_dir = root.join("areas");
    let areas = if area_dir.exists() {
        compat::entries(&area_dir)
            .into_iter()
            .filter(|(_, entry)| entry.is_dir())
            .map(|(_, entry)| area_status(&entry))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    Ok(json!({
        "workspace": path_text(&root),
        "exists": root.exists(),
        "area_count": areas.len(),
        "areas": areas,
        "templates": templates(&root),
        "tools": tools(&root)?,
        "works": works(&root)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_docstrings_read_like_python() {
        assert_eq!(slug("  Àrea Éx & Îdea "), "area-ex-idea");
        assert_eq!(slug("日本"), "area");
        assert_eq!(
            cleandoc("\n    Builds a cover.\n\n    More.\n    "),
            "Builds a cover.\n\nMore."
        );
        assert_eq!(cleandoc("  First\n\tsecond"), "First\nsecond");
    }
}
