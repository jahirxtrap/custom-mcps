# devkit MCP server

An MCP server that carries **development conventions** and the checks that verify them — across
stacks (Java, Kotlin/Jetpack Compose, TypeScript/React, GDScript, Python). Guides say what to
follow; tools look at the real code/history. All read-only.

Written in Rust on [`rmcp`](https://docs.rs/rmcp), the official Rust SDK for MCP: one static binary
of about 5 MB that serves the tools and both hooks. Python is still read the way Python reads it: a
port of the 3.11 tokenizer for comments and ruff's parser for docstrings. It answers exactly what the
earlier Python version answered: before the switch both were called over MCP with the same 318
requests (synthetic edge cases and real repositories on every stack) and returned the same JSON. Since
then it no longer takes a line inside a string literal for a comment (a Rust string that continues on
the next line, a raw string, a JS template literal, a `"""` block, a shell heredoc, an SQL string),
which the Python version reported.

## Tools

| Tool | Purpose |
|---|---|
| `review` | One call when a task is done: every check below over the files git sees changed against `base` (default HEAD, with staged and untracked files; a branch or commit reviews everything since it). Findings on the lines the change touched come back under `introduced`; those already in the same files are only counted under `already_there`. `linters=true` (off by default) also runs the linters the project configures, in parallel on half the cores at most and where each configuration lives: `ruff` (and `ruff format` only when the project formats with it) from its virtual environment or PATH, `mypy` from its virtual environment, `eslint`, `tsc` and `svelte-check` from its `node_modules`. They only report: nothing is fixed, and builds (cargo, gradle) are left out. Linters load the project's own configuration and plugins, which run code, so they are for the work of the session, never for code someone else wrote (a pull request, a cloned repo), and an environment committed to the repo, or a tool that leads to a committed file, is never run, only one installed on this machine. Their findings are split the same way, plus `elsewhere`, those in files the change did not touch. |
| `conventions` | One topic of the embedded conventions: commit/code/ssot/dry/boundaries/scope/hardcoding/data/limits/i18n/runtime/verify/design/spacing/format/patterns/docs/naming. Without a topic, the index (one line per topic); an unknown topic answers with the closest name, never with the whole guide. |
| `commit_style` | Analyze a repo's recent commit subjects (prefixes, % conventional, length, case) — the style to imitate. `path` is the repo or any folder inside it. |
| `find_hardcoded` | Hardcoded colors (`#hex`, `Color(0xFF…)`, any stack, Svelte/Vue/HTML/CSS styles included) + web `px`/`rem` values + raw Tailwind → tokens. Private members (`this.#name`), links (`href="#id"`, `url(#id)`), CSS selectors, custom property definitions and 8-digit hex numbers on a line that never mentions a color are not colors; tests, specs, fixtures and mocks are skipped, as is a Rust file's `#[cfg(test)]` module. |
| `find_inconsistent` | Snapshot the spacing and text-size scales in use; flag rare one-offs, off-grid spacing, and Tailwind arbitrary values. |
| `find_format` | AI-typical format breaks: inline fully-qualified names, unused imports, mixed tab/space indent, JSON indent outliers. Complete counts, lists of 25 (100 with `detail`). |
| `find_duplication` | Repeated normalized line blocks → DRY candidates (heuristic), consecutive windows joined into one block with its length. Blocks per file and the ten most repeated; `detail` lists up to fifty with every occurrence. |
| `find_comments` | What the no-comments rule forbids: every comment (directives excepted) and the docstrings over one line or 100 characters, repeating their name or carrying rationale. Python by tokenizer and ast; `//`, `/* */`, `<!-- -->`, `--`, `#` families by line. |
| `find_limits` | Hard capacities a growing value will hit: `lpad`/`rpad`/`to_char` that cut a longer value, years reduced to two digits, length caps under a realistic floor on values issued outside, 16-bit integers on counters, `LIMIT`s in jobs with no paging, next numbers from `COUNT(*) + 1`. Each hit says what it holds; migrations are read in order. |

## What gets read

Only the project's own files. A folder is left out for what it is, whatever it is called: git ignores
it, its tool left a mark inside (`CACHEDIR.TAG`, `pyvenv.cfg`, `.package-lock.json`…), it is the output
of the manifest beside it (`build` next to `build.gradle`, `target` next to `Cargo.toml`), or the
project declares it in `.gitattributes` (`linguist-generated`, `linguist-vendored`). Names that already
mean someone else's code (`node_modules`, `vendor`, `third_party`, `generated`, `dist`) count too, and
`-linguist-vendored` brings one back. A `build` folder whose files git keeps is source and is read, and
so is any folder passed as `path`.

## The core rules arrive on their own

The plugin ships a `SessionStart` hook (`hooks/hooks.json`) that prints the four core topics
(code, commit, ssot, dry) into the session context when it starts, resumes or compacts. Measured
over real use, `conventions` was called hundreds of times per long session to reread those same
topics after each compaction; now they are always there, and `conventions(topic)` is for the rest.
The digest comes from the same data as the tool (`src/guide.rs`), so there is one text to maintain.

## An edit that adds comments gets a notice

A `PostToolUse` hook on `Edit`, `Write` and `MultiEdit` (the same binary, `hook comments`) runs the same detector
as `find_comments` over the file just written and keeps only the lines the edit introduced: what was
in `old_string`, or already in the committed version of the file, is not Claude's. When something is
left it answers with the lines, by number and kind, and the rule in one sentence; when nothing is, it
says nothing and costs no context. Measured over 60 days of real sessions, 100 of 27,727 edits added
comments, so the notice is rare by construction. It warns and does not block: the comment is removed
by the next edit. A throwaway file gets no notice: one under the system's temp folder, or under any
folder named `tmp` or `temp`, that git does not keep, because no repo holds it or because it is
ignored. A repo that lives in a temp folder is checked like any other.

What counts as a comment is syntax, not intent: a line or block starting with the family's marker
(`#`, `//`, `/* */`, `<!-- -->`, `--`), minus what a tool reads. That covers linter and type-checker
pragmas in line and block form (`# noqa`, `# pyright:`, `# nosec`, `# gdlint:`, `/* eslint-disable */`,
`{/* eslint-disable-next-line */}`, `/* istanbul ignore */`, `// @ts-expect-error`, `// NOLINT`, `// ktlint-`),
SQL migration markers (dbmate `-- migrate:up`, goose `-- +goose`, sql-migrate, Liquibase, Atlas,
sqlc `-- name:`), PEP 723 script metadata (`# /// script`), JSDoc type annotations
(`/** @type {…} */`), notebook cells (`# %%`), shebangs, Rust attributes, C preprocessor, SPDX lines,
source-map comments and `/*! … */` banners. A file whose header says it is generated (`@generated`,
`DO NOT EDIT`, `should not be edited`) is not read at all. A docstring is what sits on a definition
(`"""…"""`, `/** … */`, `///`, `##` in GDScript, a `//` block right above a Go declaration, a Svelte
`<!-- @component -->`) and is allowed, so only its form is checked: over
one line, over 100 characters (one line with no cap is no rule; measured on real code the median is
78 and the ninetieth percentile 103), every word already in the name it describes, or rationale
words (because, so that, to avoid, workaround, TODO). The docstring of a decorated Python definition is data for the decorator
(an MCP tool's description, a route's) and is not checked. Whether a one-line descriptive docstring
was needed stays a judgement.

## Hard capacities before production finds them

A ticket counter padded with `lpad(counter, 5, '0')` works for years and then, at number 100,000,
cuts the value to five digits and collides with a ticket that already exists. `find_limits` looks for
that family of ceilings: a format with a fixed width on a value that keeps growing, a year kept in two
digits, a length cap shorter than what the issuer of the value allows (people's names and emails,
phones, ids another system issued, ticket and invoice numbers), a 16-bit integer on a counter, a
`LIMIT` in a job that never pages, and a next number taken from `COUNT(*) + 1`. Each hit carries what
it holds (`99999`, `year 2099`, the column and its cap, the function and its batch).

Migrations are read as a history, not as files: a column a later migration changes, a function it
redefines or a table it drops is not reported (`superseded`), a data statement a migration ran once
is not either (`one_off`), and rollback functions are skipped. Tests, seeds and fixtures are skipped,
and so are capacities of a billion and up. A guarded pad (`CASE WHEN n < 100000 THEN lpad(...)`) and
a growing formatter (`zfill`, `%05d`) are not hits. The realistic floors live in one table that both
the tool's note and the `limits` guide read.

Measured on the code of the system that stopped at 99,999: before its fix the tool returns the
truncating `lpad` of the counter and of the year, the `% 100` year, the `VARCHAR(15)` ticket column,
the three `LIMIT 20` of its daemon and the `COUNT(*) + 1` of its product codes; after the fix all of
them are gone. Over 30 other repositories (web backends, Android and desktop apps, Minecraft mods,
MCP servers) it reported 13 hits in three of them, all of them length caps on phones and people's
names.

## What it encodes (verified against real projects)

- **commit**: conventional, short, lowercase; never Co-Authored-By; changelog from commits.
  Issue references go in a **footer** (`Closes: #12` / `Refs: #12`), one line per issue — a
  comma-separated list closes only the first; the colon form is the one `git interpret-trailers`
  reads. Breaking changes are marked (`feat!:` or a `BREAKING CHANGE:` footer) so the derived
  changelog leads with them.
- **code**: no comments (the two exceptions are documentation as data: DB `COMMENT` and i18n
  files), one-line descriptive docstrings, English, latest stable versions, terse.
- **ssot**: one authoritative definition per fact, referenced or derived and never copied; a
  derived fact is never hand-entered; config read in one module; forms validate with the schema
  generated from the contract, never a restated constraint.
- **dry / patterns**: extract logic to reusable modules, thin routers → services, search before
  writing a helper, prefer a maintained library; endpoints return their typed model directly so the
  client and its zod schemas generate from the contract (`response_model` everywhere, readable
  `operation_id`, the generator in CI); generated code is regenerated, never authored;
  auto-discovery, data-driven content (JSON + registry).
- **boundaries**: shared code holds mechanisms, a module's exclusive capability stays with it;
  share the logic and inject the platform; each layer knows only the one below, and only the
  repository speaks SQL.
- **scope**: nothing left dangling — no system wired to nobody; preparing ground needs a real,
  named consumer; build the destination, not the legacy state.
- **hardcoding / design**: text → i18n, colors/sizes → one token file, catalogued components, no
  secrets in the repo (commit only `.example`).
- **data**: "does production need this row?" decides migration vs dev seed; reference data comes
  from a library into a migration into a table; scaffold migrations with the generator; the ORM
  reflects the DB, never the reverse.
- **limits**: a growing value takes no ceiling from its type or format; pad to a minimum width,
  never a maximum; four-digit years; caps no shorter than what the issuer allows; next numbers from a
  sequence, never `COUNT(*) + 1`; a job drains its backlog; test the last value that fits and the
  first that does not.
- **i18n**: code is English and the UI language is always data; locale maps vs a scalar preference;
  pluralization is a CLDR rule (`count` → `_one`/`_other`/`_few`/`_many`), never an `if`;
  interpolate, never concatenate; format dates/numbers with `Intl`.
- **runtime**: fail closed and never silently; push, never poll (no `while True: sleep(n)`); only
  real errors are logged, no `console.*` in the frontend; state is a row, not a log line.
- **verify**: lint + types + tests is not evidence — run it live; smoke scripts get run, not
  written and left; a test arrives with its capability and touches no database; a silenced rule is
  not a passing rule; a convention worth having goes in the linter, not only in a document.
- **spacing**: one spacing scale and one type scale (gaps/margins/paddings on a base grid, text
  sizes from the theme); symmetry and rhythm; reuse one token per semantic role.
- **format**: imports at the top, never inline fully-qualified names, no unused imports; consistent
  indentation (no tab/space mix); JSON keeps the project's indent, key order and no spurious newline.
- **docs / naming**: README showcase vs CLAUDE internal; consistent prose-based names.

## Usage

```
conventions      topic=hardcoding               # no topic: the index of topics
commit_style     path=/path/to/repo             # then write the subject in that style
find_hardcoded   path=app/src   allow=brand     # extra filename substrings to skip
find_inconsistent path=app/src   rare=2 grid=4   # spacing/text-size scale snapshot + outliers
find_format       path=app/src   detail=false    # inline FQN, unused imports, indent, JSON style
find_duplication path=src        window=6 detail=false
find_comments    path=src        detail=false    # comments; docstrings over one line, repeating the name, with rationale
find_limits      path=.          exclude=legacy  # fixed-width pads, two-digit years, short caps, unpaged job LIMITs
```

Every tool returns structured JSON / text and never writes anything.

## Install as a Claude Code plugin

```
/plugin install devkit --marketplace jahirxtrap/custom-mcps
```

The plugin needs [uv](https://docs.astral.sh/uv/), which runs `launch.py`: on the first start of each
version it downloads the binary for your system (Windows, macOS or Linux, x86_64 or ARM64) from this
repository's GitHub release `devkit-<version>`, checks it against the release's `SHA256SUMS`, keeps
it in the plugin's `bin/` folder and starts it; later starts, and both hooks (`launch.py hook digest`,
`launch.py hook comments`), run the kept binary. It stays on that version until you update the plugin.

Build it from a checkout with `cargo build --release -p devkit-mcp` (the binary lands in
`target/release`); `scripts/register.py` registers that binary for any MCP client, see the
[root README](../../README.md#use-it-from-claude-code).
