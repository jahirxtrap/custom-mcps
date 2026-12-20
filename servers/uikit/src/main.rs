mod bundle;
mod check;
mod color;
mod fetch;
mod guide;
mod htmlparse;
mod mockup;
mod pairs;
mod py;
mod pyos;
mod re;
mod review;
mod svg;
mod tokens;
mod url;

use std::error::Error;

use compat::reply;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct TopicArgs {
    #[serde(default)]
    topic: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct BundleArgs {
    mockup: String,
    #[serde(default)]
    out: String,
    #[serde(default = "enabled")]
    remote: bool,
    #[serde(default = "default_kb")]
    max_kb: i64,
    #[serde(default)]
    root: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct MockupArgs {
    mockup: String,
    path: String,
    #[serde(default)]
    extra: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PathArgs {
    path: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PairsArgs {
    path: String,
    #[serde(default)]
    src: String,
    #[serde(default)]
    prefix: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ContrastCheckArgs {
    path: String,
    #[serde(default)]
    src: String,
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    include_decorative: bool,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ColorsArgs {
    front: String,
    back: String,
}

fn enabled() -> bool {
    true
}

fn default_kb() -> i64 {
    2048
}

fn source(src: &str) -> Option<&str> {
    (!src.is_empty()).then_some(src)
}

struct Uikit;

#[tool_router]
impl Uikit {
    #[tool(
        description = "Return the embedded interface guidance, all of it or one topic: heuristics (Nielsen's ten) / laws \
        (Fitts, Hick, Miller, Gestalt and the rest, each from its primary source) / contrast (what WCAG actually requires \
        and what is exempt) / targets (pointer size, line length, line height, reflow, type and spacing scales) / tokens \
        (naming and theming) / mockup (ask first, discover the app's design by reading and counting, build with its \
        values, measure it with check_mockup, deliver one self-contained file, bundled with bundle_mockup)."
    )]
    fn design_guide(&self, Parameters(args): Parameters<TopicArgs>) -> CallToolResult {
        CallToolResult::success(vec![ContentBlock::text(guide::design_guide(&args.topic))])
    }

    #[tool(
        description = "Pack a mockup HTML file and everything it loads into one self-contained copy that opens anywhere \
        without its folder or a connection, then verify it. Stylesheets with their @import and scripts go inline \
        (deferred and async scripts at the end of <body>); images, srcset, favicons and CSS url() fonts and backgrounds \
        become data URIs; an SVG sprite used by <use> is copied into the page. `remote` downloads CDN and Google Fonts \
        files too, each up to `max_kb`, from public hosts only; unused @font-face subsets are dropped first. Local files \
        come only from under `root` (the mockup's folder by default) and only as web types. Writes only \
        `<name>.bundle.html` beside the mockup, or `out`; never touches the mockup and writes nothing when there is \
        nothing to embed. Returns sizes, what was embedded, what failed, warnings with file and line for what cannot be \
        inlined safely (module imports, fetch(), import(), workers, files a script names at runtime, frames, media), and \
        every reference the bundle still holds, with `verified` true when each one is accounted for."
    )]
    fn bundle_mockup(&self, Parameters(args): Parameters<BundleArgs>) -> CallToolResult {
        reply(bundle::bundle_mockup(
            &args.mockup,
            &args.out,
            args.remote,
            args.max_kb,
            &args.root,
        ))
    }

    #[tool(
        description = "Measure a mockup against the design the app's own code uses: every color, CSS variable, font \
        family, length (spacing, size, type, radius, in px), shadow and icon library the mockup uses that never appears \
        under `path`, with the closest value the app does use. `mockup` is the HTML file's path or the HTML itself; \
        `path` is the app's source folder; `extra` adds folders (comma-separated), such as a component library the app \
        styles come from. Reads CSS, Tailwind classes on their default scale, Compose dp/sp and the dependency files. \
        It judges nothing and does not measure composition."
    )]
    fn check_mockup(&self, Parameters(args): Parameters<MockupArgs>) -> CallToolResult {
        reply(mockup::check_mockup(&args.mockup, &args.path, &args.extra))
    }

    #[tool(
        description = "Read the design tokens under `path` and report the themes found, their token names and their \
        colors normalized to hex. Understands the three shapes a theme ships in: a source object (TS/JS/Kotlin with \
        `light: {...}` / `dark: {...}`), a theme JSON (a `colors` map, as a pack carries it) and CSS custom properties. \
        Colors may be hex, rgb(), hsl(), oklch() or oklab(). `path` is one file or a folder to walk."
    )]
    fn read_tokens(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(Ok(tokens::read_tokens_json(&args.path)))
    }

    #[tool(
        description = "Report which foreground/background token pairs are really in play, and how each was found: \
        declared by the naming (an `on-x` token sits on `x`), tied together by a variant map (the variant that styles a \
        surface and the one that styles its text), or simply used in the same class attribute. `src` is the source \
        folder to read; `prefix` strips a token prefix such as `app` so `bg-app-surface` resolves to the token `surface`."
    )]
    fn find_pairs(&self, Parameters(args): Parameters<PairsArgs>) -> CallToolResult {
        let read = tokens::read_tokens(&args.path);
        let colors = read.themes.into_values().next().unwrap_or_default();
        reply(
            pairs::find_pairs(&colors, source(&args.src), &args.prefix)
                .map(|found| Value::Array(found.iter().map(pairs::Pair::to_json).collect())),
        )
    }

    #[tool(
        description = "Measure every pair of every theme under `path` against WCAG 2.2: 4.5:1 for text, 3:1 for large \
        text and for anything that reads as a border or outline. Pass `src` (the source folder) so the pairs come from \
        the code rather than a table, and `prefix` for a token prefix like `app`. A translucent color is composited onto \
        what sits behind it before measuring. Decorative tokens (logo, shadow, scrollbar, hover) are skipped unless \
        `include_decorative`. Returns the failures first, each with its ratio and where it is used."
    )]
    fn check_contrast(&self, Parameters(args): Parameters<ContrastCheckArgs>) -> CallToolResult {
        reply(check::check_contrast(
            &args.path,
            source(&args.src),
            &args.prefix,
            args.include_decorative,
        ))
    }

    #[tool(
        description = "Gather the evidence a usability review needs, for the four heuristics that leave a trace in the \
        code: an action with no loading state (visibility of system status), a destructive call with no confirmation \
        nearby (error prevention), an exception rendered as it came (helping the user recover), and user-facing text \
        outside i18n (speaking the user's language). It reports places to look, never verdicts, and clears a line when \
        the file holds the missing piece elsewhere. Walk the hits with design_guide('heuristics') as the rubric; the \
        other six heuristics are read, not measured."
    )]
    fn review_context(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(review::review_context(&args.path))
    }

    #[tool(
        description = "Contrast ratio between two colors given directly, in any CSS notation (#hex, rgb(), hsl(), \
        oklch(), oklab()), with the AA and AAA verdicts. For a quick check while picking a color; use check_contrast to \
        audit a whole theme."
    )]
    fn contrast(&self, Parameters(args): Parameters<ColorsArgs>) -> CallToolResult {
        reply(Ok(check::contrast_of(&args.front, &args.back)))
    }
}

#[tool_handler(
    name = "uikit",
    instructions = "Interface design measured, not argued: it reads a theme's design tokens, works out which colors \
    the code actually puts together, checks them against WCAG, measures a mockup against the design the app's code \
    really uses, and packs a mockup into one self-contained file. Framework-agnostic; it reads only, except \
    bundle_mockup, which writes nothing but the bundled copy.\nTools: design_guide, read_tokens, find_pairs, \
    check_contrast, review_context, contrast, check_mockup, bundle_mockup.\nReach for it when building or reviewing a \
    UI, adding a theme, or picking a color. A new screen, a new panel or a redesign that touches more than one \
    component starts by asking the user whether to make a mockup, and waits for the answer: a mockup takes time. With \
    a yes, discover the app's design first (design_guide('mockup')), build with its values, measure it with \
    check_mockup and, when it loads anything from beside it or from the network, deliver what bundle_mockup writes; a \
    change to a single control needs no mockup. Run check_contrast on the token file with the source folder, so the \
    pairs come from variant maps and real class usage instead of a guessed table; run review_context for the \
    heuristics that leave a trace in the code, and read design_guide for the rubric and the thresholds behind the \
    numbers."
)]
impl ServerHandler for Uikit {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Ok(service) = Uikit.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
