use std::collections::HashMap;
use std::path::Path;

use compat::{read_text, round_to, splitlines, suffix};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use sources::Project;

use crate::analyze::{self, DETAIL_LIMIT};
use crate::comments::{families, review_text};
use crate::git::{self, Changes};
use crate::limits;
use crate::linters::{self, Run};

const WINDOW: i64 = 6;
const SHOWN_OCCURRENCES: usize = 5;
const CHECKS: [&str; 5] = ["comments", "hardcoded", "format", "limits", "duplication"];

#[derive(Default)]
struct Report {
    introduced: HashMap<&'static str, Vec<Value>>,
    existing: HashMap<&'static str, usize>,
}

impl Report {
    fn record(&mut self, check: &'static str, fresh: bool, finding: Value) {
        if fresh {
            self.introduced.entry(check).or_default().push(finding);
        } else {
            *self.existing.entry(check).or_insert(0) += 1;
        }
    }
}

fn touched(ranges: &[(usize, usize)], start: usize, span: usize) -> bool {
    let end = start + span.max(1) - 1;
    ranges.iter().any(|(from, to)| start <= *to && end >= *from)
}

fn posix(path: &str) -> String {
    path.replace('\\', "/")
}

fn line_of(finding: &Map<String, Value>) -> usize {
    finding.get("line").and_then(Value::as_u64).unwrap_or(1) as usize
}

fn with_file(file: &str, finding: Map<String, Value>) -> Value {
    let mut row = Map::new();
    row.insert("file".into(), json!(file));
    row.extend(finding.into_iter().filter(|(name, _)| name != "file"));
    Value::Object(row)
}

fn json_majority(root: &str, fragments: &[String]) -> Result<Option<String>, String> {
    let mut counts: IndexMap<String, usize> = IndexMap::new();
    for entry in analyze::tree(root) {
        if entry.suffix == ".json" && !analyze::excluded(&entry.full, fragments) {
            let style = analyze::json_indent(&read_text(&entry.path)?);
            if style != "flat" {
                *counts.entry(style).or_insert(0) += 1;
            }
        }
    }
    Ok(counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(style, _)| style))
}

struct Scope<'a> {
    root: &'a str,
    project: Project,
    fragments: Vec<String>,
    allow: Vec<String>,
    json_majority: Option<Option<String>>,
}

impl Scope<'_> {
    fn majority(&mut self) -> Result<Option<String>, String> {
        if self.json_majority.is_none() {
            self.json_majority = Some(json_majority(self.root, &self.fragments)?);
        }
        Ok(self.json_majority.clone().flatten())
    }
}

fn review_file(report: &mut Report, scope: &mut Scope, file: &str, ranges: &[(usize, usize)]) -> Result<bool, String> {
    let full = format!("{}/{file}", scope.root);
    let Some(entry) = analyze::tree(&full).into_iter().next() else {
        return Ok(false);
    };
    let own = entry.path.is_file() && scope.project.owns(&entry.path);
    if !own || analyze::excluded(&entry.full, &scope.fragments) {
        return Ok(false);
    }
    let text = read_text(&entry.path)?;
    if !families(&entry.suffix).is_empty() {
        for finding in review_text(&text, &entry.suffix)? {
            let span = if finding["kind"] == "comment" {
                finding.get("lines").and_then(Value::as_u64).unwrap_or(1) as usize
            } else {
                1
            };
            let fresh = touched(ranges, line_of(&finding), span);
            report.record("comments", fresh, with_file(file, finding));
        }
    }
    let colored = analyze::color_file(&entry.suffix) && !analyze::exercise(file);
    if colored && !analyze::token_file(&entry, &scope.allow) {
        for (line, kinds, shown) in analyze::hardcoded_lines(&text, &entry.suffix) {
            let finding = json!({"file": file, "line": line, "kinds": kinds, "text": shown});
            report.record("hardcoded", touched(ranges, line, 1), finding);
        }
    }
    if analyze::code_suffix(&entry.suffix) {
        let found = analyze::format_lines(&text, &entry.suffix);
        for (line, name) in found.unused {
            let finding = json!({"file": file, "line": line, "kind": "unused_import", "name": name});
            report.record("format", touched(ranges, line, 1), finding);
        }
        for (line, name) in found.inline_fqn {
            let finding = json!({"file": file, "line": line, "kind": "inline_fqn", "match": name});
            report.record("format", touched(ranges, line, 1), finding);
        }
        if found.mixed_indent {
            let fresh = splitlines(&text).iter().enumerate().any(|(index, line)| {
                touched(ranges, index + 1, 1) && (line.starts_with('\t') || line.starts_with("  "))
            });
            report.record("format", fresh, json!({"file": file, "kind": "mixed_indent"}));
        }
    } else if entry.suffix == ".json" {
        let style = analyze::json_indent(&text);
        let majority = scope.majority()?;
        if let Some(majority) = majority.filter(|majority| style != "flat" && *majority != style) {
            let finding = json!({"file": file, "kind": "json_indent", "indent": style, "majority": majority});
            report.record("format", true, finding);
        }
    }
    Ok(true)
}

fn review_limits(report: &mut Report, root: &str, exclude: &str, changes: &Changes) -> Result<(), String> {
    let found = limits::find_limits(root, exclude, true)?;
    for kind in limits::KINDS {
        for item in found[kind].as_array().into_iter().flatten() {
            let Some(finding) = item.as_object() else { continue };
            let file = posix(finding["file"].as_str().unwrap_or_default());
            if let Some(ranges) = changes.get(&file) {
                let fresh = touched(ranges, line_of(finding), 1);
                report.record("limits", fresh, with_file(&file, finding.clone()));
            }
        }
    }
    Ok(())
}

fn review_duplication(report: &mut Report, root: &str, fragments: &[String], changes: &Changes) -> Result<(), String> {
    for (count, occurrences, sample, lines) in analyze::duplicate_blocks(root, WINDOW, fragments)? {
        let places: Vec<(String, usize)> = occurrences
            .into_iter()
            .map(|(file, line)| (posix(&file), line))
            .collect();
        let fresh = places
            .iter()
            .any(|(file, line)| changes.get(file).is_some_and(|ranges| touched(ranges, *line, lines)));
        if fresh || places.iter().any(|(file, _)| changes.contains_key(file)) {
            let shown: Vec<Value> = places
                .iter()
                .take(SHOWN_OCCURRENCES)
                .map(|(file, line)| json!({"file": file, "line": line}))
                .collect();
            let block = json!({"count": count, "lines": lines, "occurrences": shown, "sample": sample});
            report.record("duplication", fresh, block);
        }
    }
    Ok(())
}

fn linter_report(run: Run, changes: &Changes) -> (Value, usize) {
    let mut row = json!({
        "linter": run.linter,
        "folder": run.folder,
        "files": run.files,
        "seconds": round_to(run.seconds, 1),
    });
    let found = match run.outcome {
        Ok(found) => found,
        Err(error) => {
            row["error"] = json!(error);
            return (row, 0);
        }
    };
    let mut introduced = Vec::new();
    let (mut existing, mut elsewhere) = (0, 0);
    for finding in found {
        match changes.get(&finding.file) {
            Some(ranges) if touched(ranges, finding.line, finding.span) => introduced.push(json!({
                "file": finding.file,
                "line": finding.line,
                "code": finding.code,
                "message": finding.message,
            })),
            Some(_) => existing += 1,
            None => elsewhere += 1,
        }
    }
    let count = introduced.len();
    introduced.truncate(DETAIL_LIMIT);
    row["introduced_count"] = json!(count);
    row["introduced"] = json!(introduced);
    row["already_there"] = json!(existing);
    row["elsewhere"] = json!(elsewhere);
    (row, count)
}

pub fn review(path: &str, base: &str, exclude: &str, with_linters: bool) -> Result<Value, String> {
    let root = git::toplevel(path)?;
    let (against, changes) = git::changes(&root, base)?;
    let mut scope = Scope {
        root: &root,
        project: Project::open(Path::new(&root)),
        fragments: analyze::fragments(exclude),
        allow: analyze::allowed(&[]),
        json_majority: None,
    };
    let mut report = Report::default();
    let mut reviewed = Vec::new();
    for (file, ranges) in &changes {
        if review_file(&mut report, &mut scope, file, ranges)? {
            reviewed.push(file.as_str());
        }
    }
    let suffix_of = |file: &&str| suffix(file).to_string();
    if reviewed
        .iter()
        .any(|file| limits::EXTENSIONS.contains(&suffix_of(file).to_lowercase().as_str()))
    {
        review_limits(&mut report, &root, exclude, &changes)?;
    }
    if reviewed.iter().any(|file| analyze::code_suffix(&suffix_of(file))) {
        review_duplication(&mut report, &root, &scope.fragments, &changes)?;
    }
    let mut introduced = Map::new();
    let mut existing = Map::new();
    let mut total = 0;
    for check in CHECKS {
        let found = report.introduced.remove(check).unwrap_or_default();
        total += found.len();
        introduced.insert(format!("{check}_count"), json!(found.len()));
        let shown: Vec<Value> = found.into_iter().take(DETAIL_LIMIT).collect();
        introduced.insert(check.into(), json!(shown));
        existing.insert(check.into(), json!(report.existing.get(check).copied().unwrap_or(0)));
    }
    let runs = if with_linters {
        linters::run(&root, changes.keys())
    } else {
        Vec::new()
    };
    let mut ran = Vec::new();
    for run in runs {
        let (row, count) = linter_report(run, &changes);
        total += count;
        ran.push(row);
    }
    Ok(json!({
        "root": root,
        "against": against,
        "changed_files": changes.len(),
        "reviewed_files": reviewed.len(),
        "introduced_count": total,
        "introduced": introduced,
        "already_there": existing,
        "linters": ran,
        "note": "Every devkit check over the files git sees changed against `against` (the working tree, staged and \
        untracked files included). introduced = findings on lines the change touched, which are the change's to fix; \
        already_there = findings in the same files on lines it did not touch, counted only. comments, hardcoded and \
        format are what find_comments, find_hardcoded and find_format report; limits is find_limits; duplication lists \
        repeated six-line blocks that a changed line belongs to, with where else they appear. linters are the \
        project's own linters, each run where its configuration lives (ruff, ruff format when the project formats \
        with it, mypy, eslint, tsc, svelte-check), split the same way; their elsewhere counts findings in files the \
        change did not touch, which were there before or sit in a caller the change broke. Lists are cut at 100; the \
        counts are complete.",
    }))
}
