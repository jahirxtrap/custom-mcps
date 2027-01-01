# custom-mcps

A personal collection of **standalone MCP servers** for Claude Code. Each one runs
on its own over **stdio** and is registered once at user scope, so every Claude Code
client — the CLI, the desktop app, the web app, or any host that loads user MCP
servers — can reach it. Nothing stays running: there's no app and no service, the
client launches a server on demand and tears it down when the turn is done.

```
[Any Claude Code client] ──stdio──> [a custom-mcps server, on demand]
```

It's a [uv](https://docs.astral.sh/uv/) workspace of servers in `servers/`, each folder carrying
its own library, so a server and its plugin are a single folder.

It's also a Claude Code **plugin marketplace**: every server installs as a plugin in one step
(see [Install as a Claude Code plugin](#install-as-a-claude-code-plugin)), while it stays a
standalone server any MCP client can register.

## Servers

| Server | What it does |
|---|---|
| **pixelart** | Draw, inspect and verify pixel art by data — any size, no project assumptions. |
| **sfx** | Synthesize sound effects (`.ogg`) by data — any kind, no project assumptions. |
| **modkit** | Inspect and validate multiloader mod workspaces (read-only). Domain-specific. |
| **i18n** | Keep translation locales in sync, complete and consistent (read-only). |
| **devkit** | Your development conventions plus checks (commits, hardcoded tokens, DRY, comments, hard capacities), and a notice when an edit adds comments. |
| **study** | Academic study work by data: anti-AI writing checks, grammar check through LanguageTool, editable Word and PowerPoint on the institution's template and their PDFs, graphic organizers as native shapes, files made smaller for an upload limit, APA citations, typeset PDFs and decks, free images searched and credited, multi-area workspaces. |
| **buildkit** | Design low-poly 3D structures by data: principles, references, spec, iso/silhouette preview, Godot def. |
| **uikit** | Interface design measured against WCAG: tokens, the color pairs the code really uses, contrast, a mockup checked against the app's own design and packed into one file. |

`pixelart`, `sfx`, `i18n`, `study`, `buildkit` and `uikit` are agnostic; `modkit` (multiloader mod
dev) and `devkit` (conventions and their checks) are domain-specific. All are registered the same way.

## pixelart

**pixelart** treats pixel art as something you build by **data, not by eye**. You
describe a sprite — a silhouette, a color ramp, a light direction — and it renders
the native PNG plus an upscaled, checkerboard **preview you can actually read**,
instead of squinting at a 16-pixel thumbnail.

- **render_sprite** is the heart of it: a declarative JSON spec — silhouette, then
  shading from a consistent top-left light, then a 1px outline, then optional
  symmetry — becomes a finished sprite in one call.
- **from_grid** and **to_grid** move between an explicit pixel matrix and a PNG, so
  you can read a reference, hand-place pixels, or edit an existing sprite as data.
- **patch** edits an existing sprite by rows (runs of palette symbols, `.` to clear, a space to
  keep), so a fix changes the pixels it means to and leaves the rest untouched.
- **preview** upscales any PNG with nearest-neighbor on a checkerboard — it never
  blurs — to judge how a sprite is coming along; given a folder it lays out the whole set with
  each sprite's size and content box.
- **compare** puts the before and the after side by side, upscaled and at 1x, with the pixels
  that changed, and **animate** plays frames as a GIF to check a walk cycle.
- **palette** extracts and budget-checks a sprite's colors, or generates a
  hue-shifted ramp (art, skin, hair, or neutral grayscale) from a single base color.
- **check** flags the usual mistakes: anti-aliasing, content touching the canvas
  edge, floating pixels, and going over the per-size color budget.
- **pixel_guide** carries the pixel-art principles with it, so the server is
  self-contained; for reference-driven design and animation it points to the complementary
  [pixel-art-sprites](https://github.com/omer-metin/skills-for-antigravity) skill.
- **search_reference** builds a reference brief before you draw — targeted search queries (real
  photos and similar pixel arts), what to extract (silhouette, palette, light) and how to translate
  it to pixels. It doesn't fetch; the host agent runs the queries with its own web tools.

It's **agnostic by design** — 8×8, 16×16, 32×32, 64×64, with no idea what engine or
game the art is for. Tools that produce an image return both the picture and a
`path=` line, so whatever host you're in can show it.

It is written in Rust. See [`servers/pixelart`](servers/pixelart) for the full spec and tool reference.

## sfx

**sfx** synthesizes sound effects the same way — by **data, not by hand**. You describe a
sound as layers (a sweep, a tone, a burst of noise) with envelopes, and it renders the
`.ogg` plus a **waveform image** so you can verify it at a glance (I can't hear, so I look).

- **synth_sfx** is the heart: a declarative JSON spec — oscillators, sweeps, noise, FM,
  envelopes, and shaping like bitcrush — becomes a finished effect in one call. Ambience works the
  same way: a bed that loops with no seam, details scattered at random moments, and a loudness
  target in LUFS so it sits under the effects.
- **synth_bank** makes a whole set in one call, with variants, and lays the loudness of every file
  side by side so a set can be balanced before it reaches the game.
- **waveform** draws any audio file's wave so its attack, body and tail are visible.
- **encode** converts between formats, and **inspect** reports peak, RMS, clipping, duration and the
  perceived loudness, with notes for whoever cannot hear the file: how much of it has a clear pitch,
  how bright it is, and whether a steady tone runs under it like a drone.
- **sfx_guide** carries general SFX-design principles (anatomy, techniques by intent), so the
  server is self-contained.

The same spec makes anything — a coin, a laser, an explosion, a jump, a UI click. Output is
configurable (format, sample rate, channels, normalization) with sane defaults (peak 0.9,
ogg, 44100, mono). It prefers **ffmpeg** when available and falls back to **soundfile**, so
it always works.

It is written in Rust, with a Python part (soundfile) that decodes compressed audio and encodes it
when ffmpeg is missing. See [`servers/sfx`](servers/sfx).

## modkit

**modkit** is the odd one out — **domain-specific** rather than agnostic. It helps with
**multiloader mod workspaces**: the mechanical, repetitive half of mod-dev that complements
`minecraft-dev` (which handles API/decompile). It finds version folders by their Gradle layout,
whatever their name, and **hardcodes no mod name and no house rule**: whether shared code lives in
`common/`, which loaders a Minecraft version carries, the mixin prefix and how JSON files end are read
from the workspace's other mods. All tools are read-only.

- **list_mods** inventories every mod, its version folders and their loaders, flagging the most recent.
- **loader_sync** compares the loaders' Java and reports same-path files that differ — to spot
  "ported the fix to fabric but a loader kept the old copy" (entrypoints differ by design).
- **mod_info** reads `gradle.properties` and the Java version expected for that MC version.
- **check_structure** / **check_json** / **check_access** validate the folder against Minecraft's
  facts (Java per version, the AW header) and against the workspace's own conventions, each shown
  with how many version folders agree (mixins.json and AW/AT parity across loaders too).
- **find_symbol** locates an API across all loaders — handy when migrating versions.
- **port_plan** plans a port to the next Minecraft version from what the mods already ported did
  (every `gradle.properties` change with how many mods made it), and **release_check** checks a
  folder before publishing: changelog, a version that skips or goes back, game versions, tokens and
  whether Modrinth already has it.
- **decompile_guide** carries the strategy for reading the MC/loader API with `minecraft-dev` and
  `mcmodding-mcp` — per-loader decompile jars and merge steps (including the NeoForge sources-jar
  step), vanilla source, and migration references (primers, misode, mcasset). It points; it never
  decompiles itself.

It is written in Rust, like i18n, devkit and uikit: a static binary the plugin downloads for your system
from this repository's GitHub releases on its first start. See [`servers/modkit`](servers/modkit).

## i18n

**i18n** keeps your translations healthy — in sync, complete and consistent. It works on
JSON locales, **flat** (Minecraft `lang/*.json`) or **nested** (`react-i18next`), flattening
nested objects to dot-paths so both compare the same way. Read-only.

- **locale_diff** reports, per locale, which keys are missing vs the base and which are extra —
  the "every key in one must exist in the others" check.
- **completeness** gives the translated percentage per locale.
- **check_format** flags placeholders (`{name}`, `%s`) that differ between a key's translations,
  and empty values.
- **find_unused** crosses keys with the code: used-but-undefined (broken) and defined-but-unused
  (dead), with configurable `t()`/`tr()` patterns; a key named as a whole string in a map or built
  from a prefix counts as used.
- **i18n_guide** carries the conventions (no hardcoded strings, locales in sync, key naming).

It was the first server written in Rust: a static binary of about 4 MB, ready in a hundredth of a
second, that the plugin downloads for your system from this repository's GitHub releases on its first
start. See [`servers/i18n`](servers/i18n).

## devkit

**devkit** carries **your development conventions** and the checks that verify them, across
stacks (Java, Kotlin/Compose, TS/React, GDScript, Python). The guides say what to follow; the
tools look at the real code and history. Read-only.

- **conventions** returns your rules by topic: commit, code (no comments, latest versions), dry,
  hardcoding, limits (capacities a growing value will hit), design (tokens), spacing (one spacing +
  type scale, symmetry), format (imports, indentation, JSON style), patterns, docs, naming. Without a topic it answers the index, and a
  misspelt topic gets the closest name, never the whole guide.
- The **core rules** (code, commit, ssot, dry) reach every session on their own: a `SessionStart`
  hook prints them when the session starts, resumes or compacts, so they survive compaction
  without being asked for again.
- **review** is the one call to make when a task is done: every check below over the files git sees
  changed (against HEAD or a branch), split into what the change introduced and what was already
  there, so the answer is the work's own findings instead of the whole tree's history. With
  `linters=true`, for the work of the session itself, the linters the project configures (ruff, mypy,
  eslint, tsc, svelte-check) run in the same call, in parallel, and are split the same way; they load
  the project's configuration and plugins, so they stay off for code someone else wrote.
- **commit_style** reads the repo's git log so a new commit message matches the existing style —
  no Co-Authored-By.
- **find_hardcoded** flags colors (`#hex`, `Color(0xFF…)`, any stack, Svelte/Vue/CSS styles included),
  web `px`/`rem` values and raw Tailwind classes that belong in a token file (Compose `.dp` spacing is
  idiomatic, not flagged); private members, links, selectors and token definitions are not colors.
- **find_inconsistent** snapshots the spacing and text-size scales actually in use and flags what
  breaks consistency: rare one-off values, spacing off a base grid, and Tailwind arbitrary `[Npx]`.
- **find_format** catches AI-typical format breaks formatters miss: inline fully-qualified class
  names (import them), unused imports, tab/space mixed indentation, and JSON indent-style outliers.
- **find_duplication** surfaces repeated blocks to unify (DRY): occurrences per file and the
  largest blocks, with a `detail` switch for the full list. **find_format** cuts its lists the same
  way and keeps every count complete.
- **find_comments** finds what the no-comments rule forbids: every comment line or block, except what a
  tool reads (linter pragmas in line or block form, SQL migration markers such as dbmate's
  `-- migrate:up`, PEP 723 metadata, JSDoc type annotations) and except generated files, and the
  docstrings that run over one line or 100 characters, only repeat the name they describe or carry
  rationale. Python is read with its tokenizer and ast; `//`, `/* */`, `<!-- -->`, `--` and `#`
  families by line. The same detector runs from a `PostToolUse` hook after every `Edit` or `Write`:
  when the edit introduced comments it answers with the lines and the rule, otherwise it stays silent.
- **find_limits** finds the ceilings a value that keeps growing will hit one day: `lpad`/`rpad`/`to_char`
  that cut a longer value (a counter padded to five digits collides at 100,000), years reduced to two
  digits, length caps shorter than what the issuer allows (names, emails, phones, ids another system
  issued, ticket and invoice numbers), 16-bit counters, `LIMIT`s in jobs that never page and next
  numbers from `COUNT(*) + 1`. Each hit says what it holds; migrations are read in order, so what a
  later one changed or dropped is not reported.

The conventions were extracted from your real projects (backstube-web, cconnect, vorenth, mods).

It is written in Rust, its hooks included, like i18n, modkit and uikit. See [`servers/devkit`](servers/devkit).

## study

**study** is the academic counterpart — it helps produce study and coursework **by data**, for
**any field and any language**. It distills the reusable half of an academic-work assistant into
tools, and for the parts it doesn't reimplement (documents, slides, deep research, diagrams) it
tells you exactly what to install.

- **writing_check** is the heart: it catches "AI tells" in a draft — em dashes, filler, negative
  parallelism, the rule of three, tell-tale vocabulary, vague attributions, meta-commentary,
  chained transitions and stacked hedging — in **English and Spanish**, with a 0-100 score.
- **burstiness** measures sentence-length variation, the uniformity detectors actually penalize.
- **grammar_check** runs a local [LanguageTool](https://languagetool.org) (open source, 30+
  languages) over the finished text and returns every finding with its line, message, replacements
  and category. It judges nothing: names and technical terms flagged as spelling stay the author's
  call. The three checks run once over the whole text, never paragraph by paragraph.
- **organizer** draws a graphic organizer from its content: 21 kinds (maps, trees, fishbone,
  sequences, cycles, timelines, comparisons, Venn, pyramids, figures...) in three styles, with the
  text measured so it never leaves its box. In a PowerPoint it becomes native, editable shapes in the
  template's own colors; in Word, a figure. **concept_map** draws the plain concept map.
- **cite** formats APA 7 references and BibTeX from fields, or resolves a DOI to BibTeX.
- **check_links** opens every URL of a reference list, a `.bib` or a work folder before delivery and
  reports the ones that do not answer, with their status, where they appear and the latest Internet
  Archive copy as the URL to cite instead. A dead link is the most common way a real source reads as
  an invented one.
- **render_document** builds the deliverable from a spec. **docx**: editable Word on the
  institution's own template — its cover, logos, headers, styles and margins stay, the cover texts
  are replaced, the content follows with its styles (or a clean Word file from scratch). **pptx**:
  editable PowerPoint on a template's layouts and master. **report** and **slides**: ReportLab PDFs
  (navigable outline, fine tables, vector charts, two columns; a 16:9 deck with reveal builds). No
  TeX, no browser, no Office — it all ships with the server. **template_inspect** reads a
  template first and says what to replace and which layouts exist. **to_pdf** turns the Word or
  PowerPoint deliverable into its PDF through a Gotenberg server or a local LibreOffice, dropping
  the blank pages a section inserts unless asked to keep them. **document_inspect** checks a finished
  PDF, PowerPoint or Word file before it is delivered: pages, sizes in mm, blank pages, metadata,
  every font and whether it is embedded, a page's text, and one image of the chosen pages to see how
  they look. **final_check** runs the three text checks in one call over the finished file and says
  the slide, section or page of each finding.
- **compress** makes a PowerPoint, Word, PDF or image smaller in a copy, without touching the
  original: every pixel kept by default, or just under an upload limit, lowering each photo only as
  much as needed and saying by how much.
- **image_search** looks for real images in Wikimedia Commons and Openverse, only those whose license
  allows reuse, and shows them in one numbered sheet; **image_fetch** downloads the chosen ones with
  their credit line. AI generation is only for when you explicitly ask.
- **study_guide** carries the writing, citation, structure, visual, images, slides, documents and
  assignment conventions: how to read a brief that arrives as a photo and confirm it, and the rule
  to **ask what the institution expects** before building (Word on its template, pandoc for prose
  with automatic citations, Typst for strict APA, ReportLab for a designed PDF, PowerPoint on its
  template or Touying for a deck); **toolkit** is the ecosystem catalog (what to install, which needs a
  key, how to configure it), with no browser-based tool in it: Typst, mmdr, resvg and oxipng are single
  binaries that `setup.py` fetches for the system.
- **workspace_init**, **area_add**, **reference_add** and **workspace_status** scaffold a reusable,
  **multi-area** study workspace — shared conventions, templates, tools and memory, one folder per
  subject with its own knowledge base, reference library, one folder per work and an `out/` for
  the final files. `workspace_status` reports what is really there: works, scripts, deliverables,
  templates, shared tools, work files by status and the `.bib` entries a strict BibLaTeX reader
  refuses (a repeated key, a year that is not four digits). A PDF added as a source is converted in
  reading order and cleaned of repeated headers, page numbers, broken lines and ligatures before
  it reaches the library.

It carries **no subject knowledge** — you pick the field. The plugin also brings the **OpenAlex**
and **Semantic Scholar** research servers, pinned to a version, and its options
(`claude plugin configure study@custom-mcps`) hold the optional keys and where LanguageTool and
Gotenberg are;
`servers/study/setup.py` installs the rest of the toolkit. The server never stores secrets.

It is written in Rust; only ReportLab, python-docx, python-pptx and pdfium stay in a Python part the
binary starts when a call needs them. See [`servers/study`](servers/study).

## buildkit

**buildkit** is the 3D counterpart of `pixelart` — it designs **low-poly 3D structures by data**
(buildings, houses, walls, trees, props). Same loop: gather references, follow the principles, define
the structure by spec, **preview** it, **check** it. Free and self-contained (**no GPU, no paid
services**); it doesn't sculpt detailed/organic art and doesn't do a final render — the engine does
that.

- **design_guide** carries the principles: blockout first, the silhouette readability gate, real-world
  proportion/scale, composition, limited palette, directional light, consistency.
- **search_reference** builds a reference brief (queries incl. plans/elevations, what to extract, how
  to translate) — it points; the host agent runs the queries with its own web tools.
- **render_preview** projects the spec to an **isometric flat-shaded** image, or a **silhouette** for
  the readability test — a software painter's renderer, deterministic, headless. Groups take faceted
  round and ball parts, rotation, and repeat, radial and mirror copies, so symmetric builds are data.
- **check** validates proportion/scale, door fit and palette size.
- **godot_def** emits a Godot-ready def — for a building it matches the keys of a runtime builder
  (`size`, `height`, `roof_height`, `wall_color`, `door`), otherwise a primitives def + a GDScript builder.

It fits a procedural Godot pipeline (spec `def` → primitives), the same shape as a project's own
`house_builder`.

It is written in Rust. See [`servers/buildkit`](servers/buildkit).

## uikit

**uikit** is interface design **measured, not argued**. It reads a theme's design tokens, works out
which colors the code really puts together, checks those pairs against WCAG, measures a mockup
against the design the app's code really uses, and packs a mockup into one self-contained file.
Framework-agnostic and dependency-free; it only reads, except `bundle_mockup`, which writes the
bundled copy and nothing else.

The contrast maths is four lines; the reason this exists is the other half. A report is only worth
reading when the pairs in it are the ones the interface actually draws, and those are written in the
code, not in a table somebody typed. So the pairs come from three places: the **naming** (a token
called `on-surface` says where it belongs), a **variant map** (in a `tva`/`cva` block, the variant
that styles a surface and the one that styles its text), and **classes used together** in the same
attribute.

- **read_tokens** reads the three shapes a theme ships in: a source object (`light: {...}` /
  `dark: {...}`), a theme JSON (a `colors` map, as a pack carries it) and CSS custom properties.
  Colors may be `#hex`, `rgb()`, `hsl()`, `oklch()` or `oklab()`.
- **find_pairs** reports which pairs are in play and **how each one was found**, with file and line.
- **check_contrast** measures every pair of every theme: 4.5:1 for text, 3:1 for large text and for
  anything that reads as a border. A translucent token is composited onto what sits behind it, so a
  `#ffffff0d` hover is measured as the eye sees it; decorative tokens (logo, shadow, scrollbar) are
  skipped, because a brand mark owes no ratio.
- **design_guide** carries the usability heuristics, the psychology laws each from its primary
  source, the thresholds behind the numbers (WCAG 2.2, Material) and, under `mockup`, the procedure
  for a mockup: ask the user first and wait, discover the app's design by reading and counting, build
  with its values, measure it, deliver one self-contained file. The server's instructions carry the rule: a new
  screen, a new panel or a redesign that touches more than one component starts by asking whether to
  make a mockup, because a mockup takes time; a change to a single control needs none.
- **check_mockup** is that measurement. It knows no app: it reads what the code says about its own
  look (CSS, Tailwind classes on their default scale, Compose `dp`/`sp`, theme JSON, the font and icon
  packages among the dependencies) and lists every color, CSS variable, font family, length (spacing,
  size, type, radius), shadow and icon library the mockup uses that the app never does, each with the
  closest value the app does use. Layout offsets over 200 px, pill radii, black and white at any
  opacity and the fallbacks of a font stack are not reported. It judges nothing. The mockup's CSS
  includes the local stylesheets it links.
- **bundle_mockup** writes one self-contained copy of a mockup, to hand over or open anywhere without
  its folder or a connection: stylesheets with their `@import`, scripts (deferred ones at the end of
  `<body>`), images, `srcset`, favicons, CSS `url()` fonts and backgrounds, an SVG sprite copied into
  the page, and Google Fonts or CDN files downloaded from public hosts with a size cap and only the
  font subsets the text uses. Local files only from the mockup's folder and only web types. What
  cannot be inlined safely (module imports, `fetch()`, `import()`, frames, media) is reported with
  file and line, and the result is verified: every reference left in it is accounted for.
- **review_context** gathers the evidence for the four heuristics that leave a trace in the code
  (a mutation with no loading state, a delete with no confirmation, an exception rendered raw,
  copy outside i18n) and stops there — the tool supplies the evidence, the reviewer the judgement,
  the same split `commit_context` makes. The other six are a read, not a measurement.
- **contrast** is the one-off: two colors in, the ratio and the AA/AAA verdicts out.

It is written in Rust, like i18n, modkit and devkit. See [`servers/uikit`](servers/uikit).

## Structure

```
custom-mcps/
├── .claude-plugin/  # marketplace.json (every server as a Claude Code plugin)
├── .github/         # rust.yml: builds the Rust servers for six targets and publishes their releases
├── Cargo.toml       # Cargo workspace of the servers and their shared crates
├── crates/          # compat (Python's semantics in Rust), pyworker (runs a server's Python part), sources (a project's own files), web (HTTP)
├── pyproject.toml   # uv workspace of the servers' Python parts and the test suite
├── servers/         # each one a server (its crate in src/, a Python part in worker/ if it needs one) and a plugin
│   ├── pixelart/    # draw / inspect / verify pixel art — Rust (rmcp): grid, ramps, shading, outline, preview
│   ├── sfx/         # synthesize sound effects — Rust (rmcp) + a Python part for soundfile (compressed audio)
│   ├── modkit/      # inspect / validate multiloader mod workspaces — Rust (rmcp): scan, gradle.properties, loader compare
│   ├── i18n/        # keep translation locales in sync — Rust (rmcp): parse locales, diff, completeness, placeholders
│   ├── devkit/      # development conventions + checks — Rust (rmcp): guides, commit style, hardcoded/duplication/comment/capacity checks
│   ├── study/       # academic study work by data — Rust (rmcp) + a Python part for ReportLab, Word, PowerPoint and pdfium
│   ├── buildkit/    # design low-poly 3D structures — Rust (rmcp): spec->primitives, iso/silhouette renderer, principles
│   └── uikit/       # interface design against WCAG — Rust (rmcp): theme readers, pair detection, WCAG contrast, mockup check and bundle
├── scripts/         # register.py (every server at user scope), pin.py (each plugin's constraints.txt)
└── tests/           # workspace test suite (pytest)
```

## Setup

```bash
uv sync             # create the venv and install every workspace member
uv run pytest       # run the test suite (it builds the Rust servers with cargo and drives them over MCP)
```

### Per-server setup (optional)

Servers that lean on an external integration ship their own `servers/<name>/setup.py` — each is
self-contained (no server references another's) and leaves an already-present dependency alone:

```bash
uv run python servers/study/setup.py [--all]   # the full academic ecosystem (its own toolkit)
uv run python servers/sfx/setup.py             # ffmpeg (optional; soundfile fallback otherwise)
uv run python servers/pixelart/setup.py        # the complementary pixel-art-sprites skill
uv run python servers/modkit/setup.py          # register the minecraft-dev MCP (decompiling)
```

## Use it from Claude Code

Register a server once at user scope and it's available in every session — the tools
show up as `mcp__pixelart__*`. Build its binary, then register it; launch is just the server
process, ready in a fraction of a second:

```bash
cargo build --release -p pixelart-mcp
claude mcp add pixelart -s user -- /path/to/custom-mcps/target/release/pixelart-mcp
```

A server with a Python part (study, sfx) also needs to know where that part lives, and `uv` on PATH
to run it:

```bash
claude mcp add study -s user -e PLUGIN_ROOT=/path/to/custom-mcps/servers/study -- /path/to/custom-mcps/target/release/study-mcp
```

Or register **every** server in the workspace at once — it discovers each one under
`servers/` and adds its release binary at user scope, with `PLUGIN_ROOT` where it needs one:

```bash
cargo build --release --workspace
uv run python scripts/register.py
```

## Install as a Claude Code plugin

Every server is also a plugin in this repository's marketplace (`custom-mcps`), so it installs
in one step, with no checkout and no `claude mcp add`:

```
/plugin install devkit --marketplace jahirxtrap/custom-mcps
```

Or add the marketplace once and install the ones you want:

```bash
claude plugin marketplace add jahirxtrap/custom-mcps
claude plugin install devkit@custom-mcps
```

The plugin carries its server's launcher and runs the copy Claude Code installed, with `uv run` (it
needs [uv](https://docs.astral.sh/uv/)), so it stays on the version you installed until you update the
plugin. On the first start of each version it downloads the server's binary for your system from the
GitHub release and is ready in a fraction of a second after that. A server with a Python part (study,
sfx) runs it only for the calls that need it; the first such call installs the packages its
`constraints.txt` pins, once. Its tools show up as `mcp__plugin_devkit_devkit__*`. Use one route per
server, the plugin or `claude mcp add`, not both. The per-server setup scripts above are still their own
step.

## Add a server

Drop a folder under `servers/<name>/` with its crate (`Cargo.toml`, package `<name>-mcp`, an `rmcp`
server in `src/`), add it to the root `Cargo.toml` and exclude it from the uv workspace, and copy
`launch.py` from another server. Give it a `.claude-plugin/plugin.json`, a `.mcp.json` and its entry
in `.claude-plugin/marketplace.json` too (the test suite checks the three agree). The contributor guide
lives in [CLAUDE.md](CLAUDE.md).

## License

MIT — see [LICENSE](LICENSE).
