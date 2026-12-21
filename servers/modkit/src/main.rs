mod checks;
mod compare;
mod guide;
mod props;
mod release;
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
struct RootArgs {
    #[serde(default = "current_folder")]
    root: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PathArgs {
    path: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SymbolArgs {
    path: String,
    symbol: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PortArgs {
    path: String,
    target: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct TopicArgs {
    #[serde(default)]
    topic: String,
}

fn current_folder() -> String {
    ".".into()
}

struct Modkit;

#[tool_router]
impl Modkit {
    #[tool(
        description = "List every multiloader mod under `root` (default cwd, two levels deep) with its version folders, \
        their loaders and the most recent one. A version folder is any Gradle project (settings.gradle[.kts]) with \
        loader subprojects (fabric/forge/neoforge/quilt) or a common one, whatever its name; mod id and Minecraft \
        version come from gradle.properties (mod_id, minecraft_version) or the folder name."
    )]
    fn list_mods(&self, Parameters(args): Parameters<RootArgs>) -> CallToolResult {
        let root = if args.root.is_empty() {
            current_folder()
        } else {
            args.root
        };
        reply(scan::list_mods(&root))
    }

    #[tool(
        description = "Read a version folder's gradle.properties (MC version, loader versions, mod version, deps) plus \
        the Java version expected for that MC version."
    )]
    fn mod_info(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(scan::mod_info(&args.path))
    }

    #[tool(
        description = "Compare the shared Java of fabric/forge/neoforge; report same-path files that differ across \
        loaders (entrypoints differ by design — focus on files you expect to be identical)."
    )]
    fn loader_sync(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(compare::loader_sync(&args.path))
    }

    #[tool(
        description = "Validate a version folder: gradle files in place, javaVersion matches the MC version, mixin \
        configs on every loader once one has it. The workspace's own conventions are read from the other version \
        folders around it (two levels up) instead of assumed: whether common/ holds Java, which loaders a folder for \
        the same MC version has, whether mixins use the <modid>$ prefix. A rule applies once 80 % of at least two \
        peers agree, and `conventions` shows each one with how many agree."
    )]
    fn check_structure(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(checks::check_structure(&args.path))
    }

    #[tool(
        description = "Scan assets/ and data/ JSON in a version folder for byte-level breaks of the folder's own \
        convention: a file that ends with a newline where the rest do not (or the other way round), CRLF where the \
        rest use LF (or the other way round), and empty files. The convention is the folder's majority, or its \
        peers' when the folder is split; `conventions` shows it."
    )]
    fn check_json(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(checks::check_json(&args.path))
    }

    #[tool(
        description = "Check Access Widener / Access Transformer presence and cross-loader parity, and validate the .aw \
        header against the MC version (v1/named pre-26.1, v2/official 26.1+)."
    )]
    fn check_access(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(checks::check_access(&args.path))
    }

    #[tool(
        description = "Find a symbol (API, class, method) in the Java source of all loaders in a version folder; \
        returns file + line + text per hit. Useful to locate what to change during a migration."
    )]
    fn find_symbol(&self, Parameters(args): Parameters<SymbolArgs>) -> CallToolResult {
        reply(compare::find_symbol(&args.path, &args.symbol))
    }

    #[tool(
        description = "Plan a port of a version folder to another Minecraft version (`target`), writing nothing: each \
        gradle.properties value with the one it should take, learned from the mods of the same workspace already on \
        the target (what they moved from this same value to) or by swapping the Minecraft version inside the value; \
        properties those mods gained; the target folder name and whether it exists; the Java version for each side; \
        which mods are already ported and which still are not; and the NeoForge primers (both branch prefixes) and \
        misode changelog for the target."
    )]
    fn port_plan(&self, Parameters(args): Parameters<PortArgs>) -> CallToolResult {
        reply(release::port_plan(&args.path, &args.target))
    }

    #[tool(
        description = "Check a version folder before publishing it, read-only: a version in gradle.properties, a \
        non-empty changelog (the file publishMods reads), the version's step from the same mod's previous Minecraft \
        version (same for a port, next, or one that skips or goes lower), each loader's publishMods targets (Modrinth \
        and CurseForge ids, game versions against minecraft_version, whether each token variable is set), and \
        whether Modrinth already has this version (public API, network)."
    )]
    fn release_check(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(release::release_check(&args.path))
    }

    #[tool(
        description = "How to read the Minecraft and loader APIs with the minecraft-dev MCP (@mcdxai/minecraft-dev-mcp) \
        and mcmodding-mcp: per-loader decompile jar locations and merge steps (fabric/forge/neoforge, including the \
        NeoForge sources-jar step), vanilla source, and migration references (primers, misode, mcasset). All of it or \
        one topic: overview / vanilla / fabric / forge / neoforge / migration."
    )]
    fn decompile_guide(&self, Parameters(args): Parameters<TopicArgs>) -> String {
        guide::decompile_guide(&args.topic)
    }
}

#[tool_handler(
    name = "modkit",
    instructions = "Multiloader Minecraft mod workspaces (fabric / forge / neoforge): inspect and validate. \
    Domain-specific but project-agnostic, it scans whatever tree it is given. Read-only.\nTools: list_mods, mod_info, \
    loader_sync, check_structure, check_json, check_access, find_symbol, port_plan, release_check, decompile_guide.\n\
    Reach for it before and after editing a mod; loader_sync is what catches code that drifted between the three \
    loaders. Start a port with port_plan and run release_check on each folder before publishing it."
)]
impl ServerHandler for Modkit {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Ok(service) = Modkit.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
