use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::Path;

use image::{Rgba, RgbaImage};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::guide::color_limit;
use crate::pixels::{Grid, NEIGHBORS, hex_to_rgb};

const DARK: Rgba<u8> = Rgba([74, 74, 86, 255]);
const LIGHT: Rgba<u8> = Rgba([94, 94, 108, 255]);
pub const BACKGROUND: Rgba<u8> = Rgba([38, 38, 46, 255]);
const TARGET: u32 = 512;
pub const PAD: u32 = 8;
const PRECISION_BITS: u32 = 7;
const FLOATING_SHOWN: usize = 32;
const SYMBOLS: u32 = 26;

pub fn load(path: &str) -> Result<RgbaImage, String> {
    image::open(path)
        .map(|picture| picture.to_rgba8())
        .map_err(|error| format!("{path}: {error}"))
}

fn hex(pixel: &Rgba<u8>) -> String {
    format!("#{:02x}{:02x}{:02x}", pixel[0], pixel[1], pixel[2])
}

pub fn symbols_of(picture: &RgbaImage) -> IndexMap<String, String> {
    let mut symbols: IndexMap<String, String> = IndexMap::new();
    for pixel in picture.pixels().filter(|pixel| pixel[3] != 0) {
        let count = symbols.len() as u32;
        symbols.entry(hex(pixel)).or_insert_with(|| {
            if count < SYMBOLS {
                char::from_u32('a' as u32 + count).unwrap_or('?').to_string()
            } else {
                count.to_string()
            }
        });
    }
    symbols
}

pub fn image_to_payload(path: &str, fmt: &str) -> Result<Value, String> {
    let picture = load(path)?;
    let rows = picture.rows();
    if fmt == "index" {
        let symbols = symbols_of(&picture);
        let grid: Vec<Vec<String>> = picture
            .rows()
            .map(|row| {
                row.map(|pixel| {
                    if pixel[3] == 0 {
                        ".".to_string()
                    } else {
                        symbols[&hex(pixel)].clone()
                    }
                })
                .collect()
            })
            .collect();
        let palette: Map<String, Value> = symbols.into_iter().map(|(key, symbol)| (symbol, json!(key))).collect();
        return Ok(json!({"size": picture.width(), "format": "index", "palette": palette, "grid": grid}));
    }
    let grid: Vec<Vec<Value>> = rows
        .map(|row| {
            row.map(|pixel| if pixel[3] == 0 { Value::Null } else { json!(hex(pixel)) })
                .collect()
        })
        .collect();
    Ok(json!({"size": picture.width(), "format": "hex", "grid": grid}))
}

fn cell_color(cell: &Value, palette: Option<&Map<String, Value>>) -> Result<Option<String>, String> {
    if cell.is_null() || cell.as_str().is_some_and(|text| text.is_empty() || text == ".") {
        return Ok(None);
    }
    let mapped = match (palette, cell.as_str()) {
        (Some(palette), Some(key)) if !palette.is_empty() => palette.get(key).unwrap_or(cell),
        _ => cell,
    };
    mapped
        .as_str()
        .map(|text| Some(text.to_string()))
        .ok_or_else(|| compat::no_attribute(mapped, "lstrip"))
}

pub fn payload_to_grid(rows: &Value, palette: Option<&Map<String, Value>>, size: i64) -> Result<Grid, String> {
    let mut grid = Grid::new(size)?;
    let rows = rows.as_array().ok_or("grid must be a list of rows")?;
    for (y, row) in rows.iter().enumerate() {
        let cells: Vec<Value> = match row {
            Value::Array(cells) => cells.clone(),
            Value::String(text) => text.chars().map(|ch| Value::String(ch.to_string())).collect(),
            other => return Err(format!("{} is not iterable", compat::py_repr(other))),
        };
        for (x, cell) in cells.iter().enumerate() {
            if let Some(color) = cell_color(cell, palette)? {
                grid.put(x as i64, y as i64, Some(hex_to_rgb(&color)?));
            }
        }
    }
    Ok(grid)
}

pub fn count_colors(path: &str) -> Result<Map<String, Value>, String> {
    let picture = load(path)?;
    let mut counts: IndexMap<String, usize> = IndexMap::new();
    for pixel in picture.pixels().filter(|pixel| pixel[3] == 255) {
        *counts.entry(hex(pixel)).or_default() += 1;
    }
    let mut ordered: Vec<(String, usize)> = counts.into_iter().collect();
    ordered.sort_by_key(|(_, count)| Reverse(*count));
    Ok(ordered.into_iter().map(|(key, count)| (key, json!(count))).collect())
}

pub fn validate(path: &str) -> Result<Value, String> {
    let picture = load(path)?;
    let (width, height) = (i64::from(picture.width()), i64::from(picture.height()));
    let mut solid: HashSet<(i64, i64)> = HashSet::new();
    let mut order: Vec<(i64, i64)> = Vec::new();
    let mut colors: HashSet<String> = HashSet::new();
    let mut antialiased = 0;
    for (x, y, pixel) in picture.enumerate_pixels() {
        match pixel[3] {
            0 => {}
            255 => {
                solid.insert((i64::from(x), i64::from(y)));
                order.push((i64::from(x), i64::from(y)));
                colors.insert(hex(pixel));
            }
            _ => antialiased += 1,
        }
    }
    let touches = |filter: &dyn Fn(&(i64, i64)) -> bool| solid.iter().any(filter);
    let edges: Vec<&str> = [
        ("top", touches(&|p| p.1 == 0)),
        ("bottom", touches(&|p| p.1 == height - 1)),
        ("left", touches(&|p| p.0 == 0)),
        ("right", touches(&|p| p.0 == width - 1)),
    ]
    .into_iter()
    .filter(|(_, hit)| *hit)
    .map(|(name, _)| name)
    .collect();
    let floating: Vec<Value> = order
        .iter()
        .filter(|(x, y)| !NEIGHBORS.iter().any(|(dx, dy)| solid.contains(&(x + dx, y + dy))))
        .map(|(x, y)| json!([x, y]))
        .collect();
    let longest = width.max(height);
    let (low, high) = color_limit(longest);
    let mut issues = Vec::new();
    if antialiased > 0 {
        issues.push(format!(
            "{antialiased} semi-transparent (anti-aliased) pixels; pixel art should be opaque or transparent"
        ));
    }
    if !edges.is_empty() {
        issues.push(format!(
            "content touches canvas edge(s): {}; an outline cannot draw past the border",
            edges.join(", ")
        ));
    }
    if !floating.is_empty() {
        issues.push(format!(
            "{} isolated pixel(s) with no neighbor; likely floating/unbordered",
            floating.len()
        ));
    }
    if colors.len() as i64 > high {
        issues.push(format!(
            "{} colors exceeds the {high}-color budget for {longest}px sprites",
            colors.len()
        ));
    }
    Ok(json!({
        "size": [width, height],
        "colors": colors.len(),
        "color_budget": [low, high],
        "antialiased_pixels": antialiased,
        "edge_contact": edges,
        "floating_pixels": &floating[..floating.len().min(FLOATING_SHOWN)],
        "floating_count": floating.len(),
        "ok": issues.is_empty(),
        "issues": issues,
    }))
}

fn div255(value: u32) -> u32 {
    ((value >> 8) + value) >> 8
}

fn composite(under: &Rgba<u8>, over: &Rgba<u8>) -> Rgba<u8> {
    if over[3] == 0 {
        return *under;
    }
    let (source_alpha, below_alpha) = (u32::from(over[3]), u32::from(under[3]));
    let blend = below_alpha * (255 - source_alpha);
    let out_alpha = source_alpha * 255 + blend;
    let first = source_alpha * 255 * 255 * (1 << PRECISION_BITS) / out_alpha;
    let second = 255 * (1 << PRECISION_BITS) - first;
    let channel = |index: usize| {
        let mixed = u32::from(over[index]) * first + u32::from(under[index]) * second;
        (div255(mixed + (0x80 << PRECISION_BITS)) >> PRECISION_BITS) as u8
    };
    Rgba([channel(0), channel(1), channel(2), div255(out_alpha + 0x80) as u8])
}

pub fn native_side(pictures: &[RgbaImage]) -> u32 {
    pictures
        .iter()
        .map(|picture| picture.width().max(picture.height()))
        .max()
        .unwrap_or(1)
}

pub fn factor_for(native: u32, scale: i64) -> Result<u32, String> {
    if scale > 0 {
        u32::try_from(scale).map_err(|error| error.to_string())
    } else {
        Ok((TARGET / native.max(1)).max(1))
    }
}

pub fn draw_cell(out: &mut RgbaImage, picture: &RgbaImage, left: u32, top: u32, cell: u32, factor: u32) {
    let (scaled_width, scaled_height) = (picture.width() * factor, picture.height() * factor);
    let (offset_x, offset_y) = (
        cell.saturating_sub(scaled_width) / 2,
        cell.saturating_sub(scaled_height) / 2,
    );
    for y in 0..cell {
        for x in 0..cell {
            let checker = if ((x / factor) + (y / factor)).is_multiple_of(2) {
                LIGHT
            } else {
                DARK
            };
            let inside =
                (offset_x..offset_x + scaled_width).contains(&x) && (offset_y..offset_y + scaled_height).contains(&y);
            let pixel = if inside {
                composite(
                    &checker,
                    picture.get_pixel((x - offset_x) / factor, (y - offset_y) / factor),
                )
            } else {
                checker
            };
            let placed = composite(out.get_pixel(left + x, top + y), &pixel);
            out.put_pixel(left + x, top + y, placed);
        }
    }
}

pub fn montage_of(loaded: &[RgbaImage], scale: i64) -> Result<RgbaImage, String> {
    if loaded.is_empty() {
        return Err("no images to preview".into());
    }
    let native = native_side(loaded);
    let factor = factor_for(native, scale)?;
    let cell = native * factor;
    let count = loaded.len() as u32;
    let columns = count.min((f64::from(count).sqrt().round_ties_even() as u32).max(1));
    let rows = count.div_ceil(columns);
    let mut out = RgbaImage::from_pixel(columns * (cell + PAD) + PAD, rows * (cell + PAD) + PAD, BACKGROUND);
    for (index, picture) in loaded.iter().enumerate() {
        let index = index as u32;
        let (left, top) = (
            PAD + (index % columns) * (cell + PAD),
            PAD + (index / columns) * (cell + PAD),
        );
        draw_cell(&mut out, picture, left, top, cell, factor);
    }
    Ok(out)
}

pub fn montage(paths: &[String], scale: i64) -> Result<RgbaImage, String> {
    let loaded = paths.iter().map(|path| load(path)).collect::<Result<Vec<_>, _>>()?;
    montage_of(&loaded, scale)
}

pub fn save(picture: &RgbaImage, path: &Path) -> Result<(), String> {
    picture
        .save(path)
        .map_err(|error| format!("{}: {error}", compat::path_text(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composites_like_pillow() {
        let under = Rgba([94, 94, 108, 255]);
        assert_eq!(composite(&under, &Rgba([255, 0, 0, 255])), Rgba([255, 0, 0, 255]));
        assert_eq!(composite(&under, &Rgba([255, 0, 0, 0])), under);
        assert_eq!(composite(&under, &Rgba([255, 0, 0, 128])), Rgba([175, 47, 54, 255]));
        assert_eq!(
            composite(&Rgba([94, 94, 108, 40]), &Rgba([10, 200, 30, 200])),
            Rgba([13, 196, 33, 209])
        );
    }
}
