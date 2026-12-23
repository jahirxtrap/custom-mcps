use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use compat::{path_text, py_float, py_str, truthy};
use serde_json::{Map, Value, json};

use crate::draw::{hex, hex_to_rgb};
use crate::office::Package;
use crate::{WORKER, organizer_png};

const SHARED: [&str; 3] = ["style", "start_color", "background"];
const ACCENTS: [&str; 6] = ["accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
const REPORT_COLORS: [&str; 2] = ["primary", "accent"];
const FIGURE_CM: f64 = 16.0;
const CM_PER_INCH: f64 = 2.54;
const DRAWN_WIDER: f64 = 1.3;
const FIGURE_TEXT: f64 = 0.66;

struct Figures(Vec<PathBuf>);

impl Drop for Figures {
    fn drop(&mut self) {
        for figure in &self.0 {
            let _ = fs::remove_file(figure);
        }
    }
}

fn suffix(format: &str) -> &'static str {
    match format {
        "docx" => "docx",
        "pptx" => "pptx",
        _ => "pdf",
    }
}

fn settings(data: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut shared: Map<String, Value> = SHARED
        .iter()
        .filter_map(|key| data.get(*key).map(|value| ((*key).to_string(), value.clone())))
        .collect();
    let template = data
        .get("template")
        .filter(|template| truthy(template))
        .and_then(|template| Package::open(Path::new(&py_str(template))).ok());
    let theme = template.as_ref().map(Package::theme).unwrap_or_default();
    let palette: Vec<Value> = match data.get("palette") {
        Some(Value::Array(colors)) => colors.clone(),
        Some(Value::Object(named)) => REPORT_COLORS
            .iter()
            .filter_map(|name| named.get(*name).cloned())
            .collect(),
        _ => ACCENTS
            .iter()
            .filter_map(|name| theme.get(*name).map(|color| json!(color)))
            .collect(),
    };
    shared.insert("palette".into(), Value::Array(palette));
    let asked = shared.get("background").filter(|color| truthy(color)).map(py_str);
    if let Some(color) = asked.or_else(|| template.and_then(|package| package.background(&theme))) {
        shared.insert("background".into(), json!(hex(hex_to_rgb(&color)?)));
    }
    Ok(shared)
}

fn draw_blocks(
    data: &mut Map<String, Value>,
    deck: &Map<String, Value>,
    figures: &mut Figures,
) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    let blocks = data.get_mut("blocks").and_then(Value::as_array_mut);
    for (index, block) in blocks.into_iter().flatten().enumerate() {
        let Some(block) = block
            .as_object_mut()
            .filter(|block| block.get("type") == Some(&json!("organizer")))
        else {
            continue;
        };
        let place = format!("blocks[{index}]");
        let mut spec = compat::as_dict(block.get("organizer").unwrap_or(&Value::Null))
            .map_err(|_| format!("{place} needs an 'organizer' object"))?
            .clone();
        let width = block.get("width_cm").filter(|width| truthy(width));
        let width = width.map_or(Ok(FIGURE_CM), py_float)? / CM_PER_INCH * DRAWN_WIDER;
        spec.entry("width").or_insert(json!(width));
        spec.entry("text_scale").or_insert(json!(FIGURE_TEXT));
        let (image, found) = organizer_png::draw(&spec, deck).map_err(|error| format!("{place}: {error}"))?;
        let path = compat::scratch("organizer", "png", "")?;
        fs::write(&path, &image.png).map_err(|error| format!("{}: {error}", path_text(&path)))?;
        block.remove("organizer");
        block.insert("type".into(), json!("image"));
        block.insert("path".into(), json!(path_text(&path)));
        figures.0.push(path);
        warnings.extend(found.into_iter().map(|warning| format!("{place}: {warning}")));
    }
    Ok(warnings)
}

pub fn render_document(spec: &str, out_dir: &str) -> Result<Value, String> {
    let mut data = compat::json_dict(spec)?;
    let format = py_str(data.get("format").unwrap_or(&json!("report"))).to_lowercase();
    let suffix = suffix(&format);
    let target = compat::out_or_scratch(&data, &format, suffix, out_dir)?;
    let written = compat::suffix(&compat::file_name(&target)).to_lowercase();
    if written != format!(".{suffix}") {
        return Err(format!(
            "out must end in .{suffix} for format '{format}': {}",
            path_text(&target)
        ));
    }
    let deck = settings(&data)?;
    let mut figures = Figures(Vec::new());
    let warnings = draw_blocks(&mut data, &deck, &mut figures)?;
    let command = env::current_exe().map_err(|error| error.to_string())?;
    let mut report = pyworker::run(
        WORKER,
        "render_document",
        json!({
            "spec": data,
            "target": path_text(&target),
            "organizers": {"command": path_text(&command), "deck": deck},
        }),
    )?;
    if !warnings.is_empty() {
        report["warnings"] = json!(warnings);
    }
    Ok(report)
}
