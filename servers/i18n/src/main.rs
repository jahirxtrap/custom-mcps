mod diff;
mod format;
mod parse;
mod rules;
mod scan;

use std::error::Error;

use compat::reply;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct LocalesArgs {
    path: String,
    #[serde(default)]
    base: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct UnusedArgs {
    path: String,
    src: String,
    #[serde(default)]
    patterns: String,
    #[serde(default = "default_namespace")]
    default_ns: String,
    #[serde(default)]
    ignore: String,
}

fn default_namespace() -> String {
    "common".into()
}

struct I18n;

#[tool_router]
impl I18n {
    #[tool(
        description = "Compare every locale under `path` against the base (auto en/en_us, or `base`): keys missing \
        from each locale, keys the base lacks, and plural_mismatch (a key pluralized on one side only, which breaks the \
        count lookup). Plural suffixes are ignored when matching, so a locale holding more CLDR forms than the base is \
        not reported. Reads both the one-file-per-locale layout and the one-folder-per-locale one (keys become \
        'namespace:key')."
    )]
    fn locale_diff(&self, Parameters(args): Parameters<LocalesArgs>) -> CallToolResult {
        reply(diff::locale_diff(&args.path, &args.base))
    }

    #[tool(
        description = "Report the percentage of base keys translated in each locale under `path`, counting a key as \
        present when any of its plural forms is."
    )]
    fn completeness(&self, Parameters(args): Parameters<LocalesArgs>) -> CallToolResult {
        reply(diff::completeness(&args.path, &args.base))
    }

    #[tool(
        description = "Report keys whose placeholders ({{name}}, {name}, {0}, %s) differ from the base locale, plus \
        empty translation values, across the locales under `path`."
    )]
    fn check_format(&self, Parameters(args): Parameters<LocalesArgs>) -> CallToolResult {
        reply(format::check_format(&args.path, &args.base))
    }

    #[tool(
        description = "Cross the keys the code asks for with the keys the locales declare: used_not_declared (renders \
        as the key at runtime) and declared_not_used (dead). A plural resolves through any of its forms. On the \
        namespaced layout an unprefixed t(\"save\") resolves to `default_ns`, and that namespace is exempt from the \
        dead-key report because it is the shared catalogue. `ignore` is a comma-separated list of keys only a variable \
        names (one per enum value). `patterns` is an optional JSON array of regexes; the default matches t(\"KEY\") \
        and tr(\"KEY\")."
    )]
    fn find_unused(&self, Parameters(args): Parameters<UnusedArgs>) -> CallToolResult {
        reply(
            scan::parse_patterns(&args.patterns).and_then(|patterns| {
                scan::find_unused(&args.path, &args.src, &patterns, &args.default_ns, &args.ignore)
            }),
        )
    }

    #[tool(
        description = "Return the embedded i18n conventions: text is data, camelCase keys per namespace with a shared \
        default one, pluralization through the library, interpolation over concatenation, locale-formatted numbers and \
        dates, and adding a language as data only."
    )]
    fn i18n_guide(&self) -> String {
        rules::guide()
    }
}

#[tool_handler(
    name = "i18n",
    instructions = "Translation locales kept in sync, complete and consistent. Read-only: it reports, it never edits \
    a locale.\nTools: locale_diff, completeness, check_format, find_unused, i18n_guide.\nReach for it whenever locale \
    files change or a language is added. It reads both layouts -- one file per locale (en.json, es.json) and one \
    folder per locale holding a file per namespace, addressed as 'namespace:key' -- and it compares keys without their \
    plural suffix, so a locale with more CLDR forms than the base is not a diff."
)]
impl ServerHandler for I18n {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Ok(service) = I18n.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
