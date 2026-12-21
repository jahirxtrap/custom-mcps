mod guide;
mod imaging;
mod pixels;
mod sheets;
mod spec;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use compat::{failed, path_text, reply};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::pixels::{build_ramp, hex_to_rgb, rgb_to_hex};

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct GuideArgs {
    #[serde(default)]
    size: i64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct RenderArgs {
    spec: String,
    #[serde(default)]
    out_dir: String,
    #[serde(default)]
    scale: i64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct FromGridArgs {
    grid: String,
    size: i64,
    out: String,
    #[serde(default)]
    palette: String,
    #[serde(default)]
    out_dir: String,
    #[serde(default)]
    scale: i64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ToGridArgs {
    path: String,
    #[serde(default = "hex_format")]
    fmt: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PreviewArgs {
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    folder: String,
    #[serde(default)]
    scale: i64,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PatchArgs {
    path: String,
    edits: String,
    #[serde(default)]
    palette: String,
    #[serde(default)]
    out: String,
    #[serde(default)]
    out_dir: String,
    #[serde(default)]
    scale: i64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct CompareArgs {
    before: Vec<String>,
    after: Vec<String>,
    #[serde(default)]
    scale: i64,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct AnimateArgs {
    frames: Vec<String>,
    #[serde(default = "eight_frames")]
    fps: i64,
    #[serde(default)]
    scale: i64,
    #[serde(default)]
    out: String,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PaletteArgs {
    #[serde(default)]
    path: String,
    #[serde(default)]
    base: String,
    #[serde(default = "art_kind")]
    kind: String,
    #[serde(default = "five_steps")]
    steps: i64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ReferenceArgs {
    subject: String,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    kind: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PathArgs {
    path: String,
}

fn hex_format() -> String {
    "hex".into()
}

fn art_kind() -> String {
    "art".into()
}

fn five_steps() -> i64 {
    5
}

fn eight_frames() -> i64 {
    8
}

const PNG: &str = "png";
const GIF: &str = "gif";

fn image_block(path: &Path) -> Result<ContentBlock, String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path_text(path)))?;
    Ok(ContentBlock::image(STANDARD.encode(bytes), "image/png"))
}

fn shown(native: &Path, out_dir: &str, scale: i64) -> Result<CallToolResult, String> {
    let native_text = path_text(native);
    let picture = imaging::montage(std::slice::from_ref(&native_text), scale)?;
    let preview = compat::scratch("preview", PNG, out_dir)?;
    imaging::save(&picture, &preview)?;
    let loaded = imaging::load(&native_text)?;
    let colors = imaging::count_colors(&native_text)?.len();
    let summary = format!(
        "path={native_text} mime=image/png size={}x{} colors={colors} preview={}",
        loaded.width(),
        loaded.height(),
        path_text(&preview)
    );
    Ok(CallToolResult::success(vec![
        image_block(&preview)?,
        ContentBlock::text(summary),
    ]))
}

fn render_sprite(args: &RenderArgs) -> Result<CallToolResult, String> {
    let data = compat::json_dict(&args.spec)?;
    let grid = spec::build_from_spec(&data)?;
    let native = compat::out_or_scratch(&data, "sprite", PNG, &args.out_dir)?;
    grid.save(&native)?;
    shown(&native, &args.out_dir, args.scale)
}

fn from_grid(args: &FromGridArgs) -> Result<CallToolResult, String> {
    let rows: Value = serde_json::from_str(&args.grid).map_err(|error| error.to_string())?;
    let palette = if args.palette.is_empty() {
        None
    } else {
        Some(compat::json_dict(&args.palette)?)
    };
    let grid = imaging::payload_to_grid(&rows, palette.as_ref(), args.size)?;
    let native = PathBuf::from(&args.out);
    grid.save(&native)?;
    shown(&native, &args.out_dir, args.scale)
}

fn preview(args: &PreviewArgs) -> Result<CallToolResult, String> {
    let mut paths = args.paths.clone();
    if !args.folder.is_empty() {
        paths.extend(sheets::folder_pngs(&args.folder)?);
    }
    let loaded = paths
        .iter()
        .map(|path| imaging::load(path))
        .collect::<Result<Vec<_>, _>>()?;
    let picture = imaging::montage_of(&loaded, args.scale)?;
    let path = compat::scratch("montage", PNG, &args.out_dir)?;
    imaging::save(&picture, &path)?;
    let line = format!(
        "path={} mime=image/png size={}x{} sources={}",
        path_text(&path),
        picture.width(),
        picture.height(),
        paths.len()
    );
    let mut blocks = vec![image_block(&path)?, ContentBlock::text(line)];
    if !args.folder.is_empty() {
        let listed: Vec<Value> = paths
            .iter()
            .zip(&loaded)
            .map(|(source, picture)| sheets::describe(source, picture))
            .collect();
        let listing = json!({"order": "left to right, top to bottom", "sprites": listed});
        blocks.push(ContentBlock::text(listing.to_string()));
    }
    Ok(CallToolResult::success(blocks))
}

fn patch(args: &PatchArgs) -> Result<CallToolResult, String> {
    let before = imaging::load(&args.path)?;
    let palette = if args.palette.is_empty() {
        sheets::index_palette(&before)
    } else {
        compat::json_dict(&args.palette)?
    };
    let edits: Value = serde_json::from_str(&args.edits).map_err(|error| format!("edits: {error}"))?;
    let mut after = before.clone();
    let changed = sheets::patch(&mut after, &edits, &palette)?;
    let target = if args.out.is_empty() {
        compat::scratch("patched", PNG, &args.out_dir)?
    } else {
        PathBuf::from(&args.out)
    };
    imaging::save(&after, &target)?;
    let picture = imaging::montage_of(&[before, after], args.scale)?;
    let preview = compat::scratch("patch", PNG, &args.out_dir)?;
    imaging::save(&picture, &preview)?;
    let line = format!(
        "path={} mime=image/png changed={changed} preview={} (before, after)",
        path_text(&target),
        path_text(&preview)
    );
    Ok(CallToolResult::success(vec![
        image_block(&preview)?,
        ContentBlock::text(line),
    ]))
}

fn compare(args: &CompareArgs) -> Result<CallToolResult, String> {
    let (picture, report) = sheets::compare(&args.before, &args.after, args.scale)?;
    let path = compat::scratch("compare", PNG, &args.out_dir)?;
    imaging::save(&picture, &path)?;
    let line = format!(
        "path={} mime=image/png size={}x{} layout=before row, after row, then each pair at 1x",
        path_text(&path),
        picture.width(),
        picture.height()
    );
    Ok(CallToolResult::success(vec![
        image_block(&path)?,
        ContentBlock::text(line),
        ContentBlock::text(json!({"pairs": report}).to_string()),
    ]))
}

fn animate(args: &AnimateArgs) -> Result<CallToolResult, String> {
    let target = if args.out.is_empty() {
        compat::scratch("animation", GIF, &args.out_dir)?
    } else {
        PathBuf::from(&args.out)
    };
    let (side, frames) = sheets::animate(&args.frames, args.fps, args.scale, &target)?;
    let bytes = fs::read(&target).map_err(|error| format!("{}: {error}", path_text(&target)))?;
    let line = format!(
        "path={} mime=image/gif size={side}x{side} frames={frames} fps={}",
        path_text(&target),
        args.fps.max(1)
    );
    Ok(CallToolResult::success(vec![
        ContentBlock::image(STANDARD.encode(bytes), "image/gif"),
        ContentBlock::text(line),
    ]))
}

fn palette(args: &PaletteArgs) -> Result<Value, String> {
    if !args.base.is_empty() {
        let colors = build_ramp(hex_to_rgb(&args.base)?, &args.kind, args.steps);
        let ramp: Vec<String> = colors.into_iter().map(rgb_to_hex).collect();
        return Ok(json!({"kind": args.kind, "steps": args.steps, "ramp": ramp}));
    }
    if !args.path.is_empty() {
        let counts = imaging::count_colors(&args.path)?;
        let picture = imaging::load(&args.path)?;
        let (width, height) = (picture.width(), picture.height());
        let (low, high) = guide::color_limit(i64::from(width.max(height)));
        return Ok(json!({
            "size": [width, height],
            "count": counts.len(),
            "budget": [low, high],
            "within_budget": counts.len() as i64 <= high,
            "colors": counts,
        }));
    }
    Err("provide 'path' to inspect or 'base' to generate".into())
}

struct Pixelart;

#[tool_router]
impl Pixelart {
    #[tool(
        description = "Return the embedded pixel-art principles (silhouette, hue-shift, top-left light,\n\
        outline + gotchas, per-size color budgets). Pass size (8/16/32/64) to tune the budget."
    )]
    fn pixel_guide(&self, Parameters(args): Parameters<GuideArgs>) -> CallToolResult {
        CallToolResult::success(vec![ContentBlock::text(guide::guide(args.size))])
    }

    #[tool(
        description = "Render a sprite from a declarative JSON spec and return an upscaled preview image\n\
        plus a 'path=' summary line. Spec: {size, layers:[{shape, fill}], outline?, symmetry?, out?}.\n\
        shape = {rows:[...]} | {rect:[x0,y0,x1,y1]} | {disc:[cx,cy,r]} | {pixels:[[x,y]...]} | a list (union).\n\
        fill = {color:'#rrggbb'} | {ramp:{base,kind:art|skin|hair|gray,steps}, shade:{ambient,top,left}|{sphere:{cx,cy,r}}}.\n\
        The native PNG goes to spec.out or a temp file; the preview goes to out_dir or temp."
    )]
    fn render_sprite(&self, Parameters(args): Parameters<RenderArgs>) -> CallToolResult {
        render_sprite(&args).unwrap_or_else(failed)
    }

    #[tool(
        name = "from_grid",
        description = "Build a native PNG from an explicit 2D matrix. Cells are '#rrggbb'/null (hex), or symbols\n\
        plus a palette map {symbol:'#rrggbb'}. Returns the upscaled preview + a 'path=' line."
    )]
    fn grid_to_png(&self, Parameters(args): Parameters<FromGridArgs>) -> CallToolResult {
        from_grid(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Dump a PNG as a 2D matrix. fmt='hex' -> rows of '#rrggbb'/null; fmt='index' -> rows of\n\
        symbols plus a {symbol:'#rrggbb'} palette. Use it to read a reference or edit an existing PNG."
    )]
    fn to_grid(&self, Parameters(args): Parameters<ToGridArgs>) -> CallToolResult {
        reply(imaging::image_to_payload(&args.path, &args.fmt))
    }

    #[tool(
        description = "Upscale one or more PNGs with NEAREST on a checkerboard for inspection (never blurs).\n\
        Returns the montage image + a 'path=' line. scale=0 auto-scales to ~512px. `folder` adds every PNG\n\
        under it (up to 200, sorted by path): the sheet of a whole sprite set, listed with each sprite's\n\
        size, content box and colors in montage order."
    )]
    fn preview(&self, Parameters(args): Parameters<PreviewArgs>) -> CallToolResult {
        preview(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Edit an existing PNG by rows instead of redrawing it: `edits` is JSON [[x, y, \"cells\"], ...],\n\
        each a run of cells written from (x, y) to the right, where '.' clears a pixel, ' ' keeps it and any\n\
        other symbol is a palette key. `palette` is JSON {symbol: '#rrggbb'}; without it the keys are the ones\n\
        to_grid(fmt='index') reports for this image. Writes to `out`, or to a temp file when it is empty (pass\n\
        the source path to edit in place), and returns the before/after preview with the changed count."
    )]
    fn patch(&self, Parameters(args): Parameters<PatchArgs>) -> CallToolResult {
        patch(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Compare sprites before and after a change: `before` and `after` are paired lists of PNGs.\n\
        One image shows the before row and the after row upscaled, then each pair side by side at 1x; the\n\
        text gives per image its size, content box and colors, and the pixels that changed when the sizes match."
    )]
    fn compare(&self, Parameters(args): Parameters<CompareArgs>) -> CallToolResult {
        compare(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Play frames as an animated GIF to check a walk cycle or an effect: `frames` are PNG paths in\n\
        order, `fps` frames per second (default 8), on the inspection checkerboard, upscaled like preview.\n\
        Writes to `out` or a temp file and returns the GIF."
    )]
    fn animate(&self, Parameters(args): Parameters<AnimateArgs>) -> CallToolResult {
        animate(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Inspect or generate a palette. With path: extract distinct colors, counts, and check the\n\
        per-size budget. With base ('#rrggbb'): generate a ramp (kind=art|skin|hair|gray)."
    )]
    fn palette(&self, Parameters(args): Parameters<PaletteArgs>) -> CallToolResult {
        reply(palette(&args))
    }

    #[tool(
        description = "Build a reference brief before drawing (optional, but it makes results much better). Returns\n\
        targeted web-search queries for `subject` (realistic photos and similar pixel arts), what to\n\
        extract (silhouette, proportions, palette, light) and how to translate it to pixels at `size`.\n\
        kind = character/creature/item/tile/environment. It does NOT fetch images: run the queries with\n\
        your own web search/fetch, read a downloaded reference with to_grid/palette, then render_sprite."
    )]
    fn search_reference(&self, Parameters(args): Parameters<ReferenceArgs>) -> CallToolResult {
        reply(Ok(guide::reference_brief(&args.subject, args.size, &args.kind)))
    }

    #[tool(
        description = "Validate a PNG against the pixel-art rules: anti-aliasing (semi-transparent pixels),\n\
        content touching the canvas edge, isolated/floating pixels, and the per-size color budget."
    )]
    fn check(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(imaging::validate(&args.path))
    }
}

#[tool_handler(
    name = "pixelart",
    instructions = "Pixel art by data: build a sprite from a spec or edit an existing one by rows, then inspect and \
    verify it. Any size, engine-agnostic.\nTools: pixel_guide, search_reference, render_sprite, from_grid, to_grid, \
    patch, preview, compare, animate, palette, check.\nReach for it when the subject is pixel art -- a character, \
    creature, item or tile. Read pixel_guide first; to change a sprite that exists, read it with to_grid and change \
    it with patch rather than redrawing it, and show compare before replacing the original. Previews verify the \
    result, they are never the drawing method."
)]
impl ServerHandler for Pixelart {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Ok(service) = Pixelart.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
