mod assets;
mod cite;
mod grammar;
mod guide;
mod images;
mod links;
mod maps;
mod markdown;
mod normalize;
mod pdf;
mod re;
mod review;
mod text;
mod workspace;

use std::env;
use std::error::Error;
use std::fs;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use compat::{path_text, py_str, py_strip, reply};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

pub const WORKER: &str = "studyworker";

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct TextArgs {
    text: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct LanguageArgs {
    text: String,
    language: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct TopicArgs {
    #[serde(default)]
    topic: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PathArgs {
    path: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ToPdfArgs {
    path: String,
    #[serde(default)]
    out_dir: String,
    #[serde(default = "enabled")]
    skip_empty_pages: bool,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct InspectArgs {
    path: String,
    #[serde(default)]
    pages: String,
    #[serde(default)]
    text: bool,
    #[serde(default = "enabled")]
    render: bool,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ImageArgs {
    subject: String,
    #[serde(default)]
    kind: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SpecArgs {
    spec: String,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct CiteArgs {
    #[serde(default)]
    fields: String,
    #[serde(default)]
    doi: String,
    #[serde(default)]
    language: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct LinksArgs {
    #[serde(default)]
    text: String,
    #[serde(default)]
    path: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct InitArgs {
    path: String,
    #[serde(default)]
    areas: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct AreaArgs {
    path: String,
    name: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ReferenceArgs {
    path: String,
    area: String,
    fields: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    language: String,
}

fn enabled() -> bool {
    true
}

fn text_result(text: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn concept_map(spec: &str, out_dir: &str) -> Result<CallToolResult, String> {
    let data = compat::json_dict(spec)?;
    let image = maps::render_concept_map(&data)?;
    let target = compat::out_or_scratch(&data, "conceptmap", "png", out_dir)?;
    fs::write(&target, &image.png).map_err(|error| format!("{}: {error}", path_text(&target)))?;
    let line = format!(
        "path={} mime=image/png size={}x{}",
        path_text(&target),
        image.width,
        image.height
    );
    Ok(CallToolResult::success(vec![
        ContentBlock::image(STANDARD.encode(&image.png), "image/png"),
        ContentBlock::text(line),
    ]))
}

fn pdf_inspect(args: &InspectArgs) -> Result<CallToolResult, String> {
    let inspected = pdf::pdf_inspect(&args.path, &args.pages, args.text, args.render, &args.out_dir)?;
    let mut content = Vec::new();
    if let Some((png, line)) = inspected.sheet {
        content.push(ContentBlock::image(STANDARD.encode(png), "image/png"));
        content.push(ContentBlock::text(line));
    }
    content.push(ContentBlock::text(inspected.report.to_string()));
    Ok(CallToolResult::success(content))
}

fn document_suffix(format: &str) -> &'static str {
    match format {
        "docx" => "docx",
        "pptx" => "pptx",
        _ => "pdf",
    }
}

fn render_document(spec: &str, out_dir: &str) -> Result<Value, String> {
    let data = compat::json_dict(spec)?;
    let format = py_str(data.get("format").unwrap_or(&json!("report"))).to_lowercase();
    let suffix = document_suffix(&format);
    let target = compat::out_or_scratch(&data, &format, suffix, out_dir)?;
    let written = compat::suffix(&compat::file_name(&target)).to_lowercase();
    if written != format!(".{suffix}") {
        return Err(format!(
            "out must end in .{suffix} for format '{format}': {}",
            path_text(&target)
        ));
    }
    pyworker::run(
        WORKER,
        "render_document",
        json!({"spec": data, "target": path_text(&target)}),
    )
}

fn cite(fields: &str, doi: &str, language: &str) -> Result<Value, String> {
    if !doi.is_empty() {
        return Ok(match cite::doi_to_bibtex(doi) {
            Ok(bibtex) => json!({"doi": doi, "bibtex": bibtex}),
            Err(error) => json!({"error": error}),
        });
    }
    if fields.is_empty() {
        return Ok(json!({"error": "provide 'fields' (JSON) or 'doi'"}));
    }
    let data = compat::json_dict(fields)?;
    cite::check(&data)?;
    let language = cite::language(language)?;
    Ok(json!({
        "apa": cite::format_citation(&data, &language),
        "in_text": cite::in_text_citation(&data, &language),
        "bibtex": cite::bibtex_entry(&data, &language),
        "ignored": cite::ignored(&data, &language),
        "warnings": cite::warnings(&data),
    }))
}

fn toolkit_description() -> String {
    format!(
        "List the ecosystem to install for full academic work ({}): install commands, which need an API key, how to \
        get it and how to configure it. Pass a group name to filter. Run servers/study/setup.py to automate it.",
        guide::toolkit_groups()
    )
}

struct Study;

#[tool_router]
impl Study {
    #[tool(
        description = "Detect AI 'tells' in academic text (English and Spanish): em dashes, AI filler, negative\n\
        parallelism, the rule of three, tell-tale vocabulary, vague attributions, meta-commentary,\n\
        chained transitions, stacked hedging, and runs of sentences that open with the same words.\n\
        Returns a 0-100 score and hits by category."
    )]
    fn writing_check(&self, Parameters(args): Parameters<TextArgs>) -> CallToolResult {
        reply(Ok(text::writing_check(&args.text)))
    }

    #[tool(
        description = "Measure sentence-length variation, what AI detectors penalize when it is low. Returns mean,\n\
        standard deviation, coefficient of variation, uniform percentage, and a 0-100 score. Language\n\
        agnostic."
    )]
    fn burstiness(&self, Parameters(args): Parameters<TextArgs>) -> CallToolResult {
        reply(Ok(text::burstiness(&args.text)))
    }

    #[tool(
        description = "Spelling and grammar through a local LanguageTool, in any of its 30+ languages ('es', 'en-US',\n\
        'de-DE', 'pt-BR'; 'auto' detects). Run it once over the finished text, never per paragraph. Markdown\n\
        and pandoc markup (headings, emphasis, links, images, citation keys, code, tables) is removed before\n\
        checking and every finding points back to the original line: line, column, flagged text, message,\n\
        replacements, rule, category, plus counts by category. It judges nothing, so spelling hits on\n\
        names, technical terms and citations are the author's call. Needs LanguageTool: the plugin options\n\
        languagetool_url (a running server) or languagetool_home (its unzipped folder, Java 17+ on PATH),\n\
        or the same values in LANGUAGETOOL_URL / LANGUAGETOOL_HOME; otherwise it answers available=false\n\
        (see toolkit('grammar'))."
    )]
    fn grammar_check(&self, Parameters(args): Parameters<LanguageArgs>) -> CallToolResult {
        reply(grammar::grammar_check(&args.text, &args.language))
    }

    #[tool(
        description = "Run writing_check, burstiness and grammar_check together, once over the finished text, and\n\
        return one report: a summary line plus the three results. 'language' is LanguageTool's code\n\
        ('es', 'en-US', 'pt-BR'...). Use it instead of three separate calls before delivering; names\n\
        and technical terms flagged as spelling are the author's call."
    )]
    fn final_check(&self, Parameters(args): Parameters<LanguageArgs>) -> CallToolResult {
        reply(review::final_check(&args.text, &args.language))
    }

    #[tool(
        description = "Return embedded, area-agnostic study guidance, all of it or one topic: writing (human voice /\n\
        anti-AI) / citations (APA 7) / structure (academic) / visual (organizers) / images (search free\n\
        sources first, AI only on request) / slides (pptx on a template, Touying, ReportLab) / documents\n\
        (docx on a template, pandoc, Typst, ReportLab) / assignment (reading a brief that arrives as a\n\
        photo, confirming it, recording it)."
    )]
    fn study_guide(&self, Parameters(args): Parameters<TopicArgs>) -> CallToolResult {
        text_result(guide::study_guide(&args.topic))
    }

    #[tool(
        description = "Read a .docx or .pptx an institution hands out and report what a render_document spec can use.\n\
        Word: sections and margins, paragraph and table styles, and the texts of body, headers, footers\n\
        and text boxes (the cover texts go in 'replace', sample paragraphs in 'remove'). PowerPoint: slide\n\
        size, every layout with its name and placeholders, and the sample slides. It changes nothing."
    )]
    fn template_inspect(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(pyworker::run(WORKER, "template_inspect", json!({"path": args.path})))
    }

    #[tool(
        description = "Convert a Word, PowerPoint or other office file to PDF, next to it or into out_dir, through\n\
        the Gotenberg server in the plugin option gotenberg_url (GOTENBERG_URL) or else LibreOffice's\n\
        soffice on PATH. skip_empty_pages drops the blank pages a document inserts on its own (a section\n\
        that starts on an odd page); pass false to keep them for double-sided printing. Answers the PDF\n\
        path, the converter used and the page count, or available=false when there is no converter."
    )]
    fn to_pdf(&self, Parameters(args): Parameters<ToPdfArgs>) -> CallToolResult {
        reply(pdf::to_pdf(&args.path, &args.out_dir, args.skip_empty_pages))
    }

    #[tool(
        description = "Check a finished PDF before delivering it, in one call instead of pdfinfo, pdffonts, pdftotext\n\
        and pdftoppm: page count, page sizes in mm with the paper they match (A4, Letter...) and orientation,\n\
        blank pages, metadata (title, author, producer), every font with whether it is embedded, and with\n\
        render (default true) one sheet image of the pages laid out in a grid with their numbers, up to 12\n\
        per call, written to out_dir or the temp folder. 'pages' picks them ('1-3,7'; all by default): one\n\
        page renders large enough to read, many render as thumbnails to check layout. text=true adds each\n\
        chosen page's text, read by pdfium."
    )]
    fn pdf_inspect(&self, Parameters(args): Parameters<InspectArgs>) -> CallToolResult {
        pdf_inspect(&args).unwrap_or_else(compat::failed)
    }

    #[tool(description = toolkit_description())]
    fn toolkit(&self, Parameters(args): Parameters<TopicArgs>) -> CallToolResult {
        text_result(guide::toolkit(&args.topic))
    }

    #[tool(
        description = "Build a brief for sourcing a real image of `subject` from free, openly licensed providers\n\
        (Wikimedia Commons, Openverse, Google reusable, Flickr Commons): ready search/API URLs, a\n\
        licensing and attribution checklist, and the rule to generate with AI only when the user\n\
        explicitly asks. kind = photo/diagram/illustration/map/portrait/logo. It does NOT fetch images:\n\
        run the URLs with your own web search/fetch. For AI generation, see study_guide('images')."
    )]
    fn image_search(&self, Parameters(args): Parameters<ImageArgs>) -> CallToolResult {
        reply(Ok(images::image_search(&args.subject, &args.kind)))
    }

    #[tool(
        description = "Render a concept map / graphic organizer from a JSON spec and return the image plus a 'path='\n\
        line. Spec: {central, branches:[{label, color?, items:[str | {label, text}]}], out?}. It follows\n\
        the anti-AI visual rules (no meta labels, 2-4 colors). The PNG goes to spec.out (a relative out\n\
        lands in out_dir) or out_dir/temp."
    )]
    fn concept_map(&self, Parameters(args): Parameters<SpecArgs>) -> CallToolResult {
        concept_map(&args.spec, &args.out_dir).unwrap_or_else(compat::failed)
    }

    #[tool(
        description = "Build a document or deck from a JSON spec. ASK the user what the institution expects before\n\
        building (see study_guide('documents') and study_guide('slides')). format='docx' writes editable\n\
        Word on the institution's template: {template?, replace:{text:text}, remove:[texts], font?,\n\
        margins_cm?, toc?, blocks:[{type:heading|text|quote|list|table|image|references|pagebreak}]};\n\
        the template keeps its cover, logos, headers and styles and the content follows them. format=\n\
        'pptx' writes editable PowerPoint on a template's layouts: {template?, keep_slides?, replace?,\n\
        slides:[{layout:<name from template_inspect>|cover|bullets|two|image|table|closing, title,\n\
        subtitle?, items?, text?, image?, table?, notes?}]}. format='report' and 'slides' are the\n\
        ReportLab PDFs: report {abstract?, toc?, watermark?, palette?, font:'serif'|'sans', blocks:[...\n\
        chart|columns]} with navigable outline and 'page / total'; slides {slides:[{layout:cover|bullets|\n\
        table|chart|closing}]} at 16:9 with progress bar and 'reveal' builds. A table is\n\
        table:{header, rows} (or header and rows loose) in every format; layout aliases follow the\n\
        layout's type, whatever its language. The file takes the format's extension (docx, pptx, pdf)\n\
        and the answer's 'ignored' names keys no block or slide uses. Run template_inspect on a\n\
        template first."
    )]
    fn render_document(&self, Parameters(args): Parameters<SpecArgs>) -> CallToolResult {
        reply(render_document(&args.spec, &args.out_dir))
    }

    #[tool(
        description = "Build a citation. With 'doi': resolve it to BibTeX (uses the network). With 'fields' (JSON:\n\
        type/authors/year/title/journal/volume/issue/pages/publisher/editors/edition/degree/institution/\n\
        doi/url): return the APA 7 reference, the in-text citation, a BibTeX entry and 'ignored', the\n\
        fields the type does not use. type = article/book/chapter/thesis/report/web (online). An author\n\
        in braces, or {\"name\": ..., \"group\": true}, is an institution and is written whole; 'warnings'\n\
        names each author or editor of three or more words with no comma, which reads as a person.\n\
        'language' is a CSL locale code (en, es, de, fr, pt-BR...; English by default): it sets APA's\n\
        fixed words (n.d., In, Ed., pp., Report No.) and the month names 'month' may use."
    )]
    fn cite(&self, Parameters(args): Parameters<CiteArgs>) -> CallToolResult {
        reply(cite(&args.fields, &args.doi, &args.language))
    }

    #[tool(
        description = "Open every URL in `text` and in the files under `path` (a .bib, a Markdown file, a work folder;\n\
        DOIs count as doi.org links) and report the ones that do not answer, each with its HTTP status or\n\
        error, where it appears (file:line) and the latest copy the Internet Archive holds, the URL to\n\
        cite instead. Run it over the reference list before delivering. Only a 2xx passes; a 403 or a\n\
        timeout from here may still open for the reader, so the status is reported, not judged. A\n\
        doi.org link is checked at the DOI registry. Non-http(s) URLs, URLs carrying credentials and\n\
        non-public hosts are never opened, and a credential-like query never reaches the archive. Up to\n\
        150 URLs per call, eight at a time, 12 s each (network)."
    )]
    fn check_links(&self, Parameters(args): Parameters<LinksArgs>) -> CallToolResult {
        reply(links::check_links(&args.text, &args.path))
    }

    #[tool(
        description = "Scaffold a multi-area study workspace at 'path': conventions (anti-AI + APA), styles, memory,\n\
        and areas/. 'areas' is a comma-separated list of subjects to seed (a student can be multi-area).\n\
        Also writes a CLAUDE.md that tells Claude how to work in the workspace."
    )]
    fn workspace_init(&self, Parameters(args): Parameters<InitArgs>) -> CallToolResult {
        let names: Vec<String> = args
            .areas
            .split(',')
            .map(py_strip)
            .filter(|name| !name.is_empty())
            .map(String::from)
            .collect();
        reply(workspace::workspace_init(&args.path, &names))
    }

    #[tool(
        description = "Add a study area to an existing workspace: a folder with its knowledge base, BibTeX\n\
        bibliography, and reference library (INDEX.md, sources/, notes/)."
    )]
    fn area_add(&self, Parameters(args): Parameters<AreaArgs>) -> CallToolResult {
        reply(workspace::area_add(&args.path, &args.name))
    }

    #[tool(
        description = "Register a reference in an area's library: append a BibTeX entry and an index row, copy the\n\
        original into library/sources, and convert it to readable Markdown in library/md (txt/md by copy;\n\
        pdf read by pdfium; docx/odt/rtf/html/epub/tex via pandoc, if on PATH). 'fields' is JSON\n\
        (type/authors/year/title/..., as in cite, with its 'language', 'ignored' and 'warnings'); 'file'\n\
        is an optional path to the source document."
    )]
    fn reference_add(&self, Parameters(args): Parameters<ReferenceArgs>) -> CallToolResult {
        reply(
            compat::json_dict(&args.fields)
                .and_then(|data| workspace::reference_add(&args.path, &args.area, data, &args.file, &args.language)),
        )
    }

    #[tool(
        description = "Summarize a study workspace: per area its references, sources, works, scripts, deliverables\n\
        and the .bib entries a strict BibLaTeX reader (Typst, biber) refuses (bib_issues: a repeated\n\
        key, a year that is not four digits, an unreadable month, an author or editor of three or more\n\
        words with no comma and no braces); at the root its templates, shared\n\
        tools and work files by status."
    )]
    fn workspace_status(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(workspace::workspace_status(&args.path))
    }
}

#[tool_handler(
    name = "study",
    instructions = "Academic and study work by data, for any field and any language. It carries no subject \
    knowledge.\nTools: writing_check, burstiness, grammar_check, final_check, study_guide, concept_map, \
    render_document, template_inspect, to_pdf, pdf_inspect, cite, check_links, image_search, toolkit, \
    workspace_init, area_add, reference_add, workspace_status.\nWork inside a workspace: workspace_init scaffolds \
    one (conventions, styles, templates, tools, memory and per-area knowledge and bibliography) and writes its own \
    CLAUDE.md; area_add adds a subject to it. render_document builds PDFs (report, slides) and editable Word and \
    PowerPoint (docx, pptx) on the institution's own template, which template_inspect describes first; to_pdf turns \
    a Word or PowerPoint deliverable into its PDF, and pdf_inspect checks any PDF (pages, sizes, fonts, blank \
    pages, a sheet of how the pages look) before it is delivered. The external dependencies live outside this server -- toolkit is the \
    catalog of what to install (Typst, pandoc, diagram CLIs, LanguageTool) and which ones need a key. Read \
    study_guide before writing or building anything, and study_guide('assignment') before reading a brief that \
    arrives as a photo. final_check runs the three text checks once over the finished text before delivering, \
    never paragraph by paragraph, and check_links opens every link of the reference list: a link that does not \
    answer is cited by the archived copy it reports, never delivered unopened."
)]
impl ServerHandler for Study {}

fn command_line(args: &[String]) -> Option<String> {
    match args {
        [command] if command == "toolkit" => Some(guide::toolkit("")),
        [command, topic] if command == "toolkit" => Some(guide::toolkit(topic)),
        _ => None,
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(text) = command_line(&args) {
        println!("{text}");
        return Ok(());
    }
    if let Ok(service) = Study.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
