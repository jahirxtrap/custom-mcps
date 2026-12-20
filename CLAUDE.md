# CLAUDE.md — custom-mcps

A personal collection of **standalone MCP servers** (most engine-agnostic, some
domain-specific), managed as a [uv](https://docs.astral.sh/uv/) workspace for the Python servers and a Cargo
workspace for the Rust ones. Each server runs on its own over **stdio**
and is registered at user scope so every Claude Code client can use it — there is no
host app dependency. Each server lives in `servers/<name>/` with its own library, and that
folder is also its plugin.

## Architecture

```
custom-mcps/                      # uv workspace root (virtual project, package = false)
├── .claude-plugin/marketplace.json   # the plugin marketplace: one entry per server
└── servers/<name>/               # one server = one plugin (own pyproject + [project.scripts] + README)
    ├── .claude-plugin/plugin.json    # the server as a Claude Code plugin
    ├── .mcp.json                 # what the plugin launches: its own installed copy
    ├── constraints.txt           # third-party versions pinned from uv.lock (scripts/pin.py)
    └── src/
        ├── <pkg>_mcp/
        │   ├── server.py         # FastMCP instance + @mcp.tool tools + main()
        │   └── __main__.py       # python -m entry
        └── <lib>/                # its library (py.typed); the plugin runs both from src/

servers/<name>/                   # a Rust server (member of the root Cargo.toml workspace)
    ├── Cargo.toml                # package <name>-mcp; its version is the plugin's
    ├── launch.py                 # the shared launcher, identical in every Rust server
    ├── .mcp.json                 # uv run --no-project --python >=3.11 python ${CLAUDE_PLUGIN_ROOT}/launch.py
    └── src/*.rs                  # main.rs (rmcp server, tools, instructions) + one module per concern
```

- **Plugin marketplace.** Every server is also a Claude Code plugin (author `jahirtrap`; `jahirxtrap`
  is only the GitHub user). The plugin carries the server: its `.mcp.json` runs
  `uv run --no-project --python <requires-python> --with-requirements ${CLAUDE_PLUGIN_ROOT}/constraints.txt python -m <pkg>_mcp`
  with `PYTHONPATH=${CLAUDE_PLUGIN_ROOT}/src`: the source of the copy Claude Code installed, so it
  stays on that version until the plugin is updated, and nothing is fetched from GitHub when it starts.
  Nothing is built either: the environment depends only on the pinned packages, so a new version of
  the plugin reuses it and starts in about 2 s (4 on the VPS); only the first start of a new set of
  pins installs them (6-13 s). A plugin that built itself on every new version (`uvx --from`) went past
  the CLI's 30 s connect limit on the VPS when several updated at once. A server needs nothing outside
  its folder: no workspace sources, its library inside `src/`. A plugin may also bundle third-party
  servers its work needs, pinned to a version and configured through `userConfig`
  (`${user_config.*}`): study brings `openalex` (npx) and `semantic-scholar` (uvx). A plugin may
  ship hooks in `hooks/hooks.json`, in exec form (`command` + `args`, no shell) so they run the
  same on every system: devkit prints its core conventions at `SessionStart` through
  `uv run --no-project ... python ${CLAUDE_PLUGIN_ROOT}/launch.py hook digest` (its own binary,
  rendering the same data the tool serves), and its `PostToolUse` hook on `Edit|Write|MultiEdit`
  (`launch.py hook comments`) answers `{"decision": "block", "reason": ...}` only when the edit introduced comments, running the
  same detector as `find_comments`; silence otherwise, so a clean edit costs no context.
  `tests/test_marketplace.py` keeps `plugin.json`, `.mcp.json`, `marketplace.json`, `pyproject.toml`
  and `constraints.txt` in agreement, including the pins and that every option is declared and used.

- **Rust servers.** A server written in Rust ships no source to run: its plugin carries
  `launch.py`, a standard-library script uv runs, which reads the name, version and repository from
  `plugin.json`, downloads `<name>-<version>-<target>[.exe]` from the GitHub release tagged
  `<name>-<version>` the first time (checked against that release's `SHA256SUMS`), keeps it in the
  plugin's `bin/` and starts it (`execv` on Linux and macOS, a child on Windows). Targets:
  `x86_64`/`aarch64` for `pc-windows-msvc`, `apple-darwin` and `unknown-linux-musl` (static, any
  distribution). Nothing is installed with uv and nothing grows its cache. Measured on i18n: ready in
  0.01 s and 5-8 MB for the binary; through the plugin on Windows 0.2 s and 53 MB with uv and the
  launcher, against 1.5-2 s and about 125 MB for the Python server. `.github/workflows/rust.yml`
  builds the six targets on every push to master that touches Rust (tests on the native ones, the
  `Swatinem/rust-cache` cache saved only on master, which tags read) and, on a tag
  `<name>-<version>` that matches `plugin.json`, publishes the release with the binaries and
  `SHA256SUMS` through `gh release create`. Third-party actions are pinned to a commit SHA (the
  binaries come out of those jobs); only GitHub's own `actions/*` go by tag. **Push the version commit, then the tag, and let the release finish before
  `claude plugin update`**: until it exists the launcher cannot fetch the binary. The SDK is
  [`rmcp`](https://docs.rs/rmcp) (`#[tool_router]`, `#[tool_handler(name, instructions)]`); tool
  results are text, errors are `CallToolResult::error`. A port must answer what the Python server
  answered: i18n was checked call by call over MCP against the Python version (833 calls, synthetic
  edge cases and every locale folder in the author's projects, same JSON and key order).
- **Transport.** Every server is **stdio** (`mcp.run()`); the client launches the process
  on demand and tears it down on close. No port, no FastAPI/uvicorn, nothing long-running.
- **SDK.** [`fastmcp`](https://gofastmcp.com) (v3+). Define tools with `@mcp.tool`; return an
  image with `from fastmcp.utilities.types import Image` (`Image(path=...)` or `Image(data=, format=)`).
- **Packaging.** `hatchling` build backend, `src/` layout, `py.typed` on typed libs. Internal
  deps are wired with `[tool.uv.sources] <pkg> = { workspace = true }`.

## Current members

| Kind | Name | Summary |
|---|---|---|
| library | `pixellib` | Pixel-art primitives: grid, color ramps, shading, outline, preview. |
| server | `pixelart` | Draw/inspect/verify pixel art by data (8/16/32/64); principles embedded. Tools: `pixel_guide`, `search_reference`, `render_sprite`, `from_grid`, `to_grid`, `preview`, `palette`, `check`. |
| library | `audiolib` | SFX synthesis primitives: oscillators, noise, sweeps, FM, envelopes, shaping, audio I/O (ffmpeg > soundfile). |
| server | `sfx` | Synthesize sound effects by data; principles embedded. Tools: `sfx_guide`, `synth_sfx`, `waveform`, `encode`, `inspect`. |
| server (Rust) | `modkit` | Domain-specific (multiloader mod dev); read-only. Scans mods and versions, parses gradle.properties, compares loaders, checks structure, JSON bytes and access files. Tools: `list_mods`, `mod_info`, `loader_sync`, `check_structure`, `check_json`, `check_access`, `find_symbol`, `decompile_guide`. |
| server (Rust) | `i18n` | Keep translation locales in sync (agnostic); read-only. Flat and namespaced layouts, plural-aware diff, completeness, placeholders, unused keys; reads files the way the Python version did on each system (Windows matches `*.json` without case). Tools: `locale_diff`, `completeness`, `check_format`, `find_unused`, `i18n_guide`. |
| server (Rust) | `devkit` | Development conventions + the checks that verify them; read-only. Convention guides (topic, index, core digest), git/static checks (multi-stack), a comment/docstring detector (Python by a port of the 3.11 tokenizer and ruff's parser, the rest by comment family) and a hard-capacity detector (fixed-width pads, two-digit years, short caps, 16-bit counters, unpaged job LIMITs, COUNT+1; migrations read as a history; its length floors are the ones the `limits` guide states). Tools: `conventions`, `commit_style`, `find_hardcoded`, `find_inconsistent`, `find_format`, `find_duplication`, `find_comments`, `find_limits`. Its `hooks/hooks.json` prints the core digest at `SessionStart` and warns from `PostToolUse` when an edit adds comments, both through the same binary. |
| library | `studykit` | Area- and language-agnostic study toolkit: AI-tell + burstiness checks, LanguageTool grammar check (optional, by URL or jar, Markdown stripped first), PDF text read in-process (pypdfium2) and cleaned up, APA citations, concept-map render, ReportLab report/deck typesetting, Word and PowerPoint on a template (python-docx, python-pptx) with template inspection, their PDF through Gotenberg or LibreOffice (optional, by URL or on PATH), free-image sourcing, reference links opened live with an Internet Archive fallback, multi-area workspace with a derived inventory and the `.bib` entries a strict BibLaTeX reader refuses. |
| server | `study` | Academic study work by data (agnostic). Tools: `writing_check`, `burstiness`, `grammar_check`, `final_check`, `study_guide`, `concept_map`, `render_document`, `template_inspect`, `to_pdf`, `cite`, `check_links`, `image_search`, `toolkit`, `workspace_init`, `area_add`, `reference_add`, `workspace_status`. |
| library | `formkit` | Low-poly 3D toolkit: spec->primitives compile, software iso/silhouette renderer (Pillow+NumPy), design principles, Godot def. |
| server | `buildkit` | Design low-poly 3D structures by data (agnostic). Tools: `design_guide`, `search_reference`, `render_preview`, `check`, `godot_def`. |
| server (Rust) | `uikit` | Interface design measured against WCAG (agnostic); read-only except `bundle_mockup`, which writes only the bundled copy. Design tokens read from any theme shape, paired from real code (naming, variant maps, classes used together); a mockup's design values measured against what the app's code uses (CSS, Tailwind, Compose); a mockup packed into one self-contained HTML file over a port of Python's `html.parser` and `urllib`, downloading through a resolver that refuses non-public addresses (`ureq`, rustls). Tools: `design_guide`, `read_tokens`, `find_pairs`, `check_contrast`, `review_context`, `contrast`, `check_mockup`, `bundle_mockup`. Its instructions carry the mockup rule: ask the user first, discover the app's design, build with it, measure, deliver one file. |

## Commands

```bash
uv sync                     # venv + install all members (editable)
uv run pytest               # tests (tests/)
uv run ruff check .         # lint
uv run <name>-mcp           # run a server over stdio
uv run python scripts/register.py   # register every server with Claude Code (user scope)
uv run python scripts/pin.py        # rewrite each plugin's constraints.txt after uv.lock changes
claude plugin validate .            # the plugin marketplace (and claude plugin validate servers/<name> per plugin)
cargo test --workspace              # Rust servers' unit tests (the pytest suite builds them and drives them over MCP)
cargo build --release -p <name>-mcp # a Rust server's binary in target/release (scripts/register.py uses it)
```

Register a server for every Claude Code session (`uv sync` once first; `--no-sync` keeps each
launch from re-syncing, so startup is fast and never stalls rebuilding on a locked entry point):
```bash
claude mcp add <name> -s user -- uv run --no-sync --project <abs-repo-path> <name>-mcp
```

## Adding a server

1. Create `servers/<name>/pyproject.toml` with `requires-python = ">=3.11"`,
   `dependencies = ["fastmcp>=3.4", ...]`, and `[project.scripts] <name>-mcp = "<pkg>_mcp.server:main"`.
2. `src/<pkg>_mcp/server.py`: build `mcp = FastMCP(name="<name>", instructions=...)`, add
   `@mcp.tool` functions, and `def main(): mcp.run()`. Add `__main__.py` and `__init__.py`.
   **`instructions` is mandatory** — it is the only description that travels over MCP, so a
   client that has none of this repo's docs still knows what the server is for. Three lines:
   what it does, a `Tools:` line naming every tool, and when to reach for it.
   `tests/test_server_instructions.py` fails if a server has none or forgets a tool there.
3. Its library goes in `src/<lib>/` beside `src/<pkg>_mcp/` and in the wheel's `packages`; its
   dependencies go in the server's own `dependencies`. Nothing outside the folder: the plugin is a copy of it.
4. Make it a plugin: `servers/<name>/.claude-plugin/plugin.json` (name, version as in its
   `pyproject.toml`, description, author `jahirtrap`, homepage, repository, license, `icon` pointing at
   `./assets/icon.svg`, keywords),
   `servers/<name>/.mcp.json` (the uvx line above) and its entry in `.claude-plugin/marketplace.json`
   (same description and version, `source: "./servers/<name>"`, keywords as `tags`). Add the
   one-step install line to its README.
5. `uv sync`, `scripts/pin.py`, add tests under `tests/`, update both READMEs and the table above, run
   `claude plugin validate .`, then register it. Every change to a server bumps its version (pyproject,
   `plugin.json`, marketplace entry): that is what an installed plugin updates to.

A Rust server instead: `servers/<name>/Cargo.toml` (package `<name>-mcp`, the plugin's version), its
crate in `src/`, a copy of `launch.py`, the `.mcp.json` above, a member line in the root `Cargo.toml`
and an `exclude` line in the root `pyproject.toml`'s uv workspace. `tests/test_marketplace.py` and
`tests/test_launchers.py` check all of it; a release is the version commit plus the tag `<name>-<version>`.

## The pixelart model (reference for new graphics servers)

Pixel art is drawn **by data, not by perception**: build a `pixellib.Grid` (silhouette →
shade with a top-left light → 1px 8-connected outline → optional symmetry), then save the
PNG. Upscaled previews (`preview` / `pixellib.montage`) are for **verification only**, never
the drawing method. `check` validates against the embedded rules.

### Output contract

Tools that produce an image return a standard image block **and** a text line
`path=<abs> mime=image/png size=NxN ...`. Servers stay UI-agnostic: rendering the image to
a user is the **host agent's** job (e.g. a client that turns the path into a markdown image).
Never hardcode a client, URL, or shared folder into a server.

## Conventions (hard rules)

1. **Agnostic by default; domain-specific only when justified.** Agnostic servers
   (pixelart, sfx) assume no engine/game. A domain server (modkit) may target a domain
   but must still **never hardcode a specific project/instance** (e.g. modkit knows
   "Minecraft multiloader" but never a specific mod name) — it scans generically.
2. **English only.** Code, docstrings, READMEs, identifiers.
3. **No comments.** Self-explanatory names; a short docstring only when it genuinely helps.
   Never inline `#` comments.
4. **Free dependencies that install as wheels on every platform, no native builds.** Pillow is the
   raster stack; in `studykit`, ReportLab (BSD, `py3-none-any`) is the PDF stack, pypdfium2 (BSD /
   Apache, wheels down to Windows ARM and musl) reads PDFs, and python-docx / python-pptx (MIT, on
   lxml's wheels) the Office stack. No paid services, nothing that needs a
   system install to work. Optional integrations (an Aseprite-CLI importer, LanguageTool) load only
   if the tool is on PATH or configured.
5. **Relative/temp paths.** Never hardcode machine paths; scratch output goes to the system
   temp dir unless an explicit `out_dir` is given. The repo is public on GitHub.
6. **stdio only.** No long-running servers, no auth, no network transport.
7. **Subprocess from a tool: always `stdin=subprocess.DEVNULL`.** A stdio server's stdin is the
   JSON-RPC pipe (never EOF); a child that inherits it (git, ffmpeg, pandoc) blocks reading it and
   hangs the tool call forever — fast as a direct call, dead through the MCP. Also neutralize stdin
   readers explicitly: `git --no-pager`, `ffmpeg -nostdin`.
8. **Register via the venv entry point, not `uv run`.** `scripts/register.py` points each server at
   `.venv/Scripts/<name>-mcp`, so launch never re-syncs/rebuilds (which stalls and contends on
   locked entry points). Run `uv sync` once after dependency changes. A Rust server is registered as
   its `target/release` binary (build it first). This is the local route; the plugin route (the
   installed copy) is for installs without a checkout. Use one per server.
