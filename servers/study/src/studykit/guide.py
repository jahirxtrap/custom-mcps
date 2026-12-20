"""Embedded study guides and the ecosystem toolkit catalog."""
from __future__ import annotations

from .assets import (
    ASSIGNMENT_GUIDE,
    CITATION_APA,
    DOCUMENTS_GUIDE,
    IMAGES_GUIDE,
    SLIDES_GUIDE,
    STRUCTURE_GUIDE,
    VISUAL_GUIDE,
    WRITING_RULES,
)

_GUIDES = {
    "writing": WRITING_RULES,
    "citations": CITATION_APA,
    "structure": STRUCTURE_GUIDE,
    "visual": VISUAL_GUIDE,
    "images": IMAGES_GUIDE,
    "slides": SLIDES_GUIDE,
    "documents": DOCUMENTS_GUIDE,
    "assignment": ASSIGNMENT_GUIDE,
}

_ALIASES = {
    "brief": "assignment",
    "task": "assignment",
    "homework": "assignment",
    "apa": "citations",
    "cite": "citations",
    "references": "citations",
    "style": "writing",
    "anti-ai": "writing",
    "humanize": "writing",
    "organizer": "visual",
    "maps": "visual",
    "design": "visual",
    "image": "images",
    "photo": "images",
    "photos": "images",
    "picture": "images",
    "figures": "images",
    "slide": "slides",
    "presentation": "slides",
    "presentations": "slides",
    "touying": "slides",
    "deck": "slides",
    "powerpoint": "slides",
    "pptx": "slides",
    "document": "documents",
    "docx": "documents",
    "word": "documents",
    "report": "documents",
    "pdf": "documents",
    "reportlab": "documents",
}


def guide_topics() -> list[str]:
    return list(_GUIDES)


def study_guide(topic: str = "") -> str:
    key = topic.strip().lower()
    if not key:
        body = "\n\n".join(_GUIDES[name] for name in _GUIDES)
        return f"Study guide topics: {', '.join(_GUIDES)}\n\n{body}"
    if key in _GUIDES:
        return _GUIDES[key]
    if key in _ALIASES:
        return _GUIDES[_ALIASES[key]]
    return f"Unknown topic '{topic}'. Available: {', '.join(_GUIDES)}"


_TOOLKIT: dict[str, list[dict[str, str]]] = {
    "documents": [
        {
            "name": "Word on a template (render_document format='docx' + template_inspect)",
            "what": "editable .docx written over the institution's own format: its cover, logos, headers, "
            "styles and margins stay, the cover texts are replaced, the content follows; already installed",
            "install": "bundled (python-docx, a studykit dependency); nothing to install",
            "configure": "keep the institution's .docx in templates/, run template_inspect once, pass "
            "template and replace in the spec. Without a template it writes a clean Word file",
        },
        {
            "name": "ReportLab (render_document format='report')",
            "what": "the professional, technical engine: designed PDFs with fine tables, vector charts, "
            "navigable outline, page numbering; already installed with this server",
            "install": "bundled (studykit dependency); nothing to install",
            "configure": "ask the user what the institution expects before building: Word on its template "
            "(docx), pandoc (.docx from Markdown + automatic citations), Typst (strict APA 7 PDF), or "
            "ReportLab (designed PDF). Neither docx nor ReportLab reads BibTeX/CSL",
        },
        {
            "name": "Typst + versatile-apa",
            "what": "strict APA 7 papers (student or professional) as PDF, with the reference list read "
            "from the area's references.bib; one 30 MB binary, no TeX install",
            "install": "setup.py installs typst into ~/.local/bin  |  winget install Typst.Typst  |  "
            "brew install typst  |  https://github.com/typst/typst/releases",
            "configure": "copy templates/paper-apa7.typ into the work folder, set the area in its "
            "bibliography path, then from the workspace root: typst compile --root . <work>/paper.typ "
            "<area>/out/paper.pdf (packages download on the first compile)",
        },
        {
            "name": "PDF from Word or PowerPoint (to_pdf tool)",
            "what": "the PDF of a docx or pptx deliverable, next to it; skip_empty_pages drops the blank pages a "
            "section that starts on an odd page inserts",
            "install": "one of: a Gotenberg server (Docker image gotenberg/gotenberg) or LibreOffice (winget install "
            "TheDocumentFoundation.LibreOffice  |  brew install --cask libreoffice  |  apt install libreoffice)",
            "configure": "plugin option gotenberg_url (claude plugin configure study@custom-mcps), or GOTENBERG_URL on "
            "a standalone registration; without it soffice must be on PATH",
        },
        {
            "name": "Anthropic document skills (docx, pptx, xlsx, pdf)",
            "what": "create and read Office documents and PDFs",
            "install": "enable the document skills in Claude Code (see docs.claude.com skills)",
        },
    ],
    "slides": [
        {
            "name": "PowerPoint on a template (render_document format='pptx' + template_inspect)",
            "what": "editable .pptx on the layouts and master of the institution's template: title, bullets "
            "with levels, image, table and notes per slide; already installed",
            "install": "bundled (python-pptx, a studykit dependency); nothing to install",
            "configure": "keep the institution's .pptx in templates/, run template_inspect to see its layout "
            "names, name one per slide in the spec. Without a template it uses the default 16:9 layouts",
        },
        {
            "name": "ReportLab (render_document tool, format='slides')",
            "what": "the technical deck: 16:9, vector charts, reveal builds, progress bar, matching the "
            "report palette; already installed with this server",
            "install": "bundled (studykit dependency); nothing to install",
            "configure": "ask the user first: a visual deck (Touying) or a precisely typeset one (ReportLab)",
        },
        {
            "name": "Touying (Typst package)",
            "what": "styled slide decks in Typst markup: themes, step-by-step reveals, speaker notes; PDF "
            "from the same typst binary, no browser",
            "install": "the typst binary (see typst); the package downloads on the first compile",
            "configure": "#import \"@preview/touying:0.8.1\": * and a theme, = section, == slide, #pause "
            "for reveals; typst compile --root . <deck>.typ <area>/out/deck.pdf",
        },
    ],
    "research": [
        {
            "name": "deep-research skill",
            "what": "fan-out web search, verify, cite a report",
            "install": "available as a Claude Code skill",
        },
        {
            "name": "OpenAlex MCP (openalex)",
            "what": "open catalog of papers, citation graph, literature review",
            "install": "bundled with the study plugin, it starts with it (needs Node 24 or later); on a standalone "
            "registration: claude mcp add openalex -s user -- npx -y @cyanheads/openalex-mcp-server",
            "get_key": "free, no key required; a contact email joins the polite pool and a free account key from "
            "https://openalex.org/settings/api raises the limits",
            "configure": "plugin options openalex_mailto and openalex_key (claude plugin configure study@custom-mcps); "
            "standalone: OPENALEX_MAILTO and OPENALEX_API_KEY in its environment",
        },
        {
            "name": "Semantic Scholar MCP (semantic-scholar)",
            "what": "225M+ papers, citations, authors",
            "install": "bundled with the study plugin, it starts with it; on a standalone registration: "
            "claude mcp add semantic-scholar -s user -- uvx --with 'mcp[cli]<2' semantic-scholar-mcp",
            "get_key": "optional; request a key at https://www.semanticscholar.org/product/api to raise rate limits",
            "configure": "plugin option semantic_scholar_key (claude plugin configure study@custom-mcps); "
            "standalone: SEMANTIC_SCHOLAR_API_KEY in its environment",
        },
    ],
    "citations": [
        {
            "name": "pandoc + citeproc",
            "what": "format citations and convert Markdown to docx/pdf; --citeproc needs pandoc 2.11+ "
            "(older distro builds expect the removed pandoc-citeproc filter and fail)",
            "install": "winget install JohnMacFarlane.Pandoc  |  brew install pandoc  |  "
            "apt install pandoc (often too old; setup.py drops the official build in ~/.local/bin)",
            "configure": "check `pandoc --version` first, then: pandoc essay.md --citeproc "
            "--bibliography=references.bib --csl=styles/apa.csl -o essay.docx",
        },
        {
            "name": "apa.csl",
            "what": "APA 7 citation style for pandoc",
            "install": "download from https://raw.githubusercontent.com/citation-style-language/styles/master/apa.csl",
        },
    ],
    "diagrams": [
        {
            "name": "mermaid-rs-renderer (mmdr)",
            "what": "Mermaid diagrams (flowchart, sequence, class, state, ER, gantt, timeline, mindmap and "
            "the rest, 23 types) straight to SVG or PNG, no browser",
            "install": "setup.py installs mmdr into ~/.local/bin  |  brew install 1jehuang/mmdr/mmdr  |  "
            "https://github.com/1jehuang/mermaid-rs-renderer/releases",
            "configure": "mmdr -i diagram.mmd -o diagram.png -e png -t neutral (the neutral theme keeps it "
            "sober); for a mind or concept map use the concept_map tool, whose palette follows the rules",
        },
        {
            "name": "resvg",
            "what": "SVG to PNG at any width (graphviz, d2 or mmdr SVGs into a document)",
            "install": "setup.py installs it into ~/.local/bin  |  https://github.com/linebender/resvg/releases",
            "configure": "resvg --width 1600 diagram.svg diagram.png",
        },
        {
            "name": "oxipng",
            "what": "shrink a PNG without losing quality before it goes into a document or deck",
            "install": "setup.py installs it into ~/.local/bin  |  https://github.com/oxipng/oxipng/releases",
            "configure": "oxipng -o 4 --strip safe figure.png",
        },
        {
            "name": "graphviz (dot)",
            "what": "graphs",
            "install": "winget install Graphviz.Graphviz  |  brew install graphviz  |  apt install graphviz",
        },
        {"name": "d2", "what": "styled diagrams", "install": "see https://d2lang.com (installer or package manager)"},
    ],
    "typst": [
        {
            "name": "Typst",
            "what": "the typesetter behind strict APA papers (versatile-apa) and visual decks (Touying); reads "
            ".bib directly, cites with @key, compiles in a second, one binary for every system",
            "install": "setup.py installs typst into ~/.local/bin  |  winget install Typst.Typst  |  "
            "brew install typst  |  https://github.com/typst/typst/releases",
            "configure": "compile from the workspace root with --root . so the area's references.bib and "
            "figures are reachable as /areas/<area>/...; typst watch rebuilds on every save",
        },
    ],
    "images": [
        {
            "name": "Wikimedia Commons",
            "what": "search free public-domain and Creative Commons images (no key, no install)",
            "install": "search https://commons.wikimedia.org/w/index.php?search=<q>&title=Special:MediaSearch&type=image",
            "configure": "check the license (PD/CC0 free; CC BY/BY-SA need credit) and take the full-resolution file",
        },
        {
            "name": "Openverse",
            "what": "aggregated CC and public-domain image search (no key)",
            "install": "search https://openverse.org/search?q=<q>  (API https://api.openverse.org/v1/images/?q=<q>)",
        },
        {
            "name": "Google Images (reusable)",
            "what": "web image search filtered to reusable licenses",
            "install": "search https://www.google.com/search?tbm=isch&tbs=il:cl&q=<q>",
        },
        {
            "name": "Pollinations",
            "what": "free text-to-image AI, no key, no GPU; use only when the user explicitly asks to generate/use AI",
            "install": "GET https://image.pollinations.ai/prompt/<text>",
        },
    ],
    "video": [
        {
            "name": "ffmpeg + whisper",
            "what": "cut/convert video and auto subtitles",
            "install": "winget install Gyan.FFmpeg  |  brew install ffmpeg  |  apt install ffmpeg",
        },
        {
            "name": "video-audio MCP",
            "what": "30+ video/audio editing tools over ffmpeg, by natural language",
            "install": "git clone https://github.com/misbahsy/video-audio-mcp ; cd video-audio-mcp ; uv sync",
            "configure": "claude mcp add video-audio -- uv run --directory <clone> server.py",
        },
    ],
    "humanize": [
        {
            "name": "humanizer skill + writing_check",
            "what": "rewrite to a human voice, then verify",
            "install": "humanizer is a Claude Code skill; verify with the study writing_check tool",
        },
    ],
    "grammar": [
        {
            "name": "LanguageTool (grammar_check tool)",
            "what": "spelling and grammar for 30+ languages, open source and local; grammar_check drives it",
            "install": "download https://languagetool.org/download/LanguageTool-stable.zip (about 250 MB) and "
            "unzip it; needs Java 17 or later on PATH",
            "configure": "plugin options (claude plugin configure study@custom-mcps): languagetool_home=<unzipped "
            "folder> (one JVM start per check, seconds) or, after running its server with java -cp "
            "<folder>/languagetool-server.jar org.languagetool.server.HTTPServer --port 8081, "
            "languagetool_url=http://localhost:8081 (sub-second checks; the server stays in memory). On a "
            "standalone registration the same values go in LANGUAGETOOL_HOME / LANGUAGETOOL_URL",
        },
    ],
}


def toolkit_groups() -> list[str]:
    return list(_TOOLKIT)


def toolkit(topic: str = "") -> str:
    key = topic.strip().lower()
    if key and key not in _TOOLKIT:
        return f"Unknown toolkit group '{topic}'. Available: {', '.join(_TOOLKIT)}"
    groups = {key: _TOOLKIT[key]} if key else _TOOLKIT
    out = [
        "# Study toolkit (ecosystem)",
        "",
        "servers/study/setup.py installs the automatable items (basics by default, everything with --all; "
        "skills via 'claude plugin install'). Web services (Pollinations) and proprietary skills are "
        "documented here, not auto-installed. Keys are optional and live in a gitignored .env.",
        "",
    ]
    for name, items in groups.items():
        out.append(f"## {name}")
        for item in items:
            out.append(f"- {item['name']}: {item['what']}")
            if item.get("install"):
                out.append(f"  install: {item['install']}")
            if item.get("get_key"):
                out.append(f"  key: {item['get_key']}")
            if item.get("configure"):
                out.append(f"  configure: {item['configure']}")
        out.append("")
    return "\n".join(out).strip()
