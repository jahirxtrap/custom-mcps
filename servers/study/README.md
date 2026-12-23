# study

An **area-agnostic, language-agnostic** MCP server for academic and study work. It distills the
reusable half of an academic-work assistant into tools: catch "AI tells" in writing, check spelling
and grammar through a local LanguageTool, write editable Word and PowerPoint on the institution's own
template and turn them into PDF, draw graphic organizers by data, make a file smaller for an upload
limit, format citations, typeset professional PDFs and decks, find free images with their credit, and
scaffold a multi-area study **workspace**. It carries no subject knowledge; you choose the field. For what it doesn't reimplement (Word, deep research, diagrams),
the `toolkit` tool tells you exactly what to install.

Written in Rust on [`rmcp`](https://docs.rs/rmcp): one binary serves every tool and is ready in
about 0.01 s. Only what has no Rust equivalent runs in Python, in a short process the binary starts
when a call needs it: `render_document` (ReportLab, python-docx, python-pptx), `template_inspect`,
and the pages of a PDF in `document_inspect` and `reference_add` (pdfium). That process runs `worker/studyworker` with `uv`
on the pinned `constraints.txt`, so the first such call installs nine wheels once and the next ones
start in under a second. The writing checks, citations, links, organizers, compression, image search,
workspaces and `to_pdf` never touch Python; an organizer inside a PowerPoint is laid out in Rust too,
and python-pptx only places its shapes. Text is measured with rustybuzz (HarfBuzz), kerning included,
as Pillow does with libraqm.

## Tools

| Tool | Args | What it does |
|---|---|---|
| `writing_check` | `text` | Detect AI tells (EN+ES): em dashes, filler, negative parallelism, rule of three, tell-tale vocabulary, vague attributions, meta-commentary, chained transitions, stacked hedging, repeated sentence openings. Score + hits by category. |
| `burstiness` | `text` | Sentence-length variation (detectors penalize uniformity): mean, stdev, coefficient of variation, score. Language-agnostic. |
| `grammar_check` | `text`, `language` | Spelling and grammar through a local LanguageTool (30+ languages; `auto` detects). Markdown and pandoc markup is removed first; every finding points to the original line with the flagged text, message, replacements, rule and category, plus counts by category. Once over the finished text; names and technical terms flagged as spelling are the author's call. Needs LanguageTool (see `toolkit('grammar')`). |
| `study_guide` | `topic=""` | Embedded guidance: `writing` / `citations` / `structure` / `visual` / `images` / `slides` / `documents` / `assignment` (reading a brief that arrives as a photo). |
| `concept_map` | `spec`, `out_dir=""` | Concept map from a JSON spec to a PNG (returns the image + `path=`), following the anti-AI visual rules. |
| `organizer` | `spec`, `out_dir=""` | Graphic organizer from its content to a PNG: `map`, `radial`, `tree`, `bracket`, `fishbone`, `cause_effect`, `sequence`, `steps`, `timeline`, `cycle`, `cards`, `honeycomb`, `pyramid`, `funnel`, `target`, `venn`, `versus`, `balance`, `quadrants`, `temple`, `figures`; styles `solid`, `soft`, `outline`. The text is measured to stay inside its box and `warnings` names what does not fit. The same object goes in `render_document`, where PowerPoint gets native, editable shapes. |
| `final_check` | `text=""`, `path=""`, `language` | The three checks in one call over the finished file (`.pptx`, `.docx`, `.odt`, `.odp`, `.pdf`, Markdown or text) or the words in `text`: a summary line plus the writing, burstiness and grammar reports, each finding with its slide, section or page. |
| `render_document` | `spec`, `out_dir=""` | Build a document or deck. `format='docx'`: editable Word on the institution's template (its cover, logos, headers, styles and margins stay; cover texts replaced; content appended with its styles) or from scratch. `format='pptx'`: editable PowerPoint on a template's layouts (title, bullets with levels, photo beside or behind with `image_side`, table, notes per slide). A template whose design is drawn on its sample slides, not in its layouts, is worn through `looks`: the sample slide behind each kind of slide and where its title and content go. `organizer` in a slide draws a graphic organizer with native shapes in the template's colors; a block of type `organizer` puts it as a figure in Word and in a report. `format='report'` and `'slides'`: ReportLab PDFs (outline, vector charts, images, two columns; 16:9 deck with reveal builds). A table is `table: {header, rows}` (or `header` and `rows` loose) in every format; the file takes the format's extension, and `ignored` names the keys a block or slide does not use. |
| `template_inspect` | `path` | What a `.docx` or `.pptx` template offers: sections and margins, the styles it really uses and whether the ones `render_document` needs exist, the texts of cover, headers, footers and text boxes (what to replace or remove; a long text is clipped to 160 characters, and that clipped text works as a prefix in `remove`), or the slide size, every layout with its placeholders and the sample slides, with `full_picture` on those whose design is a picture. Changes nothing. |
| `to_pdf` | `path`, `out_dir=""`, `skip_empty_pages=true` | The PDF of a Word, PowerPoint or other office file, next to it or into `out_dir`, through a Gotenberg server (`gotenberg_url`) or else LibreOffice's `soffice` on PATH. `skip_empty_pages` drops the blank pages a section that starts on an odd page inserts; `false` keeps them for double-sided printing. Answers the path, the converter and the page count, or `available=false` with how to get a converter. |
| `document_inspect` | `path`, `pages=""`, `text=false`, `render=true`, `out_dir=""` | A finished PDF, PowerPoint, Word or other office file checked in one call (an office file is converted on the way, as `to_pdf` does, and nothing is left behind): page count, page sizes in mm with the paper they match and their orientation, blank pages and, for a PDF, metadata and every font with whether it is embedded. `pages` (`1-3,7`, all by default) picks the pages of `text` (their text, read by pdfium) and of the sheet `render` draws: one image of up to 12 pages in a grid with their numbers, a single page large enough to read. |
| `cite` | `fields=""`, `doi=""`, `language=""` | APA 7 reference + in-text + BibTeX from fields, or resolve a DOI to BibTeX (network). Types: article, book, chapter (with editors), thesis, report, web (or online); an author in braces or `{"name", "group": true}` is an institution, written whole; `ignored` names the fields the type does not use and `warnings` the names of three or more words without a comma, which read as a person. `language` (any CSL locale: `es`, `de`, `pt-BR`...) writes APA's fixed words in that language and reads its month names. |
| `check_links` | `text=""`, `path=""` | Open every URL in a text or under a path (a `.bib`, a Markdown file, a work folder; DOIs as doi.org links) and report the ones that do not answer: status or error, `file:line`, and the latest Internet Archive copy as the URL to cite instead. Only a 2xx passes; the status is reported, not judged. DOIs are checked at the registry; private hosts and credentialed URLs are never opened (network). |
| `compress` | `path`, `max_mb=0`, `quality=""`, `out_dir=""` | A smaller copy of a PowerPoint, Word, Excel, OpenDocument, PDF, JPEG or PNG; the original is never touched. By default nothing is lost: photos keep their exact pixels (JPEG re-coded as progressive, PNG through oxipng, PDF streams packed again, duplicates shared). `quality='screen'` scales photos to the size they are shown. `max_mb` lands just under a limit, sharing the budget so the worst photo is as good as possible. The answer gives the similarity of each change (1 is identical). A signed or protected file is refused, and a copy that is not smaller is not written. |
| `image_search` | `subject`, `kind=""`, `license=""`, `orientation=""`, `min_width=0`, `count=0`, `out_dir=""` | Real images of a subject in Wikimedia Commons and Openverse, only those whose license allows reuse: one numbered sheet of thumbnails and the id, title, author, license, size and page of each (network). |
| `image_fetch` | `ids`, `out_dir`, `max_px=1920` | Download the chosen images, scaled for a slide, with their credit line, added to `credits.md` in that folder (network). |
| `toolkit` | `topic=""` | The ecosystem to install (documents, slides, research, citations, diagrams, typst, images, video, humanize, grammar): commands, API keys, how to configure them. |
| `workspace_init` | `path`, `areas=""` | Scaffold a multi-area study workspace (conventions, styles, memory, areas, one `requirements.txt` for every work's scripts, `tools/paths.py`) with a generated CLAUDE.md. |
| `area_add` | `path`, `name` | Add a study area with its knowledge base and reference library. |
| `reference_add` | `path`, `area`, `fields`, `file=""`, `language=""` | Register a reference (BibTeX + index row, copy source, convert it to readable Markdown: PDFs read by pdfium, every Unicode character kept, plus a cleanup of repeated headers, page numbers, broken lines and ligatures; other formats through pandoc). A key the area's `.bib` already holds gets the next year suffix (`doe2024a`); a year that is not four digits is left out and a month is written as BibLaTeX reads it; `%`, `&` and `#` are escaped, and `ignored` names the fields left out. |
| `workspace_status` | `path` | What the workspace really holds: per area its references, sources, works by folder, scripts and deliverables by type, and the `.bib` entries a strict BibLaTeX reader (Typst, biber) refuses or splits (a name of three or more words with no comma); at the root the templates, the shared `tools/` modules with their docstring line, and the work files by status. |

## The workspace

`workspace_init` builds a reusable, **multi-area** study space (a student can carry several
subjects at once):

```
<workspace>/
├── CLAUDE.md              # how to work here: briefs, engines, generators, templates, memory
├── conventions/          # writing-rules.md (anti-AI) + citation-apa.md
├── styles/apa.csl        # APA style for pandoc (downloaded by setup)
├── templates/            # the institution's .docx and .pptx formats, paper-apa7.typ, concept-map-example.json
├── tools/                # modules shared by several works, listed by workspace_status from their docstring;
│                         # paths.py gives a script its area's out/ folder (out_dir(__file__))
├── requirements.txt      # what the works' scripts import, installed once into one .venv
├── memory/               # profile.md, log.md (open items) and works/ (one file per delivered work, with frontmatter)
├── areas/<area>/         # knowledge.md, references.bib, library/{INDEX.md,sources/,md/,images/},
│                         # documents/<work>/ and slides/<work>/ (scripts + intermediates), out/ (final files)
├── external/video-audio-mcp # ffmpeg-based editing MCP, cloned by setup --all
├── .mcp.json             # the video-audio entry, added to what it holds, when setup --all cloned it
└── .claude/skills/        # project-scoped skills
```

The structure, folder names and conventions are **English**; the *output* (essays, diagram labels,
bibliography) is produced in the **language the user asks for**. Shared conventions, styles and
memory live at the root; each area keeps its own knowledge base and bibliography. The generated
`CLAUDE.md` tells Claude how the work really arrives and leaves: read a brief that comes as a photo
and confirm it before building; ask what the institution expects and pick the engine for that
answer; keep every institutional format in `templates/` and inspect it once; build what no tool
produces with a script, one folder per work, content apart from assembly, shared helpers in
`tools/`; apply the anti-AI rules and `final_check` once on the finished text; cite in APA from the
area's `references.bib` and open every link of the reference list with `check_links` before
delivering, citing the archived copy of one that no longer answers; and keep `memory/` light:
profile and open items at the start of a session, one file per delivered work with frontmatter.

A dead link is the most common way a real source reads as an invented one. The reference list of a
work is usually copied from the bibliography, and the bibliography was written when the site
answered; months later the reader gets a 403 and concludes the citation was made up. `check_links`
settles it: a URL that still answers passes, one that does not comes back with its status and the
latest capture the Internet Archive holds, which APA 7 accepts as the URL of an archived version. A
DOI is asked at the registry, not at the publisher, so a registered DOI passes where the publisher
refuses robots and an unregistered one is caught. The check reads what a reference list may carry
and nothing else: non-http(s) URLs, URLs with credentials and non-public hosts are never opened,
a redirect to one is refused, and a URL with a credential-like parameter is never sent to the archive.

## Setup, keys and LanguageTool

The plugin brings three servers: `study` itself, `openalex` (open catalog of papers and citation
graph, through `@cyanheads/openalex-mcp-server`) and `semantic-scholar` (`semantic-scholar-mcp`),
both pinned to a version and started with `npx` and `uvx`. Everything they can take from you is a
plugin option, set with `claude plugin configure study@custom-mcps` or from `/plugin`:

| Option | What it is |
|---|---|
| `languagetool_url` | A LanguageTool server you keep running, for `grammar_check` (sub-second checks). |
| `languagetool_home` | The unzipped LanguageTool folder, used when no server is set (one JVM start per check; Java 17+ on PATH). |
| `gotenberg_url` | A Gotenberg server, for `to_pdf` and `document_inspect`; empty means LibreOffice's `soffice` on PATH. |
| `openalex_mailto` | Email sent to OpenAlex as `mailto=` (its polite pool). |
| `openalex_key` | Free OpenAlex account key, raises the rate limits (stored in the secure store). |
| `semantic_scholar_key` | Optional Semantic Scholar key, raises the rate limits (secure store). |

All of them are optional: without a LanguageTool location `grammar_check` answers that it is not
available and points to `toolkit('grammar')`, and without Gotenberg or LibreOffice `to_pdf` answers
the same and points to `toolkit('documents')`; without keys the research servers run on their
anonymous limits. `openalex` needs Node 24 or later (its own requirement), `semantic-scholar` needs
`uv`. The first start of each downloads its package, which can take longer than the 30 s Claude Code
waits for a server; `setup.py` starts them once so they are cached before the first session. A standalone registration takes the same values as `LANGUAGETOOL_URL`,
`LANGUAGETOOL_HOME`, `GOTENBERG_URL`, `OPENALEX_MAILTO`, `OPENALEX_API_KEY` and `SEMANTIC_SCHOLAR_API_KEY` in the
environment. The server never stores secrets.

The `toolkit` tool is the catalog of everything else; `servers/study/setup.py` is its executable
form. `servers/study/setup.py --workspace <dir> [--all] [--skills-from <dir>]` keeps that inside
one workspace, and registers no server there: the plugin provides them, so the workspace works the
same however the server is installed. **Basics** write `TOOLKIT.md`, add `.env` and `.venv/` to
the workspace's `.gitignore` (the lines already there stay), download `styles/apa.csl`, create
`.claude/skills/`, and install the light tools: the official release binaries of Typst
(APA papers with versatile-apa, decks with Touying), `mmdr` (Mermaid diagrams), `resvg` (SVG to
PNG) and `oxipng` (smaller PNGs) into `~/.local/bin`, picked for the system and architecture, about
70 MB together, no browser and no Node. **`--all`** also clones the `video-audio` MCP into
`external/`, installs the system CLIs (pandoc, ffmpeg, graphviz), and installs skill plugins via
`claude plugin install` (deep-research via superpowers). Plugin skills install at user
scope and apply everywhere; `--skills-from` copies your own skill folders in for a portable bundle.

## Choosing an engine

There is no default. Before building a document or a deck, the server's guidance tells Claude to
**ask** which engine fits:

| Deliverable | Engine |
|---|---|
| Word on the institution's format: cover, logos, headers and styles kept, content added | `render_document` docx + `template_inspect` |
| Long Markdown prose with automatic APA citations from `.bib` | pandoc (+ `--reference-doc`) |
| Strict APA 7 paper or thesis, references read from `.bib` | Typst + versatile-apa (`templates/paper-apa7.typ`) |
| Designed PDF: report, dossier, data-driven document | `render_document` report (ReportLab) |
| PowerPoint on the institution's template, editable | `render_document` pptx + `template_inspect` |
| Visual deck without an institutional template | Touying (Typst) |
| Technical deck: vector charts, reveal builds, exact layout | `render_document` slides (ReportLab) |
| The PDF of a Word or PowerPoint deliverable | `to_pdf` (Gotenberg or LibreOffice) |

ReportLab, python-docx and python-pptx ship with the plugin's Python part (wheels `uv` installs on
its first use) and need no system install: no TeX, no browser, no Office. None of them reads BibTeX or
processes CSL — build the reference strings with `cite` or pandoc first, then pass them in. The
institution's format is a file the student hands over once, kept in `templates/`; the server knows
how to open one and write on it, never whose it is.

## Output contract

`concept_map` returns a standard image block plus a `path=<abs> mime=image/png size=NxN` line;
`organizer`, `document_inspect` and `image_search` add their JSON report after them. `render_document` writes a PDF and returns JSON with its path, format and page count; `to_pdf`
returns JSON with the PDF's path, the converter and the page count. The server
stays UI-agnostic; rendering the artifact to a user is the host agent's job.

The Rust sources are in [`src`](src) and the Python part in [`worker/studyworker`](worker/studyworker).

## Install as a Claude Code plugin

```
/plugin install study --marketplace jahirxtrap/custom-mcps
```

The plugin needs [uv](https://docs.astral.sh/uv/), which runs `launch.py`: on the first start of each
version it downloads the binary for your system (Windows, macOS or Linux, x86_64 or ARM64) from this
repository's GitHub release `study-<version>`, checks it against the release's `SHA256SUMS`, keeps it
in the plugin's `bin/` folder and starts it; later starts run the kept binary. Its `PLUGIN_ROOT`
setting tells the binary where the Python part lives. It stays on that version until you update the
plugin. It also starts the `openalex` and `semantic-scholar` research servers (pinned versions,
through `npx` and `uvx`), and its options hold the keys and the LanguageTool location (see above). Its
optional toolkit setup is still its own step.

Build it from a checkout with `cargo build --release -p study-mcp` (the binary lands in
`target/release`); `scripts/register.py` registers that binary with `PLUGIN_ROOT` pointing at this
folder, see the [root README](../../README.md#use-it-from-claude-code).
