mod assets;
mod cite;
mod compress;
mod document;
mod draw;
mod grammar;
mod guide;
mod images;
mod jpeg;
mod links;
mod maps;
mod markdown;
mod normalize;
mod office;
mod organizer;
mod organizer_kinds;
mod organizer_png;
mod pdf;
mod pdf_parts;
mod photo;
mod re;
mod reading;
mod review;
mod text;
mod workspace;

use std::env;
use std::error::Error;
use std::fs;
use std::io;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use compat::{path_text, py_strip, reply};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::images::Wanted;
use crate::maps::Rendered;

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
struct FinalArgs {
    #[serde(default)]
    text: String,
    #[serde(default)]
    path: String,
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
struct CompressArgs {
    path: String,
    #[serde(default)]
    max_mb: f64,
    #[serde(default)]
    quality: String,
    #[serde(default)]
    out_dir: String,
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
    #[serde(default)]
    license: String,
    #[serde(default)]
    orientation: String,
    #[serde(default)]
    min_width: u32,
    #[serde(default)]
    count: usize,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct FetchArgs {
    ids: String,
    out_dir: String,
    #[serde(default)]
    max_px: u32,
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

fn picture((data, line): (Vec<u8>, String), mime: &str) -> Vec<ContentBlock> {
    vec![
        ContentBlock::image(STANDARD.encode(data), mime),
        ContentBlock::text(line),
    ]
}

fn saved(image: Rendered, data: &Map<String, Value>, prefix: &str, out_dir: &str) -> Result<Vec<ContentBlock>, String> {
    let target = compat::out_or_scratch(data, prefix, "png", out_dir)?;
    let shown = path_text(&target);
    fs::write(&target, &image.png).map_err(|error| format!("{shown}: {error}"))?;
    let line = format!("path={shown} mime=image/png size={}x{}", image.width, image.height);
    Ok(picture((image.png, line), "image/png"))
}

fn concept_map(spec: &str, out_dir: &str) -> Result<CallToolResult, String> {
    let data = compat::json_dict(spec)?;
    let image = maps::render_concept_map(&data)?;
    Ok(CallToolResult::success(saved(image, &data, "conceptmap", out_dir)?))
}

fn organizer(spec: &str, out_dir: &str) -> Result<CallToolResult, String> {
    let data = compat::json_dict(spec)?;
    let (image, warnings) = organizer_png::draw(&data, &Map::new())?;
    let mut content = saved(image, &data, "organizer", out_dir)?;
    content.push(ContentBlock::text(json!({"warnings": warnings}).to_string()));
    Ok(CallToolResult::success(content))
}

fn with_image(image: Option<(Vec<u8>, String)>, mime: &str, report: &Value) -> CallToolResult {
    let mut content = image.map(|image| picture(image, mime)).unwrap_or_default();
    content.push(ContentBlock::text(report.to_string()));
    CallToolResult::success(content)
}

fn document_inspect(args: &InspectArgs) -> Result<CallToolResult, String> {
    let inspected = pdf::document_inspect(&args.path, &args.pages, args.text, args.render, &args.out_dir)?;
    Ok(with_image(inspected.sheet, "image/png", &inspected.report))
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
        description = "Run writing_check, burstiness and grammar_check together, once over the finished work, and\n\
        return one report: a summary line plus the three results. Give the deliverable itself in 'path'\n\
        (.pptx, .docx, .odt, .odp, .pdf, Markdown or text): it is read here, and each finding says where it\n\
        is (slide 4, section 'Methods', page 2); or pass the words in 'text'. 'language' is LanguageTool's\n\
        code ('es', 'en-US', 'pt-BR'...). Use it instead of three separate calls before delivering; names\n\
        and technical terms flagged as spelling are the author's call."
    )]
    fn final_check(&self, Parameters(args): Parameters<FinalArgs>) -> CallToolResult {
        reply(review::final_check(&args.text, &args.path, &args.language))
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
        size, every layout with its name and placeholders, and the sample slides, with full_picture on\n\
        those that carry the design as a picture. It changes nothing."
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
        description = "See and check a finished PDF, PowerPoint, Word or other office file in one call, before\n\
        delivering it. An office file is converted on the way (the converter to_pdf uses) and nothing is left\n\
        behind. It answers the page or slide count, sizes in mm with the paper they match (A4, Letter...)\n\
        and orientation, blank pages, for a PDF also its metadata and every font with whether it is\n\
        embedded, and with render (default true) one sheet image of the pages laid out in a grid with their\n\
        numbers, up to 12 per call, written to out_dir or the temp folder. 'pages' picks them ('1-3,7'; all\n\
        by default): one page renders large enough to read, many render as thumbnails to check layout.\n\
        text=true adds each chosen page's text."
    )]
    fn document_inspect(&self, Parameters(args): Parameters<InspectArgs>) -> CallToolResult {
        document_inspect(&args).unwrap_or_else(compat::failed)
    }

    #[tool(
        description = "Make a PowerPoint, Word, Excel, OpenDocument, PDF, JPEG or PNG file smaller. The original is\n\
        never touched: the result is a copy next to it (or in out_dir) ending in -compressed. By default nothing\n\
        is lost: every photo keeps its exact pixels, and the answer says how much smaller it would get with\n\
        quality='screen', which scales photos to the size they are shown and lowers what the eye does not see.\n\
        With max_mb (an upload limit, such as 5) it stays lossless if that fits and otherwise lowers each photo\n\
        only as much as needed, landing just under the limit. 'quality' in the answer tells what changed:\n\
        similarity 1 is identical, above 0.95 is hard to notice, under 0.9 look at the result with document_inspect.\n\
        A signed or protected file is refused, and a result that is not smaller is not written. Deliver the\n\
        original unless the user asked for a smaller file or there is a limit."
    )]
    fn compress(&self, Parameters(args): Parameters<CompressArgs>) -> CallToolResult {
        reply(compress::compress(
            &args.path,
            args.max_mb,
            &args.quality,
            &args.out_dir,
        ))
    }

    #[tool(description = toolkit_description())]
    fn toolkit(&self, Parameters(args): Parameters<TopicArgs>) -> CallToolResult {
        text_result(guide::toolkit(&args.topic))
    }

    #[tool(
        description = "Find real, free images of `subject` in Wikimedia Commons and Openverse, only those whose license\n\
        allows reuse, and see them: it returns one numbered sheet of thumbnails and, for each, its id, title,\n\
        author, license, size and page. Search with a few concrete words; English finds the most. kind =\n\
        photo (default) or diagram/illustration/map/logo, which also brings drawings. license='no_credit'\n\
        keeps only public domain and CC0; orientation = landscape/portrait/square; min_width defaults to\n\
        1200 px, count to 12 (24 at most). Look at the sheet, pick, and download with image_fetch. AI\n\
        generation is only for when the user asks for it: see study_guide('images')."
    )]
    fn image_search(&self, Parameters(args): Parameters<ImageArgs>) -> CallToolResult {
        let found = images::image_search(&Wanted {
            subject: &args.subject,
            kind: &args.kind,
            license: &args.license,
            orientation: &args.orientation,
            min_width: args.min_width,
            count: args.count,
            out_dir: &args.out_dir,
        });
        found.map_or_else(compat::failed, |found| {
            with_image(found.sheet, "image/jpeg", &found.report)
        })
    }

    #[tool(
        description = "Download images found with image_search into out_dir (the work's folder, or the area's\n\
        library/images when several works use them). 'ids' is a comma-separated list such as\n\
        'commons:123, openverse:abc'. Each one comes at most max_px wide (1920 by default, enough to fill a\n\
        slide) and with its credit line, which is also added to credits.md in that folder; where\n\
        credit_needed is true the credit goes in the document."
    )]
    fn image_fetch(&self, Parameters(args): Parameters<FetchArgs>) -> CallToolResult {
        reply(images::image_fetch(&args.ids, &args.out_dir, args.max_px))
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
        description = "Draw a graphic organizer by data and return the image plus a 'path=' line. Text is measured,\n\
        so it never leaves its box; 'warnings' says what does not fit. Spec: {kind, items:[str | {label, text?,\n\
        items?, color?}], center?, note?, numbers?, style?, palette?, width?, height? (inches), out?}. kind =\n\
        map, radial, tree, bracket (synoptic table), fishbone, cause_effect (inputs, center, outputs),\n\
        sequence, steps, timeline, cycle, cards, honeycomb, pyramid, funnel, target, venn (2-3 items and\n\
        common), versus (2), balance (2 and tilt left/right), quadrants (4 and axes {x, y}), temple (center is\n\
        the roof, items the pillars, base), figures (label is the number). style = solid (default), soft,\n\
        outline. For a PowerPoint or Word file do not draw it here: give the same object to render_document\n\
        (slides[].organizer, or an organizer block), where PowerPoint gets native shapes that stay editable.\n\
        Change kind and style from one work to the next: see study_guide('visual')."
    )]
    fn organizer(&self, Parameters(args): Parameters<SpecArgs>) -> CallToolResult {
        organizer(&args.spec, &args.out_dir).unwrap_or_else(compat::failed)
    }

    #[tool(
        description = "Build a document or deck from a JSON spec. ASK the user what the institution expects before\n\
        building (see study_guide('documents') and study_guide('slides')). format='docx' writes editable\n\
        Word on the institution's template: {template?, replace:{text:text}, remove:[texts], font?,\n\
        margins_cm?, toc?, blocks:[{type:heading|text|quote|list|table|image|organizer|references|\n\
        pagebreak}]}; the template keeps its cover, logos, headers and styles and the content follows them.\n\
        format='pptx' writes editable PowerPoint on a template's layouts: {template?, keep_slides?, replace?,\n\
        style?, palette?, start_color?, slides:[{layout:<name from template_inspect>|cover|bullets|two|image|\n\
        table|closing, title, subtitle?, items?, text?, image?, image_side?:right|left|background, table?,\n\
        organizer?, notes?}]}. 'organizer' takes the spec of the organizer tool and becomes native shapes in\n\
        the template's colors (a figure in docx and report). A template whose design is drawn on its sample\n\
        slides (template_inspect: full_picture) also needs 'looks': see study_guide('slides').\n\
        format='report' and 'slides' are the ReportLab PDFs: report {abstract?, toc?, watermark?, palette?, font:'serif'|'sans', blocks:[...chart|columns]}\n\
        with navigable outline and 'page / total'; slides {slides:[{layout:cover|bullets|table|chart|closing}]}\n\
        at 16:9 with progress bar and 'reveal' builds. A table is table:{header, rows} (or header and rows\n\
        loose) in every format; layout aliases follow the layout's type, whatever its language. The file takes\n\
        the format's extension (docx, pptx, pdf); the answer's 'ignored' names keys no block or slide uses and\n\
        'warnings' the organizers whose text does not fit. Run template_inspect on a template first."
    )]
    fn render_document(&self, Parameters(args): Parameters<SpecArgs>) -> CallToolResult {
        reply(document::render_document(&args.spec, &args.out_dir))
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
    knowledge.\nTools: writing_check, burstiness, grammar_check, final_check, study_guide, concept_map, organizer, \
    render_document, template_inspect, to_pdf, document_inspect, compress, cite, check_links, image_search, image_fetch, \
    toolkit, workspace_init, area_add, reference_add, workspace_status.\nWork inside a workspace: workspace_init \
    scaffolds one (conventions, styles, templates, tools, memory and per-area knowledge and bibliography) and writes \
    its own CLAUDE.md; area_add adds a subject to it. render_document builds PDFs (report, slides) and editable Word \
    and PowerPoint (docx, pptx) on the institution's own template, which template_inspect describes first, with \
    graphic organizers given as data (native shapes in PowerPoint), never drawn by a script; image_search shows free \
    images to choose from and image_fetch downloads them with their credit; to_pdf turns a Word or PowerPoint \
    deliverable into its PDF; document_inspect shows how the pages of a PowerPoint, Word or PDF look before it is \
    delivered, and compress makes one smaller only when the user or an upload limit asks for it. The external \
    dependencies live outside this server -- toolkit is the catalog of what to install (Typst, pandoc, diagram CLIs, \
    LanguageTool) and which ones need a key. Read study_guide before writing or building anything, and \
    study_guide('assignment') before reading a brief that arrives as a photo. final_check runs the three text checks \
    once over the finished file before delivering, never paragraph by paragraph, and check_links opens every link of \
    the reference list: a link that does not answer is cited by the archived copy it reports, never delivered \
    unopened."
)]
impl ServerHandler for Study {}

fn command_line(args: &[String]) -> Option<String> {
    match args {
        [command] if command == "toolkit" => Some(guide::toolkit("")),
        [command, topic] if command == "toolkit" => Some(guide::toolkit(topic)),
        [command] if command == "organizers" => {
            let request = serde_json::from_reader(io::stdin()).unwrap_or_default();
            Some(organizer::answer(&request).to_string())
        }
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
