mod analyze;
mod comments;
mod difflib;
mod git;
mod guide;
mod hooks;
mod lexer;
mod limits;
mod linters;
mod pytokenize;
mod review;

use std::env;
use std::error::Error;

use compat::reply;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct TopicArgs {
    #[serde(default)]
    topic: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct CommitArgs {
    #[serde(default)]
    path: String,
    #[serde(default = "thirty")]
    count: i64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct HardcodedArgs {
    path: String,
    #[serde(default)]
    allow: String,
    #[serde(default)]
    exclude: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct InconsistentArgs {
    path: String,
    #[serde(default = "two")]
    rare: i64,
    #[serde(default = "four")]
    grid: i64,
    #[serde(default)]
    exclude: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ScanArgs {
    path: String,
    #[serde(default)]
    exclude: String,
    #[serde(default)]
    detail: bool,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct DuplicationArgs {
    path: String,
    #[serde(default = "six")]
    window: i64,
    #[serde(default)]
    exclude: String,
    #[serde(default)]
    detail: bool,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ReviewArgs {
    #[serde(default)]
    path: String,
    #[serde(default)]
    base: String,
    #[serde(default)]
    exclude: String,
    #[serde(default)]
    linters: bool,
}

fn two() -> i64 {
    2
}

fn four() -> i64 {
    4
}

fn six() -> i64 {
    6
}

fn thirty() -> i64 {
    30
}

fn conventions_description() -> String {
    format!(
        "Return the developer conventions of one topic: {}. Without a topic it returns the index of topics, one line \
        each. The core topics (code, commit, ssot, dry) are already in your context from the session start.",
        guide::topics().join(" / ")
    )
}

struct Devkit;

#[tool_router]
impl Devkit {
    #[tool(description = conventions_description())]
    fn conventions(&self, Parameters(args): Parameters<TopicArgs>) -> String {
        guide::guide(&args.topic)
    }

    #[tool(
        description = "Analyze a git repo's recent commit subjects: prefixes used, % conventional, average length, \
        lowercase rate, recent samples. The style to imitate when committing there. `path` is the repo (or any folder \
        inside it)."
    )]
    fn commit_style(&self, Parameters(args): Parameters<CommitArgs>) -> CallToolResult {
        reply(git::commit_style(&args.path, args.count))
    }

    #[tool(
        description = "Review the change in a git repo in one call: every check (comments, hardcoded, format, limits, \
        duplication) over the files git sees changed against `base` (default HEAD: the working tree with staged and \
        untracked files; a branch or commit reviews everything since it). Findings on the lines the change touched come \
        back under introduced, those already in the same files are only counted. With linters=true it also runs the \
        linters the project itself configures, in parallel and where each configuration lives: ruff (and ruff format \
        when the project formats with it) and mypy from the project's virtual environment, eslint, tsc and svelte-check \
        from its node_modules; nothing is fixed, and builds (cargo, gradle) are left out. Their findings are split the \
        same way, plus elsewhere: files the change did not touch. Those linters load the project's configuration and \
        plugins, which run code: pass linters=true for work done in this session, never for code someone else wrote (a \
        pull request, a cloned repo), and they only ever run from an environment installed on this machine, never from \
        one committed to the repo. `path` is the repo or any folder in it; `exclude` adds path fragments to skip."
    )]
    fn review(&self, Parameters(args): Parameters<ReviewArgs>) -> CallToolResult {
        reply(review::review(&args.path, &args.base, &args.exclude, args.linters))
    }

    #[tool(
        description = "Scan code for hardcoded colors (hex, Color(0xFF...) on any stack, styles of Svelte/Vue/HTML/CSS \
        included) plus web px/rem size values and raw Tailwind palette classes that should live in a token/theme file. \
        Not colors: private members (this.#name), links and references (href=\"#id\", url(#id), page#id), CSS selectors, \
        custom property definitions (--accent: <hex>) and 8-digit hex numbers on a line that never mentions a color. \
        Tests, specs, fixtures and mocks are skipped by path, and Rust files from their #[cfg(test)] module on. \
        Compose .dp/.sp spacing is idiomatic and not flagged. Token \
        files are skipped by name or by a theme/tokens/palette parent folder. `allow` = extra filename substrings to \
        skip; `exclude` = extra path fragments (data folders, copied code). Left out on their own, whatever they are \
        called: what git ignores, dependency folders, virtual environments, caches, build output, generated code, and \
        components/ui and components/rnr. Point `path` at one of them to read it anyway."
    )]
    fn find_hardcoded(&self, Parameters(args): Parameters<HardcodedArgs>) -> CallToolResult {
        let allow: Vec<String> = args
            .allow
            .split(',')
            .map(|token| compat::py_strip(token).to_string())
            .filter(|token| !token.is_empty())
            .collect();
        reply(analyze::find_hardcoded(&args.path, &allow, &args.exclude))
    }

    #[tool(
        description = "Snapshot the spacing and text-size scales in use and flag what breaks consistency. Numeric scales \
        (Compose .dp/.sp, CSS font-size) carry the rare-value and off-`grid` checks; the Tailwind/NativeWind classes in \
        use (p/m/gap/space, text-*) come back under utility_* where the tokens ARE the scale, so only rare one-offs \
        matter. Arbitrary `-[Npx]` values are listed separately. `exclude` adds path fragments to skip."
    )]
    fn find_inconsistent(&self, Parameters(args): Parameters<InconsistentArgs>) -> CallToolResult {
        reply(analyze::find_inconsistent(
            &args.path,
            args.rare,
            args.grid,
            &args.exclude,
        ))
    }

    #[tool(
        description = "Flag AI-typical format breaks that formatters miss: inline fully-qualified class names \
        (Java/Kotlin -- import them), unused imports (Java/Kotlin/TS), tab+space mixed indentation, and JSON files whose \
        indent style differs from the tree majority. Read-only, multi-stack. Every count is complete; each list shows 25 \
        entries, or 100 with detail=true. `exclude` adds path fragments to skip."
    )]
    fn find_format(&self, Parameters(args): Parameters<ScanArgs>) -> CallToolResult {
        reply(analyze::find_format(&args.path, &args.exclude, args.detail))
    }

    #[tool(
        description = "Find repeated normalized line blocks (~window lines) across the code -- candidates to unify (DRY). \
        Heuristic; some matches may be legit boilerplate. Answers the occurrences per file and the ten largest blocks with \
        a short sample; detail=true lists up to fifty blocks with every occurrence. `exclude` adds path fragments to skip, \
        which matters on a tree carrying generated or uploaded files."
    )]
    fn find_duplication(&self, Parameters(args): Parameters<DuplicationArgs>) -> CallToolResult {
        reply(analyze::find_duplication(
            &args.path,
            args.window,
            &args.exclude,
            args.detail,
        ))
    }

    #[tool(
        description = "Find the hard capacities in code and schemas where a value that keeps growing will one day stop: \
        lpad/rpad and to_char that cut a longer value, years reduced to two digits, length caps under a realistic floor on \
        values that come from outside (names, emails, phones, ids another system issued, ticket and invoice numbers), \
        16-bit integers on counters, LIMITs in jobs with no paging, and next numbers taken from COUNT(*) + 1. Each hit \
        says what it holds. Migrations are read in order, so a definition a later migration redefines or drops is not \
        reported. Places to look, not verdicts. `exclude` adds path fragments to skip; detail=true lists more."
    )]
    fn find_limits(&self, Parameters(args): Parameters<ScanArgs>) -> CallToolResult {
        reply(limits::find_limits(&args.path, &args.exclude, args.detail))
    }

    #[tool(
        description = "Find what the no-comments convention forbids in the code under `path`: every comment line or \
        block (what a tool reads excepted: linter pragmas in line or block form, SQL migration markers, PEP 723 metadata, \
        JSDoc type annotations, shebangs, attributes; generated files are skipped) and the docstrings that run over one \
        line or 100 characters, only repeat the name they describe or carry rationale (because, so that, workaround, \
        TODO). Python is read with its tokenizer and ast, so a `#` inside a string never counts and the docstring of a \
        decorated definition (a tool's description, a route's) is data, not checked; Java/Kotlin/TS/JS/Rust/Go/C#/CSS \
        (`//`, `/* */`), HTML/Svelte/Vue (`<!-- -->`), SQL (`--`) and GDScript/shell (`#`) by line. Complete counts; \
        each list shows 25 entries, or 100 with detail=true. `exclude` adds path fragments to skip."
    )]
    fn find_comments(&self, Parameters(args): Parameters<ScanArgs>) -> CallToolResult {
        reply(comments::find_comments(&args.path, &args.exclude, args.detail))
    }
}

#[tool_handler(
    name = "devkit",
    instructions = "Development conventions and the checks that verify them, across stacks (Java, Kotlin/Compose, \
    TypeScript/React, Svelte, Rust, Python, GDScript). Read-only.\nTools: review, conventions, commit_style, \
    find_hardcoded, find_inconsistent, find_format, find_duplication, find_comments, find_limits.\nThe conventions are \
    these, never what the code you see happens to do: do not infer them from the code. The core ones (code, commit, \
    ssot, dry) arrive in your context when the session starts and after every compaction, so call conventions(topic) \
    only for the other topics. When a task is done, call review once on the repo with linters=true: it runs every \
    check and the project's own linters over what git sees changed and separates what the change introduced (yours to \
    fix) from what was already there; leave linters off when reviewing code someone else wrote. The find_* tools \
    are for auditing a whole tree. Run commit_style on the repo before committing. An edit that adds a comment, or a \
    docstring over one line, repeating its name or explaining why, gets a notice from the plugin's PostToolUse hook: \
    remove what it names."
)]
impl ServerHandler for Devkit {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) == Some("hook") {
        match args.get(2).map(String::as_str) {
            Some("digest") => hooks::print_digest(),
            Some("comments") => hooks::comments_hook(),
            _ => {}
        }
        return Ok(());
    }
    if let Ok(service) = Devkit.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
