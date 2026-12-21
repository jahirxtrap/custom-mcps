use crate::assets::{
    ASSIGNMENT_GUIDE, CITATION_APA, DOCUMENTS_GUIDE, IMAGES_GUIDE, SLIDES_GUIDE, STRUCTURE_GUIDE, VISUAL_GUIDE,
    WRITING_RULES,
};

const GUIDES: &[(&str, &str)] = &[
    ("writing", WRITING_RULES),
    ("citations", CITATION_APA),
    ("structure", STRUCTURE_GUIDE),
    ("visual", VISUAL_GUIDE),
    ("images", IMAGES_GUIDE),
    ("slides", SLIDES_GUIDE),
    ("documents", DOCUMENTS_GUIDE),
    ("assignment", ASSIGNMENT_GUIDE),
];

const ALIASES: &[(&str, &str)] = &[
    ("brief", "assignment"),
    ("task", "assignment"),
    ("homework", "assignment"),
    ("apa", "citations"),
    ("cite", "citations"),
    ("references", "citations"),
    ("style", "writing"),
    ("anti-ai", "writing"),
    ("humanize", "writing"),
    ("organizer", "visual"),
    ("maps", "visual"),
    ("design", "visual"),
    ("image", "images"),
    ("photo", "images"),
    ("photos", "images"),
    ("picture", "images"),
    ("figures", "images"),
    ("slide", "slides"),
    ("presentation", "slides"),
    ("presentations", "slides"),
    ("touying", "slides"),
    ("deck", "slides"),
    ("powerpoint", "slides"),
    ("pptx", "slides"),
    ("document", "documents"),
    ("docx", "documents"),
    ("word", "documents"),
    ("report", "documents"),
    ("pdf", "documents"),
    ("reportlab", "documents"),
];

struct Item {
    name: &'static str,
    what: &'static str,
    install: &'static str,
    get_key: &'static str,
    configure: &'static str,
}

const TOOLKIT: &[(&str, &[Item])] = &[
    (
        "documents",
        &[
            Item {
                name: "Word on a template (render_document format='docx' + template_inspect)",
                what: "editable .docx written over the institution's own format: its cover, logos, headers, \
                styles and margins stay, the cover texts are replaced, the content follows; already installed",
                install: "bundled (python-docx, a studykit dependency); nothing to install",
                get_key: "",
                configure: "keep the institution's .docx in templates/, run template_inspect once, pass \
                template and replace in the spec. Without a template it writes a clean Word file",
            },
            Item {
                name: "ReportLab (render_document format='report')",
                what: "the professional, technical engine: designed PDFs with fine tables, vector charts, \
                navigable outline, page numbering; already installed with this server",
                install: "bundled (studykit dependency); nothing to install",
                get_key: "",
                configure: "ask the user what the institution expects before building: Word on its template \
                (docx), pandoc (.docx from Markdown + automatic citations), Typst (strict APA 7 PDF), or \
                ReportLab (designed PDF). Neither docx nor ReportLab reads BibTeX/CSL",
            },
            Item {
                name: "Typst + versatile-apa",
                what: "strict APA 7 papers (student or professional) as PDF, with the reference list read \
                from the area's references.bib; one 30 MB binary, no TeX install",
                install: "setup.py installs typst into ~/.local/bin  |  winget install Typst.Typst  |  \
                brew install typst  |  https://github.com/typst/typst/releases",
                get_key: "",
                configure: "copy templates/paper-apa7.typ into the work folder, set the area in its \
                bibliography path, then from the workspace root: typst compile --root . <work>/paper.typ \
                <area>/out/paper.pdf (packages download on the first compile)",
            },
            Item {
                name: "PDF from Word or PowerPoint (to_pdf tool)",
                what: "the PDF of a docx or pptx deliverable, next to it; skip_empty_pages drops the blank pages a \
                section that starts on an odd page inserts",
                install: "one of: a Gotenberg server (Docker image gotenberg/gotenberg) or LibreOffice (winget install \
                TheDocumentFoundation.LibreOffice  |  brew install --cask libreoffice  |  apt install libreoffice)",
                get_key: "",
                configure: "plugin option gotenberg_url (claude plugin configure study@custom-mcps), or GOTENBERG_URL on \
                a standalone registration; without it soffice must be on PATH",
            },
            Item {
                name: "Anthropic document skills (docx, pptx, xlsx, pdf)",
                what: "create and read Office documents and PDFs",
                install: "enable the document skills in Claude Code (see docs.claude.com skills)",
                get_key: "",
                configure: "",
            },
        ],
    ),
    (
        "slides",
        &[
            Item {
                name: "PowerPoint on a template (render_document format='pptx' + template_inspect)",
                what: "editable .pptx on the layouts and master of the institution's template: title, bullets \
                with levels, image, table and notes per slide; already installed",
                install: "bundled (python-pptx, a studykit dependency); nothing to install",
                get_key: "",
                configure: "keep the institution's .pptx in templates/, run template_inspect to see its layout \
                names, name one per slide in the spec. Without a template it uses the default 16:9 layouts",
            },
            Item {
                name: "ReportLab (render_document tool, format='slides')",
                what: "the technical deck: 16:9, vector charts, reveal builds, progress bar, matching the \
                report palette; already installed with this server",
                install: "bundled (studykit dependency); nothing to install",
                get_key: "",
                configure: "ask the user first: a visual deck (Touying) or a precisely typeset one (ReportLab)",
            },
            Item {
                name: "Touying (Typst package)",
                what: "styled slide decks in Typst markup: themes, step-by-step reveals, speaker notes; PDF \
                from the same typst binary, no browser",
                install: "the typst binary (see typst); the package downloads on the first compile",
                get_key: "",
                configure: "#import \"@preview/touying:0.8.1\": * and a theme, = section, == slide, #pause \
                for reveals; typst compile --root . <deck>.typ <area>/out/deck.pdf",
            },
        ],
    ),
    (
        "research",
        &[
            Item {
                name: "deep-research skill",
                what: "fan-out web search, verify, cite a report",
                install: "available as a Claude Code skill",
                get_key: "",
                configure: "",
            },
            Item {
                name: "OpenAlex MCP (openalex)",
                what: "open catalog of papers, citation graph, literature review",
                install: "bundled with the study plugin, it starts with it (needs Node 24 or later); on a standalone \
                registration: claude mcp add openalex -s user -- npx -y @cyanheads/openalex-mcp-server",
                get_key: "free, no key required; a contact email joins the polite pool and a free account key from \
                https://openalex.org/settings/api raises the limits",
                configure: "plugin options openalex_mailto and openalex_key (claude plugin configure study@custom-mcps); \
                standalone: OPENALEX_MAILTO and OPENALEX_API_KEY in its environment",
            },
            Item {
                name: "Semantic Scholar MCP (semantic-scholar)",
                what: "225M+ papers, citations, authors",
                install: "bundled with the study plugin, it starts with it; on a standalone registration: \
                claude mcp add semantic-scholar -s user -- uvx --with 'mcp[cli]<2' semantic-scholar-mcp",
                get_key: "optional; request a key at https://www.semanticscholar.org/product/api to raise rate limits",
                configure: "plugin option semantic_scholar_key (claude plugin configure study@custom-mcps); \
                standalone: SEMANTIC_SCHOLAR_API_KEY in its environment",
            },
        ],
    ),
    (
        "citations",
        &[
            Item {
                name: "pandoc + citeproc",
                what: "format citations and convert Markdown to docx/pdf; --citeproc needs pandoc 2.11+ \
                (older distro builds expect the removed pandoc-citeproc filter and fail)",
                install: "winget install JohnMacFarlane.Pandoc  |  brew install pandoc  |  \
                apt install pandoc (often too old; setup.py drops the official build in ~/.local/bin)",
                get_key: "",
                configure: "check `pandoc --version` first, then: pandoc essay.md --citeproc \
                --bibliography=references.bib --csl=styles/apa.csl -o essay.docx",
            },
            Item {
                name: "apa.csl",
                what: "APA 7 citation style for pandoc",
                install: "download from https://raw.githubusercontent.com/citation-style-language/styles/master/apa.csl",
                get_key: "",
                configure: "",
            },
        ],
    ),
    (
        "diagrams",
        &[
            Item {
                name: "mermaid-rs-renderer (mmdr)",
                what: "Mermaid diagrams (flowchart, sequence, class, state, ER, gantt, timeline, mindmap and \
                the rest, 23 types) straight to SVG or PNG, no browser",
                install: "setup.py installs mmdr into ~/.local/bin  |  brew install 1jehuang/mmdr/mmdr  |  \
                https://github.com/1jehuang/mermaid-rs-renderer/releases",
                get_key: "",
                configure: "mmdr -i diagram.mmd -o diagram.png -e png -t neutral (the neutral theme keeps it \
                sober); for a mind or concept map use the concept_map tool, whose palette follows the rules",
            },
            Item {
                name: "resvg",
                what: "SVG to PNG at any width (graphviz, d2 or mmdr SVGs into a document)",
                install: "setup.py installs it into ~/.local/bin  |  https://github.com/linebender/resvg/releases",
                get_key: "",
                configure: "resvg --width 1600 diagram.svg diagram.png",
            },
            Item {
                name: "oxipng",
                what: "shrink a PNG without losing quality before it goes into a document or deck",
                install: "setup.py installs it into ~/.local/bin  |  https://github.com/oxipng/oxipng/releases",
                get_key: "",
                configure: "oxipng -o 4 --strip safe figure.png",
            },
            Item {
                name: "graphviz (dot)",
                what: "graphs",
                install: "winget install Graphviz.Graphviz  |  brew install graphviz  |  apt install graphviz",
                get_key: "",
                configure: "",
            },
            Item {
                name: "d2",
                what: "styled diagrams",
                install: "see https://d2lang.com (installer or package manager)",
                get_key: "",
                configure: "",
            },
        ],
    ),
    (
        "typst",
        &[Item {
            name: "Typst",
            what: "the typesetter behind strict APA papers (versatile-apa) and visual decks (Touying); reads \
            .bib directly, cites with @key, compiles in a second, one binary for every system",
            install: "setup.py installs typst into ~/.local/bin  |  winget install Typst.Typst  |  \
            brew install typst  |  https://github.com/typst/typst/releases",
            get_key: "",
            configure: "compile from the workspace root with --root . so the area's references.bib and \
            figures are reachable as /areas/<area>/...; typst watch rebuilds on every save",
        }],
    ),
    (
        "images",
        &[
            Item {
                name: "Wikimedia Commons",
                what: "search free public-domain and Creative Commons images (no key, no install)",
                install: "search https://commons.wikimedia.org/w/index.php?search=<q>&title=Special:MediaSearch&type=image",
                get_key: "",
                configure: "check the license (PD/CC0 free; CC BY/BY-SA need credit) and take the full-resolution file",
            },
            Item {
                name: "Openverse",
                what: "aggregated CC and public-domain image search (no key)",
                install: "search https://openverse.org/search?q=<q>  (API https://api.openverse.org/v1/images/?q=<q>)",
                get_key: "",
                configure: "",
            },
            Item {
                name: "Google Images (reusable)",
                what: "web image search filtered to reusable licenses",
                install: "search https://www.google.com/search?tbm=isch&tbs=il:cl&q=<q>",
                get_key: "",
                configure: "",
            },
            Item {
                name: "Pollinations",
                what: "free text-to-image AI, no key, no GPU; use only when the user explicitly asks to generate/use AI",
                install: "GET https://image.pollinations.ai/prompt/<text>",
                get_key: "",
                configure: "",
            },
        ],
    ),
    (
        "video",
        &[
            Item {
                name: "ffmpeg + whisper",
                what: "cut/convert video and auto subtitles",
                install: "winget install Gyan.FFmpeg  |  brew install ffmpeg  |  apt install ffmpeg",
                get_key: "",
                configure: "",
            },
            Item {
                name: "video-audio MCP",
                what: "30+ video/audio editing tools over ffmpeg, by natural language",
                install: "git clone https://github.com/misbahsy/video-audio-mcp ; cd video-audio-mcp ; uv sync",
                get_key: "",
                configure: "claude mcp add video-audio -- uv run --directory <clone> server.py",
            },
        ],
    ),
    (
        "humanize",
        &[Item {
            name: "humanizer skill + writing_check",
            what: "rewrite to a human voice, then verify",
            install: "humanizer is a Claude Code skill; verify with the study writing_check tool",
            get_key: "",
            configure: "",
        }],
    ),
    (
        "grammar",
        &[Item {
            name: "LanguageTool (grammar_check tool)",
            what: "spelling and grammar for 30+ languages, open source and local; grammar_check drives it",
            install: "download https://languagetool.org/download/LanguageTool-stable.zip (about 250 MB) and \
            unzip it; needs Java 17 or later on PATH",
            get_key: "",
            configure: "plugin options (claude plugin configure study@custom-mcps): languagetool_home=<unzipped \
            folder> (one JVM start per check, seconds) or, after running its server with java -cp \
            <folder>/languagetool-server.jar org.languagetool.server.HTTPServer --port 8081, \
            languagetool_url=http://localhost:8081 (sub-second checks; the server stays in memory). On a \
            standalone registration the same values go in LANGUAGETOOL_HOME / LANGUAGETOOL_URL",
        }],
    ),
];

fn topics() -> String {
    GUIDES.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")
}

fn guide(name: &str) -> Option<&'static str> {
    GUIDES.iter().find(|(topic, _)| *topic == name).map(|(_, text)| *text)
}

pub fn study_guide(topic: &str) -> String {
    let key = compat::py_strip(topic).to_lowercase();
    if key.is_empty() {
        let body = GUIDES.iter().map(|(_, text)| *text).collect::<Vec<_>>().join("\n\n");
        return format!("Study guide topics: {}\n\n{body}", topics());
    }
    let alias = ALIASES.iter().find(|(name, _)| *name == key).map(|(_, target)| *target);
    guide(&key).or_else(|| alias.and_then(guide)).map_or_else(
        || format!("Unknown topic '{topic}'. Available: {}", topics()),
        str::to_string,
    )
}

pub fn toolkit_groups() -> String {
    TOOLKIT.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")
}

pub fn toolkit(topic: &str) -> String {
    let key = compat::py_strip(topic).to_lowercase();
    let groups: Vec<_> = TOOLKIT
        .iter()
        .filter(|(name, _)| key.is_empty() || *name == key)
        .collect();
    if groups.is_empty() {
        return format!("Unknown toolkit group '{topic}'. Available: {}", toolkit_groups());
    }
    let mut out = vec![
        "# Study toolkit (ecosystem)".to_string(),
        String::new(),
        "servers/study/setup.py installs the automatable items (basics by default, everything with --all; \
        skills via 'claude plugin install'). Web services (Pollinations) and proprietary skills are \
        documented here, not auto-installed. Keys are optional and live in a gitignored .env."
            .to_string(),
        String::new(),
    ];
    for (name, items) in groups {
        out.push(format!("## {name}"));
        for item in *items {
            out.push(format!("- {}: {}", item.name, item.what));
            for (label, value) in [
                ("install", item.install),
                ("key", item.get_key),
                ("configure", item.configure),
            ] {
                if !value.is_empty() {
                    out.push(format!("  {label}: {value}"));
                }
            }
        }
        out.push(String::new());
    }
    compat::py_strip(&out.join("\n")).to_string()
}
