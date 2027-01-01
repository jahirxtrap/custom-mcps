# CLAUDE.md — custom-mcps

A personal collection of **standalone MCP servers** (most engine-agnostic, some
domain-specific), written in Rust and managed as a Cargo workspace, with a [uv](https://docs.astral.sh/uv/)
workspace for the Python parts a few of them need. Each server runs on its own over **stdio**
and is registered at user scope so every Claude Code client can use it — there is no
host app dependency. Each server lives in `servers/<name>/`, and that folder is also its plugin.

## Architecture

```
custom-mcps/
├── .claude-plugin/marketplace.json   # the plugin marketplace: one entry per server
├── Cargo.toml                    # workspace: crates/* (compat, pyworker, sources, web) and servers/*
├── pyproject.toml                # uv workspace (virtual): the servers' Python parts and the test tools
└── servers/<name>/               # one server = one plugin
    ├── .claude-plugin/plugin.json    # the server as a Claude Code plugin
    ├── Cargo.toml                # package <name>-mcp; its version is the plugin's
    ├── launch.py                 # the shared launcher, identical in every server
    ├── .mcp.json                 # uv run --no-project --python >=3.11 python ${CLAUDE_PLUGIN_ROOT}/launch.py
    ├── src/*.rs                  # main.rs (rmcp server, tools, instructions) + one module per concern
    ├── pyproject.toml            # only with a Python part: <name>-worker, no scripts, packages worker/<pkg>
    ├── constraints.txt           # that part's third-party versions pinned from uv.lock (scripts/pin.py)
    └── worker/<pkg>/             # the Python part: reads {"task","args"} on stdin, answers JSON on stdout
```

- **Plugin marketplace.** Every server is also a Claude Code plugin (author `jahirtrap`; `jahirxtrap`
  is only the GitHub user). The plugin carries the server's launcher, so it stays on that version until
  the plugin is updated. A server needs nothing outside its folder. A plugin may also bundle third-party
  servers its work needs, pinned to a version and configured through `userConfig`
  (`${user_config.*}`): study brings `openalex` (npx) and `semantic-scholar` (uvx). A plugin may
  ship hooks in `hooks/hooks.json`, in exec form (`command` + `args`, no shell) so they run the
  same on every system: devkit prints its core conventions at `SessionStart` through
  `uv run --no-project ... python ${CLAUDE_PLUGIN_ROOT}/launch.py hook digest` (its own binary,
  rendering the same data the tool serves), and its `PostToolUse` hook on `Edit|Write|MultiEdit`
  (`launch.py hook comments`) answers `{"decision": "block", "reason": ...}` only when the edit introduced comments, running the
  same detector as `find_comments`; silence otherwise, so a clean edit costs no context.
  `tests/test_marketplace.py` keeps `plugin.json`, `.mcp.json`, `marketplace.json`, `Cargo.toml`,
  `pyproject.toml` and `constraints.txt` in agreement, including the pins and that every option is
  declared and used.

- **Rust servers.** A server ships no source to run: its plugin carries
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
  binaries come out of those jobs); only GitHub's own `actions/*` go by tag. **Push the tag first
  (`git push origin <name>-<version>` carries its commit), let the release finish, and only then push
  master**: master announces the version to every installed plugin, and until the release exists the
  launcher cannot fetch the binary. More than three tags in one push start no workflow, so push them
  one at a time. The SDK is
  [`rmcp`](https://docs.rs/rmcp) (`#[tool_router]`, `#[tool_handler(name, instructions)]`); tool
  results are text, errors are `CallToolResult::error`. A port must answer what the Python server
  answered: i18n was checked call by call over MCP against the Python version (833 calls, synthetic
  edge cases and every locale folder in the author's projects, same JSON and key order).
  Only what has no Rust equivalent stays in Python, as the server's Python part: its
  `pyproject.toml` (no scripts, a member of the uv workspace, pinned by `scripts/pin.py`) packages
  `worker/<pkg>`, and the binary runs it per call with
  `uv run --no-project --python >=3.11 --with-requirements <root>/constraints.txt python -m <pkg>`
  (JSON in on stdin, out on stdout), reading `<root>` from `PLUGIN_ROOT`, which `.mcp.json` sets to
  `${CLAUDE_PLUGIN_ROOT}` and `scripts/register.py` to the server folder. `crates/pyworker` makes that
  call; `crates/compat` holds the Python semantics every port shares (`int()`/`float()`/`str()` of a
  JSON value, `.get` on a non-dict, iteration, pathlib text, float repr and rounding).
- **A project's own files.** Every server that reads a source tree lists it with `crates/sources`,
  never with its own list of folders to skip. A folder is foreign by what it is: git ignores it, its
  tool left a mark inside (`CACHEDIR.TAG`, `pyvenv.cfg`…), it is the output that the manifest beside
  it makes (`build` next to `build.gradle`, unless git keeps files there), or `.gitattributes` says so.
- **Transport.** Every server is **stdio**; the client launches the process
  on demand and tears it down on close. No port, nothing long-running.
- **Packaging.** A Python part builds with `hatchling` (`packages = ["worker/<pkg>"]`) and joins the
  root workspace through `[tool.uv.sources] <name>-worker = { workspace = true }`. The test suite's
  MCP client (`fastmcp`) is a dev dependency only.

## Current members

| Kind | Name | Summary |
|---|---|---|
| server (Rust) | `pixelart` | Draw/inspect/verify pixel art by data (8/16/32/64); principles embedded; grid, ramps, shading, outline and a checkerboard preview composited as Pillow does; row patches on existing PNGs, before/after and folder sheets, GIF previews. Tools: `pixel_guide`, `search_reference`, `render_sprite`, `from_grid`, `to_grid`, `patch`, `preview`, `compare`, `animate`, `palette`, `check`. |
| server (Rust + Python) | `sfx` | Synthesize sound effects by data; principles embedded. In Rust: oscillators, sweeps, FM, ring, pluck and noise (numpy's PCG64), envelopes, shaping, WAV in and out with libsndfile's float-to-16-bit rule (`rint(x*2^31)` saturated to 32 bits, then `>> 16`), waveform, inspect with loudness (ITU-R BS.1770 LUFS) and spectral notes over `rustfft` (pitch share, brightness, a steady tone that reads as a drone), seamless loops, scattered events, LUFS targets and whole sets in one call; ffmpeg encodes compressed formats when on PATH. In its Python part (`worker/sfxworker`): soundfile, which decodes compressed formats (libsndfile, as the Python server did; ffmpeg only for what it cannot read) and encodes them without ffmpeg. Tools: `sfx_guide`, `synth_sfx`, `synth_bank`, `waveform`, `encode`, `inspect`. |
| server (Rust) | `modkit` | Domain-specific (multiloader mod dev); read-only. Finds version folders by their Gradle layout, not their name, parses gradle.properties, compares loaders, checks structure, JSON bytes and access files; house rules (Java in `common/`, loaders per MC version, the `<modid>$` prefix, how JSON ends) are read from the workspace's other version folders, never assumed. Ports are planned from what the mods already on the target changed, and a folder is checked before publishing (changelog, version step, `publishMods` targets, tokens, Modrinth's public API). Tools: `list_mods`, `mod_info`, `loader_sync`, `check_structure`, `check_json`, `check_access`, `find_symbol`, `port_plan`, `release_check`, `decompile_guide`. |
| server (Rust) | `i18n` | Keep translation locales in sync (agnostic); read-only. Flat and namespaced layouts, plural-aware diff (suffixes in any case), completeness, placeholders, unused keys (keys named as strings or built from prefixes count as used); reads files the way the Python version did on each system (Windows matches `*.json` without case). Tools: `locale_diff`, `completeness`, `check_format`, `find_unused`, `i18n_guide`. |
| server (Rust) | `devkit` | Development conventions + the checks that verify them; read-only. Convention guides (topic, index, core digest), git/static checks (multi-stack), a comment/docstring detector (Python by a port of the 3.11 tokenizer and ruff's parser, the rest by comment family) and a hard-capacity detector (fixed-width pads, two-digit years, short caps, 16-bit counters, unpaged job LIMITs, COUNT+1; migrations read as a history; its length floors are the ones the `limits` guide states). `review` runs every check, plus, with `linters=true`, the linters the project configures (never from an environment committed to the repo), over what git sees changed and splits what the change introduced from what was already there. Tools: `review`, `conventions`, `commit_style`, `find_hardcoded`, `find_inconsistent`, `find_format`, `find_duplication`, `find_comments`, `find_limits`. Its `hooks/hooks.json` prints the core digest at `SessionStart` and warns from `PostToolUse` when an edit adds comments, both through the same binary. |
| server (Rust + Python) | `study` | Academic study work by data (agnostic). In Rust: AI-tell + burstiness checks, LanguageTool grammar check (optional, by URL or jar, Markdown stripped first), APA citations (institutions, editors, theses and reports, `ignored` fields, `warnings` for names that read as a person, any CSL locale's words and months through hayagriva's archive, escaped `.bib`), concept maps and 21 kinds of graphic organizer laid out as shapes (text measured by rustybuzz as Pillow with libraqm does; PNG here, native PowerPoint shapes through the worker, which asks the same binary with `study-mcp organizers`), compression of Office, PDF and images (lossless by default, or under a size limit by SSIM), free images searched and fetched with their credit, reference links opened live with an Internet Archive fallback, PDF through Gotenberg or LibreOffice, multi-area workspace with a derived inventory and the `.bib` entries a strict BibLaTeX reader refuses. In its Python part (`worker/studyworker`): ReportLab report/deck typesetting, Word and PowerPoint on a template (python-docx, python-pptx; `looks` wears a design drawn on the sample slides), template inspection, PDF text and page sheets (pdfium). Tools: `writing_check`, `burstiness`, `grammar_check`, `final_check`, `study_guide`, `concept_map`, `organizer`, `render_document`, `template_inspect`, `to_pdf`, `document_inspect`, `compress`, `cite`, `check_links`, `image_search`, `image_fetch`, `toolkit`, `workspace_init`, `area_add`, `reference_add`, `workspace_status`. |
| server (Rust) | `buildkit` | Design low-poly 3D structures by data (agnostic): spec->boxes and triangles (faceted round and ball parts, rotation, repeat, radial and mirror copies), a software iso/silhouette renderer (z-buffer, flat shading, dot products fused as numpy's OpenBLAS does), design principles, Godot def. Tools: `design_guide`, `search_reference`, `render_preview`, `check`, `godot_def`. |
| server (Rust) | `uikit` | Interface design measured against WCAG (agnostic); read-only except `bundle_mockup`, which writes only the bundled copy. Design tokens read from any theme shape, paired from real code (naming, variant maps, classes used together); a mockup's design values measured against what the app's code uses (CSS, Tailwind, Compose); a mockup packed into one self-contained HTML file over a port of Python's `html.parser` and `urllib`, downloading through a resolver that refuses non-public addresses (`ureq`, rustls). Tools: `design_guide`, `read_tokens`, `find_pairs`, `check_contrast`, `review_context`, `contrast`, `check_mockup`, `bundle_mockup`. Its instructions carry the mockup rule: ask the user first, discover the app's design, build with it, measure, deliver one file. |

## Commands

```bash
uv sync                     # venv: the Python parts and the test tools
uv run pytest               # tests (tests/; they build the servers and drive them over MCP)
uv run ruff check .         # lint
uv run python scripts/register.py   # register every server's release binary with Claude Code (user scope)
uv run python scripts/pin.py        # rewrite each Python part's constraints.txt after uv.lock changes
claude plugin validate .            # the plugin marketplace (and claude plugin validate servers/<name> per plugin)
cargo test --workspace              # unit tests
cargo build --release -p <name>-mcp # a server's binary in target/release (scripts/register.py uses it)
```

Register one server by hand: `claude mcp add <name> -s user -- <abs-repo-path>/target/release/<name>-mcp`,
adding `-e PLUGIN_ROOT=<abs-repo-path>/servers/<name>` before `--` when it has a Python part.

## Adding a server

1. `servers/<name>/Cargo.toml` (package `<name>-mcp`, version = the plugin's), a member line in the root
   `Cargo.toml` and an `exclude` line in the root `pyproject.toml`'s uv workspace.
2. `src/main.rs`: an `rmcp` server (`#[tool_router]`, `#[tool_handler(name, instructions)]`).
   **`instructions` is mandatory** — it is the only description that travels over MCP, so a
   client that has none of this repo's docs still knows what the server is for. Three lines:
   what it does, a `Tools:` line naming every tool, and when to reach for it.
   `tests/test_server_instructions.py` fails if a server has none or forgets a tool there.
3. A copy of `launch.py` and the `.mcp.json` above. Only what has no Rust equivalent goes in a Python
   part: `pyproject.toml` (`<name>-worker`), `worker/<pkg>/__main__.py`, its dependency and source line
   in the root `pyproject.toml`, `"env": {"PLUGIN_ROOT": "${CLAUDE_PLUGIN_ROOT}"}` in `.mcp.json`, and
   `pyworker::call`/`run` from the binary. Nothing outside the folder: the plugin is a copy of it.
4. Make it a plugin: `servers/<name>/.claude-plugin/plugin.json` (name, version as in its
   `Cargo.toml`, description, author `jahirtrap`, homepage, repository, license, `icon` pointing at
   `./assets/icon.svg`, keywords) and its entry in `.claude-plugin/marketplace.json`
   (same description and version, `source: "./servers/<name>"`, keywords as `tags`). Add the
   one-step install line to its README.
5. `uv sync` and `scripts/pin.py` when it has a Python part, add tests under `tests/`, update both
   READMEs and the table above, run `claude plugin validate .`, then register it. Every change to a
   server bumps its version (`Cargo.toml`, `pyproject.toml` if any, `plugin.json`, marketplace entry):
   that is what an installed plugin updates to. `tests/test_marketplace.py` and
   `tests/test_launchers.py` check all of it; a release is the tag `<name>-<version>` first and master
   after it (see Rust servers above).

## The pixelart model (reference for new graphics servers)

Pixel art is drawn **by data, not by perception**: build a grid (silhouette →
shade with a top-left light → 1px 8-connected outline → optional symmetry), then save the
PNG. Upscaled previews (`preview`) are for **verification only**, never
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
   Never inline comments.
4. **Free dependencies that build or install on every platform, no system installs.** Crates are pure
   Rust (`image`, `tiny-skia`, `skrifa`, `lopdf`, `ureq` on rustls); a Python part takes wheels only:
   in study's, ReportLab (BSD, `py3-none-any`) is the PDF stack, pypdfium2 (BSD / Apache, wheels down
   to Windows ARM and musl) reads PDFs, and python-docx / python-pptx (MIT, on lxml's wheels) the
   Office stack; in sfx's, soundfile (libsndfile inside its wheels). No paid services. Optional
   integrations (ffmpeg, LanguageTool, Gotenberg, an Aseprite-CLI importer) load only if the tool is
   on PATH or configured.
5. **Relative/temp paths.** Never hardcode machine paths; scratch output goes to the system
   temp dir unless an explicit `out_dir` is given. The repo is public on GitHub.
6. **stdio only.** No long-running servers, no auth, no network transport.
7. **Subprocess from a tool: never the server's stdin.** A stdio server's stdin is the JSON-RPC pipe
   (never EOF); a child that inherits it (git, ffmpeg, pandoc) blocks reading it and hangs the tool
   call forever — fast as a direct call, dead through the MCP. Give it `Stdio::null()`, or a pipe the
   server writes and closes (`crates/pyworker`). Also neutralize stdin readers explicitly:
   `git --no-pager`, `ffmpeg -nostdin`.
8. **Register the release binary.** `scripts/register.py` points each server at its `target/release`
   binary (build it first), with `PLUGIN_ROOT` for a server with a Python part. This is the local
   route; the plugin route (the installed copy) is for installs without a checkout. Use one per server.
