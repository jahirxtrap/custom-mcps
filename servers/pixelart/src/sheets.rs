use std::fs::File;
use std::path::Path;

use compat::{path_text, rglob};
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, Rgba, RgbaImage};
use serde_json::{Map, Value, json};

use crate::imaging::{BACKGROUND, PAD, draw_cell, factor_for, load, native_side, symbols_of};
use crate::pixels::hex_to_rgb;

const FOLDER_LIMIT: usize = 200;
const CLEAR: Rgba<u8> = Rgba([0, 0, 0, 0]);
const KEEP: char = ' ';
const ERASE: char = '.';

pub fn bbox(picture: &RgbaImage) -> Option<[u32; 4]> {
    let mut found: Option<[u32; 4]> = None;
    for (x, y, pixel) in picture.enumerate_pixels() {
        if pixel[3] == 0 {
            continue;
        }
        found = Some(match found {
            None => [x, y, x, y],
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        });
    }
    found
}

pub fn describe(path: &str, picture: &RgbaImage) -> Value {
    let colors = symbols_of(picture).len();
    let content = bbox(picture).map(|[x0, y0, x1, y1]| json!([x1 - x0 + 1, y1 - y0 + 1]));
    json!({
        "path": path,
        "size": [picture.width(), picture.height()],
        "bbox": bbox(picture),
        "content": content,
        "colors": colors,
    })
}

pub fn folder_pngs(folder: &str) -> Result<Vec<String>, String> {
    let base = Path::new(folder);
    if !base.is_dir() {
        return Err(format!("{folder}: not a folder"));
    }
    let mut found: Vec<String> = rglob(base, ".png").iter().map(|file| path_text(file)).collect();
    found.sort();
    found.truncate(FOLDER_LIMIT);
    Ok(found)
}

fn cells(edit: &Value) -> Result<(i64, i64, &str), String> {
    let shape = "each edit is [x, y, \"cells\"]";
    let parts = edit.as_array().filter(|parts| parts.len() == 3).ok_or(shape)?;
    let x = parts[0].as_i64().ok_or(shape)?;
    let y = parts[1].as_i64().ok_or(shape)?;
    Ok((x, y, parts[2].as_str().ok_or(shape)?))
}

pub fn patch(picture: &mut RgbaImage, edits: &Value, palette: &Map<String, Value>) -> Result<usize, String> {
    let list = edits.as_array().ok_or("edits must be a list of [x, y, \"cells\"]")?;
    let (width, height) = (i64::from(picture.width()), i64::from(picture.height()));
    let mut changed = 0;
    for edit in list {
        let (left, y, row) = cells(edit)?;
        for (offset, symbol) in row.chars().enumerate() {
            if symbol == KEEP {
                continue;
            }
            let x = left + offset as i64;
            if !(0..width).contains(&x) || !(0..height).contains(&y) {
                return Err(format!("({x}, {y}) is outside the {width}x{height} canvas"));
            }
            let pixel = if symbol == ERASE {
                CLEAR
            } else {
                let key = symbol.to_string();
                let color = palette
                    .get(&key)
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("'{key}' is not in the palette"))?;
                let [red, green, blue] = hex_to_rgb(color)?;
                Rgba([red as u8, green as u8, blue as u8, 255])
            };
            let (column, line) = (x as u32, y as u32);
            if *picture.get_pixel(column, line) != pixel {
                picture.put_pixel(column, line, pixel);
                changed += 1;
            }
        }
    }
    Ok(changed)
}

pub fn index_palette(picture: &RgbaImage) -> Map<String, Value> {
    symbols_of(picture)
        .into_iter()
        .map(|(color, symbol)| (symbol, json!(color)))
        .collect()
}

fn changed_pixels(before: &RgbaImage, after: &RgbaImage) -> Option<usize> {
    (before.dimensions() == after.dimensions()).then(|| {
        before
            .pixels()
            .zip(after.pixels())
            .filter(|(left, right)| left != right)
            .count()
    })
}

pub fn compare(before: &[String], after: &[String], scale: i64) -> Result<(RgbaImage, Vec<Value>), String> {
    if before.is_empty() || before.len() != after.len() {
        return Err("before and after must list the same number of images, at least one".into());
    }
    let olds = before.iter().map(|path| load(path)).collect::<Result<Vec<_>, _>>()?;
    let news = after.iter().map(|path| load(path)).collect::<Result<Vec<_>, _>>()?;
    let native = native_side(&olds).max(native_side(&news));
    let factor = factor_for(native, scale)?;
    let cell = native * factor;
    let column = cell.max(2 * native + PAD);
    let pairs = before.len() as u32;
    let width = pairs * (column + PAD) + PAD;
    let height = 2 * (cell + PAD) + native + 2 * PAD;
    let mut out = RgbaImage::from_pixel(width, height, BACKGROUND);
    let mut report = Vec::new();
    for (index, (old, new)) in olds.iter().zip(&news).enumerate() {
        let left = PAD + index as u32 * (column + PAD);
        let centered = left + (column - cell) / 2;
        draw_cell(&mut out, old, centered, PAD, cell, factor);
        draw_cell(&mut out, new, centered, 2 * PAD + cell, cell, factor);
        let small_top = 3 * PAD + 2 * cell;
        let small_left = left + (column - (2 * native + PAD)) / 2;
        draw_cell(&mut out, old, small_left, small_top, native, 1);
        draw_cell(&mut out, new, small_left + native + PAD, small_top, native, 1);
        report.push(json!({
            "before": describe(&before[index], old),
            "after": describe(&after[index], new),
            "changed_pixels": changed_pixels(old, new),
        }));
    }
    Ok((out, report))
}

pub fn animate(frames: &[String], fps: i64, scale: i64, target: &Path) -> Result<(u32, usize), String> {
    if frames.is_empty() {
        return Err("no frames to animate".into());
    }
    let loaded = frames.iter().map(|path| load(path)).collect::<Result<Vec<_>, _>>()?;
    let native = native_side(&loaded);
    let factor = factor_for(native, scale)?;
    let cell = native * factor;
    let rate = u32::try_from(fps.max(1)).map_err(|error| error.to_string())?;
    let delay = Delay::from_numer_denom_ms(1000, rate);
    let file = File::create(target).map_err(|error| format!("{}: {error}", path_text(target)))?;
    let mut encoder = GifEncoder::new(file);
    encoder
        .set_repeat(Repeat::Infinite)
        .map_err(|error| error.to_string())?;
    for picture in &loaded {
        let mut canvas = RgbaImage::from_pixel(cell, cell, BACKGROUND);
        draw_cell(&mut canvas, picture, 0, 0, cell, factor);
        encoder
            .encode_frame(Frame::from_parts(canvas, 0, 0, delay))
            .map_err(|error| error.to_string())?;
    }
    Ok((cell, loaded.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_keep_erase_and_paint_inside_the_canvas() {
        let mut picture = RgbaImage::from_pixel(4, 2, Rgba([10, 20, 30, 255]));
        let palette: Map<String, Value> = [("r".to_string(), json!("#ff0000"))].into_iter().collect();
        let changed = patch(&mut picture, &json!([[0, 0, "r .r"]]), &palette).expect("patch");
        assert_eq!(changed, 3);
        assert_eq!(*picture.get_pixel(0, 0), Rgba([255, 0, 0, 255]));
        assert_eq!(*picture.get_pixel(1, 0), Rgba([10, 20, 30, 255]));
        assert_eq!(*picture.get_pixel(2, 0), CLEAR);
        assert!(patch(&mut picture, &json!([[3, 1, "rr"]]), &palette).is_err_and(|error| error.contains("outside")));
        assert!(patch(&mut picture, &json!([[0, 0, "z"]]), &palette).is_err_and(|error| error.contains("'z'")));
        assert_eq!(bbox(&picture), Some([0, 0, 3, 1]));
    }
}
