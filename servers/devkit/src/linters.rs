use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use compat::{run_with_timeout, which};
use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::Value;

use crate::git;

const TIMEOUT: Duration = Duration::from_secs(300);
const MESSAGE_LIMIT: usize = 300;
const ERROR_LINES: usize = 4;
const PYTHON: &[&str] = &[".py", ".pyi"];
const SCRIPTS: &[&str] = &[
    ".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts", ".vue", ".svelte",
];
const TYPED: &[&str] = &[".ts", ".tsx", ".mts", ".cts"];
const SVELTE: &[&str] = &[".svelte", ".ts", ".js"];
const RUFF_CONFIGS: [&str; 2] = ["ruff.toml", ".ruff.toml"];
const MYPY_CONFIGS: [&str; 2] = ["mypy.ini", ".mypy.ini"];
const MYPY_SECTIONS: [(&str, &str); 4] = [
    ("pyproject.toml", "[tool.mypy]"),
    ("mypy.ini", "[mypy]"),
    (".mypy.ini", "[mypy]"),
    ("setup.cfg", "[mypy]"),
];
const ESLINT_CONFIGS: [&str; 12] = [
    "eslint.config.js",
    "eslint.config.mjs",
    "eslint.config.cjs",
    "eslint.config.ts",
    "eslint.config.mts",
    "eslint.config.cts",
    ".eslintrc",
    ".eslintrc.js",
    ".eslintrc.cjs",
    ".eslintrc.json",
    ".eslintrc.yml",
    ".eslintrc.yaml",
];
const FORMAT_HINTS: [&str; 8] = [
    ".pre-commit-config.yaml",
    ".gitlab-ci.yml",
    "Makefile",
    "justfile",
    "package.json",
    "pyproject.toml",
    "noxfile.py",
    "tox.ini",
];
const WORKFLOWS: &str = ".github/workflows";
const IGNORED_FILE: &str = "File ignored";

static HUNK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A@@ -(\d+)(?:,(\d+))? \+\d+(?:,(\d+))? @@").expect("pattern"));
static MYPY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(.+?):(\d+):(?:\d+:)? (?:error|warning): (.*?)(?:  \[([\w-]+)\])?\s*\z").expect("pattern")
});
static TSC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(.+?)\((\d+),\d+\): (?:error|warning) (TS\d+): (.*)\z").expect("pattern"));
static SVELTE_CHECK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\A\d+ (ERROR|WARNING) "(.+?)" (\d+):\d+ "(.*)"\s*\z"#).expect("pattern"));
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""path"\s*:\s*"([^"]+)""#).expect("pattern"));
static NO_FILES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""files"\s*:\s*\[\s*\]"#).expect("pattern"));
static FILES_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*files\s*=").expect("pattern"));

pub struct Finding {
    pub file: String,
    pub line: usize,
    pub span: usize,
    pub code: String,
    pub message: String,
}

pub struct Run {
    pub linter: &'static str,
    pub folder: String,
    pub files: usize,
    pub seconds: f64,
    pub outcome: Result<Vec<Finding>, String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Ruff,
    RuffFormat,
    Mypy,
    Eslint,
    Tsc,
    SvelteCheck,
}

const KINDS: [Kind; 6] = [
    Kind::Ruff,
    Kind::RuffFormat,
    Kind::Mypy,
    Kind::Eslint,
    Kind::Tsc,
    Kind::SvelteCheck,
];

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn first_file(folder: &Path, names: &[&str]) -> Option<PathBuf> {
    names.iter().map(|name| folder.join(name)).find(|path| path.is_file())
}

fn ruff_config(folder: &Path) -> Option<String> {
    first_file(folder, &RUFF_CONFIGS)
        .map(|path| text(&path))
        .or_else(|| Some(text(&folder.join("pyproject.toml"))).filter(|body| body.contains("[tool.ruff")))
}

fn mentions_ruff_format(folder: &Path) -> bool {
    let workflows = fs::read_dir(folder.join(WORKFLOWS))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    FORMAT_HINTS
        .iter()
        .map(|name| folder.join(name))
        .chain(workflows)
        .any(|path| {
            let body = text(&path);
            body.contains("ruff format") || body.contains("ruff-format")
        })
}

fn section<'a>(body: &'a str, header: &str) -> &'a str {
    body.find(header).map_or("", |start| {
        let rest = &body[start + header.len()..];
        &rest[..rest.find("\n[").unwrap_or(rest.len())]
    })
}

fn mypy_declares_files(folder: &Path) -> bool {
    MYPY_SECTIONS.iter().any(|(name, header)| {
        FILES_KEY
            .is_match(section(&text(&folder.join(name)), header))
            .unwrap_or(false)
    })
}

fn svelte_package(folder: &Path) -> bool {
    text(&folder.join("package.json")).contains("\"svelte-check\"")
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Ruff => "ruff",
            Kind::RuffFormat => "ruff format",
            Kind::Mypy => "mypy",
            Kind::Eslint => "eslint",
            Kind::Tsc => "tsc",
            Kind::SvelteCheck => "svelte-check",
        }
    }

    fn suffixes(self) -> &'static [&'static str] {
        match self {
            Kind::Ruff | Kind::RuffFormat | Kind::Mypy => PYTHON,
            Kind::Eslint => SCRIPTS,
            Kind::Tsc => TYPED,
            Kind::SvelteCheck => SVELTE,
        }
    }

    fn configured(self, folder: &Path, root: &Path) -> bool {
        match self {
            Kind::Ruff => ruff_config(folder).is_some(),
            Kind::RuffFormat => ruff_config(folder).is_some_and(|config| {
                config.contains("[tool.ruff.format]")
                    || config.lines().any(|line| line.trim() == "[format]")
                    || mentions_ruff_format(folder)
                    || mentions_ruff_format(root)
            }),
            Kind::Mypy => {
                text(&folder.join("pyproject.toml")).contains("[tool.mypy")
                    || first_file(folder, &MYPY_CONFIGS).is_some()
                    || text(&folder.join("setup.cfg")).contains("[mypy]")
            }
            Kind::Eslint => first_file(folder, &ESLINT_CONFIGS).is_some(),
            Kind::Tsc => {
                folder.join("tsconfig.json").is_file()
                    && folder.join("package.json").is_file()
                    && !svelte_package(folder)
            }
            Kind::SvelteCheck => svelte_package(folder),
        }
    }

    fn project<'a>(self, start: &'a Path, root: &'a Path) -> Option<&'a Path> {
        let mut folders = inside(start, root);
        match self {
            Kind::Tsc | Kind::SvelteCheck => folders
                .find(|dir| dir.join("package.json").is_file())
                .filter(|dir| self.configured(dir, root)),
            _ => folders.find(|dir| self.configured(dir, root)),
        }
    }

    fn accepts(self, folder: &Path, extension: &str) -> bool {
        match (self, extension) {
            (Kind::Eslint, ".svelte" | ".vue") => {
                first_file(folder, &ESLINT_CONFIGS).is_some_and(|config| text(&config).contains(&extension[1..]))
            }
            _ => true,
        }
    }
}

fn posix(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn inside<'a>(start: &'a Path, root: &'a Path) -> impl Iterator<Item = &'a Path> {
    start.ancestors().take_while(move |dir| dir.starts_with(root))
}

fn installed(root: &Path, environment: &Path) -> bool {
    let cloned = environment.join(".git").exists();
    environment
        .strip_prefix(root)
        .is_ok_and(|inner| !cloned && !git::tracked(root, inner))
}

fn committed_target(root: &Path, path: &Path) -> bool {
    let (Ok(real), Ok(base)) = (fs::canonicalize(path), fs::canonicalize(root)) else {
        return true;
    };
    real.strip_prefix(&base).is_ok_and(|inner| git::tracked(root, inner))
}

fn installed_tool(folder: &Path, root: &Path, places: fn(&Path) -> Vec<PathBuf>, tool: &Path) -> Option<PathBuf> {
    inside(folder, root)
        .flat_map(places)
        .map(|environment| (environment.join(tool), environment))
        .find(|(path, environment)| path.is_file() && installed(root, environment) && !committed_target(root, path))
        .map(|(path, _)| path)
}

fn python_tool(folder: &Path, root: &Path, name: &str) -> Option<PathBuf> {
    let tool = if cfg!(windows) {
        Path::new("Scripts").join(format!("{name}.exe"))
    } else {
        Path::new("bin").join(name)
    };
    installed_tool(folder, root, sources::environments, &tool)
}

fn node_script(folder: &Path, root: &Path, package: &str, script: &str) -> Result<(PathBuf, PathBuf), String> {
    let node = which("node").ok_or("node is not on PATH")?;
    let tool = Path::new(package).join(script);
    let modules = |dir: &Path| vec![dir.join("node_modules")];
    let found = installed_tool(folder, root, modules, &tool).ok_or_else(|| {
        format!("{package} is configured here but not installed in node_modules (one committed to the repo is not run)")
    })?;
    Ok((node, found))
}

fn tsc_configs(folder: &Path) -> Vec<PathBuf> {
    let config = folder.join("tsconfig.json");
    let body = text(&config);
    if !body.contains("\"references\"") || !NO_FILES.is_match(&body).unwrap_or(false) {
        return vec![config];
    }
    REFERENCE
        .captures_iter(&body)
        .flatten()
        .filter_map(|found| found.get(1).map(|path| folder.join(path.as_str())))
        .map(|path| {
            if path.is_dir() {
                path.join("tsconfig.json")
            } else {
                path
            }
        })
        .filter(|path| path.is_file())
        .collect()
}

fn commands(kind: Kind, folder: &Path, root: &Path, files: &[PathBuf]) -> Result<Vec<Command>, String> {
    let ruff = || {
        python_tool(folder, root, "ruff")
            .or_else(|| which("ruff"))
            .map(Command::new)
            .ok_or("ruff is configured here but not installed: no virtual environment or PATH entry has it")
    };
    let node = |package: &str, script: &str| {
        node_script(folder, root, package, script).map(|(node, script)| {
            let mut command = Command::new(node);
            command.arg(script);
            command
        })
    };
    let mut built = match kind {
        Kind::Ruff => {
            let mut command = ruff()?;
            command.args(["check", "--output-format", "json", "--no-fix", "--force-exclude"]);
            vec![command]
        }
        Kind::RuffFormat => {
            let mut command = ruff()?;
            command.args(["format", "--diff", "--force-exclude"]);
            vec![command]
        }
        Kind::Mypy => {
            let mut command = python_tool(folder, root, "mypy").map(Command::new).ok_or(
                "mypy is configured here but not installed in the project's virtual environment (one committed to the \
                repo is not run)",
            )?;
            command.args([
                "--no-pretty",
                "--no-error-summary",
                "--show-error-codes",
                "--hide-error-context",
                "--no-color-output",
            ]);
            if mypy_declares_files(folder) {
                return Ok(vec![command]);
            }
            vec![command]
        }
        Kind::Eslint => {
            let mut command = node("eslint", "bin/eslint.js")?;
            command.args(["--format", "json"]);
            vec![command]
        }
        Kind::Tsc => {
            let configs = tsc_configs(folder);
            let mut built = Vec::new();
            for config in configs {
                let mut command = node("typescript", "bin/tsc")?;
                command.args(["--noEmit", "--pretty", "false", "-p"]).arg(config);
                built.push(command);
            }
            return Ok(built);
        }
        Kind::SvelteCheck => {
            let mut command = node("svelte-check", "bin/svelte-check")?;
            command.args(["--output", "machine"]);
            if folder.join("tsconfig.json").is_file() {
                command.args(["--tsconfig", "./tsconfig.json"]);
            }
            return Ok(vec![command]);
        }
    };
    for command in &mut built {
        command.arg("--").args(files);
    }
    Ok(built)
}

fn located(root: &Path, folder: &Path, reported: &str) -> String {
    let path = Path::new(reported);
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        folder.join(path)
    };
    let mut clean = PathBuf::new();
    for part in full.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other),
        }
    }
    let full = posix(&clean);
    let base = format!("{}/", posix(root).trim_end_matches('/'));
    let head = full.get(..base.len()).unwrap_or_default();
    let same = if cfg!(windows) {
        head.eq_ignore_ascii_case(&base)
    } else {
        head == base
    };
    if same { full[base.len()..].to_string() } else { full }
}

fn shortened(message: &str) -> String {
    let first = message.lines().next().unwrap_or_default().trim();
    first.chars().take(MESSAGE_LIMIT).collect()
}

fn tail(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let source = if stderr.trim().is_empty() { stdout } else { stderr };
    let lines: Vec<&str> = source.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let named = lines.iter().position(|line| line.to_lowercase().contains("error"));
    let first = named.unwrap_or(lines.len().saturating_sub(ERROR_LINES));
    let shown = shortened(&lines[first..lines.len().min(first + ERROR_LINES)].join(" | "));
    if shown.is_empty() {
        format!("exited with {}", output.status.code().unwrap_or(-1))
    } else {
        shown
    }
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap_or(1) as usize
}

fn finding(file: String, line: usize, span: usize, code: &str, message: &str) -> Finding {
    Finding {
        file,
        line: line.max(1),
        span: span.max(1),
        code: code.to_string(),
        message: shortened(message),
    }
}

fn ruff_findings(stdout: &str, place: &dyn Fn(&str) -> String) -> Result<Vec<Finding>, String> {
    let rows: Value = serde_json::from_str(stdout).map_err(|error| format!("unreadable ruff output: {error}"))?;
    Ok(rows
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let line = number(&row["location"]["row"]);
            let end = number(&row["end_location"]["row"]);
            let code = row["code"].as_str().or(row["name"].as_str()).unwrap_or("syntax");
            let file = place(row["filename"].as_str().unwrap_or_default());
            finding(
                file,
                line,
                end.saturating_sub(line) + 1,
                code,
                row["message"].as_str().unwrap_or_default(),
            )
        })
        .collect())
}

fn format_findings(stdout: &str, place: &dyn Fn(&str) -> String) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut file = String::new();
    let (mut old, mut old_left, mut new_left): (usize, usize, usize) = (0, 0, 0);
    let mut run: Option<(usize, usize)> = None;
    let mut close = |run: &mut Option<(usize, usize)>, file: &str| {
        if let Some((line, span)) = run.take() {
            found.push(finding(place(file), line, span, "format", "would be reformatted"));
        }
    };
    for line in stdout.lines() {
        if old_left == 0 && new_left == 0 {
            close(&mut run, &file);
            if let Some(name) = line.strip_prefix("--- ") {
                file = name.trim().to_string();
            } else if let Ok(Some(hunk)) = HUNK.captures(line) {
                old = hunk.get(1).map_or(1, |start| start.as_str().parse().unwrap_or(1));
                old_left = hunk.get(2).map_or(1, |count| count.as_str().parse().unwrap_or(1));
                new_left = hunk.get(3).map_or(1, |count| count.as_str().parse().unwrap_or(1));
            }
            continue;
        }
        match line.chars().next() {
            Some('-') => {
                let current = run.get_or_insert((old, 0));
                current.1 += 1;
                old += 1;
                old_left = old_left.saturating_sub(1);
            }
            Some('+') => {
                run.get_or_insert((old, 0));
                new_left = new_left.saturating_sub(1);
            }
            _ => {
                close(&mut run, &file);
                old += 1;
                old_left = old_left.saturating_sub(1);
                new_left = new_left.saturating_sub(1);
            }
        }
    }
    close(&mut run, &file);
    found
}

fn line_findings(stdout: &str, place: &dyn Fn(&str) -> String, kind: Kind) -> Vec<Finding> {
    stdout
        .lines()
        .filter_map(|line| {
            let parsed = match kind {
                Kind::Mypy => MYPY.captures(line).ok().flatten().map(|found| {
                    let code = found.get(4).map_or("mypy", |code| code.as_str());
                    (
                        found[1].to_string(),
                        found[2].parse().unwrap_or(1),
                        code.to_string(),
                        found[3].to_string(),
                    )
                }),
                Kind::Tsc => TSC.captures(line).ok().flatten().map(|found| {
                    (
                        found[1].to_string(),
                        found[2].parse().unwrap_or(1),
                        found[3].to_string(),
                        found[4].to_string(),
                    )
                }),
                _ => SVELTE_CHECK.captures(line).ok().flatten().map(|found| {
                    let level = found[1].to_lowercase();
                    (
                        found[2].to_string(),
                        found[3].parse().unwrap_or(1),
                        level,
                        found[4].replace("\\\"", "\""),
                    )
                }),
            };
            parsed.map(|(file, line, code, message)| finding(place(&file), line, 1, &code, &message))
        })
        .collect()
}

fn eslint_findings(stdout: &str, place: &dyn Fn(&str) -> String) -> Result<Vec<Finding>, String> {
    let files: Value = serde_json::from_str(stdout).map_err(|error| format!("unreadable eslint output: {error}"))?;
    Ok(files
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|file| {
            let name = place(file["filePath"].as_str().unwrap_or_default());
            file["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|message| {
                    !(message["ruleId"].is_null()
                        && message["message"]
                            .as_str()
                            .is_some_and(|text| text.starts_with(IGNORED_FILE)))
                })
                .map(|message| {
                    let line = number(&message["line"]);
                    let end = message["endLine"].as_u64().map_or(line, |end| end as usize);
                    let code = message["ruleId"].as_str().unwrap_or("parse");
                    let text = message["message"].as_str().unwrap_or_default();
                    finding(name.clone(), line, end.saturating_sub(line) + 1, code, text)
                })
                .collect::<Vec<_>>()
        })
        .collect())
}

fn parse(kind: Kind, output: &Output, place: &dyn Fn(&str) -> String) -> Result<Vec<Finding>, String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let broke = output.status.code().is_none_or(|code| code >= 2);
    match kind {
        Kind::Ruff | Kind::RuffFormat | Kind::Mypy | Kind::Eslint if broke => Err(tail(output)),
        Kind::Ruff => ruff_findings(&stdout, place),
        Kind::RuffFormat => Ok(format_findings(&stdout, place)),
        Kind::Eslint => eslint_findings(&stdout, place),
        _ => {
            let found = line_findings(&stdout, place, kind);
            if found.is_empty() && !output.status.success() {
                Err(tail(output))
            } else {
                Ok(found)
            }
        }
    }
}

fn execute(kind: Kind, folder: &Path, root: &Path, files: &[String]) -> Run {
    let started = Instant::now();
    let local: Vec<PathBuf> = files
        .iter()
        .map(|file| {
            let full = root.join(file);
            full.strip_prefix(folder).map(Path::to_path_buf).unwrap_or(full)
        })
        .collect();
    let place = |reported: &str| located(root, folder, reported);
    let outcome = commands(kind, folder, root, &local).and_then(|commands| {
        let mut found = Vec::new();
        for mut command in commands {
            command.current_dir(folder).env("NO_COLOR", "1").env("FORCE_COLOR", "0");
            let output = run_with_timeout(command, TIMEOUT)?;
            found.extend(parse(kind, &output, &place)?);
        }
        Ok(found)
    });
    let shown = located(root, root, &posix(folder));
    Run {
        linter: kind.name(),
        folder: if shown.is_empty() || posix(folder) == posix(root) {
            ".".into()
        } else {
            shown
        },
        files: files.len(),
        seconds: started.elapsed().as_secs_f64(),
        outcome,
    }
}

pub fn run<'a>(root: &str, changed: impl Iterator<Item = &'a String>) -> Vec<Run> {
    let base = PathBuf::from(root);
    let mut jobs: IndexMap<(Kind, PathBuf), Vec<String>> = IndexMap::new();
    for file in changed {
        let full = base.join(file);
        let Some(extension) = full
            .extension()
            .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
        else {
            continue;
        };
        if !full.is_file() {
            continue;
        }
        for kind in KINDS {
            if !kind.suffixes().contains(&extension.as_str()) {
                continue;
            }
            let found = kind.project(full.parent().unwrap_or(&base), &base);
            if let Some(folder) = found.filter(|folder| kind.accepts(folder, &extension)) {
                jobs.entry((kind, folder.to_path_buf())).or_default().push(file.clone());
            }
        }
    }
    let jobs: Vec<((Kind, PathBuf), Vec<String>)> = jobs.into_iter().collect();
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Run)>> = Mutex::new(Vec::new());
    let half = thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).max(1));
    thread::scope(|scope| {
        for _ in 0..half.min(jobs.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(((kind, folder), files)) = jobs.get(index) else {
                        break;
                    };
                    let run = execute(*kind, folder, &base, files);
                    done.lock().expect("linter results").push((index, run));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("linter results");
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, run)| run).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(reported: &str) -> String {
        reported.to_string()
    }

    #[test]
    fn a_format_diff_points_at_the_lines_it_would_change() {
        let diff = "--- pkg/app.py\n+++ pkg/app.py\n@@ -2,5 +2,5 @@\n import sys\n \n \n-def main( value ):\n+def main(value):\n     return sys.argv[value]\n\n1 file would be reformatted\n";
        let found = format_findings(diff, &same);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].file.as_str(), found[0].line, found[0].span),
            ("pkg/app.py", 5, 1)
        );
    }

    #[test]
    fn a_pure_insertion_lands_where_it_goes() {
        let diff = "--- a.py\n+++ a.py\n@@ -1,2 +1,3 @@\n import os\n+\n x = 1\n";
        let found = format_findings(diff, &same);
        assert_eq!((found[0].line, found[0].span), (2, 1));
    }

    #[test]
    fn mypy_tsc_and_svelte_check_lines_are_read() {
        let mypy = line_findings(
            "app/a.py:12:5: error: Incompatible types  [assignment]\napp/a.py:3: note: hint\n",
            &same,
            Kind::Mypy,
        );
        assert_eq!((mypy.len(), mypy[0].line, mypy[0].code.as_str()), (1, 12, "assignment"));
        let tsc = line_findings(
            "src/a.ts(7,3): error TS2322: Type 'x' is not assignable.\n",
            &same,
            Kind::Tsc,
        );
        assert_eq!(
            (tsc[0].file.as_str(), tsc[0].line, tsc[0].code.as_str()),
            ("src/a.ts", 7, "TS2322")
        );
        let svelte = line_findings(
            "1700 START \"/x\"\n1700 ERROR \"src/App.svelte\" 4:2 \"Bad \\\"thing\\\"\"\n",
            &same,
            Kind::SvelteCheck,
        );
        assert_eq!((svelte[0].line, svelte[0].message.as_str()), (4, "Bad \"thing\""));
    }

    #[test]
    fn reported_paths_become_relative_to_the_repo() {
        let root = Path::new("/repo");
        assert_eq!(
            located(root, Path::new("/repo/backend"), "app/./main.py"),
            "backend/app/main.py"
        );
        assert_eq!(located(root, Path::new("/repo/web"), "../shared/x.ts"), "shared/x.ts");
    }
}
