use std::collections::HashSet;

use compat::{as_dict, py_items, py_str, python_float};
use serde_json::{Value, json};

use crate::compile::{
    Color, DOOR, DOOR_W, Dict, LEAVES, ROOF, TRUNK, WALL, WINDOW, along_x, building, compile_spec, door_fallback,
    is_building, kind, nested, number, palette, part_color, py_max, py_min,
};

const STOREY_RANGE: (f64, f64) = (2.2, 4.0);
const DOOR_CLEARANCE: f64 = 0.6;
const MAX_RATIO: f64 = 4.0;
const MIN_SIDE: f64 = 1e-3;
const MAX_COLORS: usize = 5;
const NOTE: &str = "Heuristic blockout check (proportion/scale, door fit, palette). For the silhouette test, render \
    with view='silhouette' and confirm it reads from every angle.";

fn palette_colors(spec: &Dict, kind: &str) -> Result<HashSet<Color>, String> {
    let found = if is_building(kind) {
        let colors = palette(spec)?;
        vec![
            colors.color(WALL)?,
            colors.color(ROOF)?,
            colors.color(DOOR)?,
            colors.color(WINDOW)?,
        ]
    } else if kind == "tree" {
        let colors = palette(spec)?;
        vec![colors.color(TRUNK)?, colors.color(LEAVES)?]
    } else {
        let parts = spec.get("parts").map_or(Ok(Vec::new()), py_items)?;
        parts
            .iter()
            .map(|part| as_dict(part).and_then(part_color))
            .collect::<Result<Vec<_>, _>>()?
    };
    Ok(found.into_iter().collect())
}

fn ratio_text(ratio: f64) -> String {
    if ratio.is_infinite() {
        python_float(ratio)
    } else {
        format!("{ratio:.1}")
    }
}

fn building_issues(spec: &Dict) -> Result<Vec<String>, String> {
    let shape = building(spec)?;
    let (width, depth, storey) = (shape.width, shape.depth, shape.storey_height);
    let mut issues = Vec::new();
    if !(STOREY_RANGE.0 <= storey && storey <= STOREY_RANGE.1) {
        issues.push(format!(
            "storey_height {} m is outside the human range ~2.4-3.2",
            python_float(storey)
        ));
    }
    let door = nested(nested(Some(spec), "openings")?, "door")?;
    let door_width = door.map_or(Ok(DOOR_W), |door| number(door, "width", DOOR_W))?;
    let side = door
        .and_then(|door| door.get("side"))
        .map_or_else(|| door_fallback(spec), py_str);
    let wall_len = if along_x(&side) { width } else { depth };
    if door_width > wall_len - DOOR_CLEARANCE {
        issues.push(format!(
            "door width {} m does not fit the {side} wall ({} m)",
            python_float(door_width),
            python_float(wall_len)
        ));
    }
    let ratio = py_max(width, depth) / py_max(MIN_SIDE, py_min(width, depth));
    if ratio > MAX_RATIO {
        issues.push(format!(
            "footprint ratio {}:1 is very elongated; check the proportion",
            ratio_text(ratio)
        ));
    }
    Ok(issues)
}

pub fn check(spec: &Dict) -> Result<Value, String> {
    let kind = kind(spec);
    let prims = compile_spec(spec)?;
    let colors = palette_colors(spec, &kind)?;
    let mut issues = if is_building(&kind) {
        building_issues(spec)?
    } else {
        Vec::new()
    };
    if colors.len() > MAX_COLORS {
        issues.push(format!(
            "{} colors; low-poly reads best with <=4-5 (limit the palette)",
            colors.len()
        ));
    }
    Ok(json!({
        "type": kind,
        "primitive_count": prims.len(),
        "colors": colors.len(),
        "ok": issues.is_empty(),
        "issues": issues,
        "note": NOTE,
    }))
}
