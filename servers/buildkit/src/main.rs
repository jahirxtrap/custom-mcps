mod check;
mod compile;
mod godot;
mod guide;
mod render;
mod shapes;

use std::error::Error;
use std::fs;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use compat::{failed, json_dict, path_text, reply};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;

const PNG: &str = "png";
const PNG_MIME: &str = "image/png";
const SILHOUETTE: &str = "silhouette";

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct GuideArgs {
    #[serde(default)]
    topic: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ReferenceArgs {
    subject: String,
    #[serde(default)]
    kind: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PreviewArgs {
    spec: String,
    #[serde(default = "iso")]
    view: String,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SpecArgs {
    spec: String,
}

fn iso() -> String {
    "iso".into()
}

fn render_preview(args: &PreviewArgs) -> Result<CallToolResult, String> {
    let data = json_dict(&args.spec)?;
    let picture = render::render(&compile::compile_spec(&data)?, args.view == SILHOUETTE)?;
    let target = compat::out_or_scratch(&data, &format!("buildkit_{}", args.view), PNG, &args.out_dir)?;
    picture
        .save(&target)
        .map_err(|error| format!("{}: {error}", path_text(&target)))?;
    let bytes = fs::read(&target).map_err(|error| format!("{}: {error}", path_text(&target)))?;
    let line = format!(
        "path={} mime={PNG_MIME} size={}x{} view={}",
        path_text(&target),
        picture.width(),
        picture.height(),
        args.view
    );
    Ok(CallToolResult::success(vec![
        ContentBlock::image(STANDARD.encode(bytes), PNG_MIME),
        ContentBlock::text(line),
    ]))
}

struct Buildkit;

#[tool_router]
impl Buildkit {
    #[tool(
        description = "Embedded low-poly 3D design principles, all of them or one topic: method (blockout first) /\n\
        silhouette / proportion / composition / color / light / consistency / subjects. Grounded in\n\
        established game-art practice."
    )]
    fn design_guide(&self, Parameters(args): Parameters<GuideArgs>) -> CallToolResult {
        CallToolResult::success(vec![ContentBlock::text(guide::design_guide(&args.topic))])
    }

    #[tool(
        description = "Build a reference brief before modeling: targeted web-search queries for `subject` (photos,\n\
        low-poly refs, and for buildings plans/elevations), what to extract (masses, proportions, opening\n\
        positions, palette) and how to translate it to the spec. kind = building/house/tree/prop. It does\n\
        NOT fetch images: run the queries with your own web search."
    )]
    fn search_reference(&self, Parameters(args): Parameters<ReferenceArgs>) -> CallToolResult {
        reply(Ok(guide::reference_brief(&args.subject, &args.kind)))
    }

    #[tool(
        description = "Render a blockout preview of a 3D spec and return the image plus a 'path=' line. spec is JSON:\n\
        {type:building|house|tree|group, ...}. building = {footprint:[w,d], storeys, storey_height, roof,\n\
        openings:{door,windows}, palette}. group = {parts:[part]}, part = {color, at, and one shape: box:[w,h,d]\n\
        (centered on at) | prism:{base:[w,d], height} | tri:[[x,y,z]x3] | round:{radius: r|[rx,rz], height,\n\
        sides (8), taper (1 = column, 0 = cone)} | ball:{radius: r|[rx,ry,rz], sides (8), rings (4)}} (round and\n\
        prism stand on at, ball is centered on it). Any part also takes rotate: yaw | [x,y,z] degrees around at,\n\
        repeat:{count, step:[dx,dy,dz]}, radial:{count, center?} (copies turned around Y) and mirror: 'x'|'z'|\n\
        ['x','z'] (copies reflected through the group origin), applied in that order: symmetric builds by data.\n\
        view='iso' (flat-shaded) or 'silhouette' (the readability test).\n\
        It's a massing/proportion preview, not a final render (Godot does that)."
    )]
    fn render_preview(&self, Parameters(args): Parameters<PreviewArgs>) -> CallToolResult {
        render_preview(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Validate a 3D spec against low-poly blockout rules: proportion and scale (storey, door fit,\n\
        footprint ratio) and palette size, plus the silhouette-test reminder. spec is JSON."
    )]
    fn check(&self, Parameters(args): Parameters<SpecArgs>) -> CallToolResult {
        reply(json_dict(&args.spec).and_then(|data| check::check(&data)))
    }

    #[tool(
        description = "Emit a Godot-ready def from the spec: for a building, a `house_builder`-style def (size/height/\n\
        roof_height/wall_color/roof_color/door) ready for HouseBuilder.build; otherwise a generic\n\
        primitives def plus a GDScript FormBuilder that builds it. spec is JSON."
    )]
    fn godot_def(&self, Parameters(args): Parameters<SpecArgs>) -> CallToolResult {
        reply(json_dict(&args.spec).and_then(|data| godot::godot_def(&data)))
    }
}

#[tool_handler(
    name = "buildkit",
    instructions = "Low-poly 3D designed by data and previewed before anything reaches an engine. Engine-agnostic \
    spec; Godot is only the handoff format.\nTools: design_guide, search_reference, render_preview, check, \
    godot_def.\nReach for it when blocking out a building, prop or tree. Read design_guide first, and preview \
    before handing anything over."
)]
impl ServerHandler for Buildkit {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Ok(service) = Buildkit.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
