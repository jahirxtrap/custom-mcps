use compat::{py_str, py_strip, truthy};
use serde_json::{Map, Value};
use tiny_skia::{FillRule, LineCap, PathBuilder, Pixmap, Stroke, Transform};

use crate::draw::{Font, Rgb, color, encode, font_data, hex_to_rgb, paint, rounded, tint, wrap, write_text};

pub const PALETTE: &[&str] = &["#2d6cdf", "#e07b39", "#3a9d6b", "#9b5de5", "#c84b6b"];
const INK: Rgb = (33, 37, 41);
const CENTRAL: Rgb = (52, 58, 64);
const BACKGROUND: Rgb = (255, 255, 255);
const MARGIN: i64 = 40;
const PAD: i64 = 12;
const COL_GAP: i64 = 36;
const V_GAP: i64 = 46;
const ITEM_GAP: i64 = 16;
const ITEM_MAX: f64 = 190.0;
const CENTRAL_MAX: f64 = 320.0;
const BRANCH_MAX: f64 = 200.0;
const CENTRAL_SIZE: i64 = 26;
const BRANCH_SIZE: i64 = 20;
const ITEM_SIZE: i64 = 15;
const RADIUS: f32 = 10.0;
const BORDER: f32 = 2.0;
const TRUNK: f32 = 3.0;
const TWIG: f32 = 2.0;

pub struct Rendered {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

fn block(font: &Font, lines: &[String], pad: i64) -> (i64, i64) {
    let width = lines.iter().map(|line| font.length(line)).fold(0.0, f64::max);
    (
        width as i64 + 2 * pad,
        font.line_height() * lines.len() as i64 + 2 * pad,
    )
}

fn item_text(item: &Value) -> String {
    let Value::Object(map) = item else {
        return py_str(item);
    };
    let field = |key: &str| py_strip(&map.get(key).map(py_str).unwrap_or_default()).to_string();
    let (label, text) = (field("label"), field("text"));
    let joined = format!("{label}: {text}");
    let joined = py_strip(joined.trim_matches([':', ' '])).to_string();
    [joined, label, text]
        .into_iter()
        .find(|candidate| !candidate.is_empty())
        .unwrap_or_default()
}

fn first_truthy<'v>(map: &'v Map<String, Value>, keys: &[&str]) -> Option<&'v Value> {
    keys.iter().filter_map(|key| map.get(*key)).find(|value| truthy(value))
}

fn iterate(value: Option<&Value>) -> Result<Vec<Value>, String> {
    value.map_or(Ok(Vec::new()), compat::py_items)
}

struct Item {
    lines: Vec<String>,
    width: i64,
    height: i64,
}

struct Column {
    color: Rgb,
    lines: Vec<String>,
    width: i64,
    height: i64,
    items: Vec<Item>,
    col_width: i64,
}

struct Canvas<'f> {
    pixmap: Pixmap,
    fonts: [&'f Font<'f>; 3],
}

impl Canvas<'_> {
    fn line(&mut self, from: (f64, f64), to: (f64, f64), rgb: Rgb, width: f32) {
        let mut builder = PathBuilder::new();
        builder.move_to(from.0 as f32 + 0.5, from.1 as f32 + 0.5);
        builder.line_to(to.0 as f32 + 0.5, to.1 as f32 + 0.5);
        if let Some(path) = builder.finish() {
            let stroke = Stroke {
                width,
                line_cap: LineCap::Butt,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&path, &paint(rgb, false), &stroke, Transform::identity(), None);
        }
    }

    fn draw_box(
        &mut self,
        frame: (f64, f64, f64, f64),
        border: Rgb,
        fill: Rgb,
        lines: &[String],
        size: usize,
        pad: i64,
    ) {
        let (x0, y0, x1, y1) = frame;
        let [left, top, right, bottom] = [x0, y0, x1, y1].map(|value| value.round_ties_even() as f32);
        if let Some(outer) = rounded(left, top, right + 1.0, bottom + 1.0, RADIUS) {
            self.pixmap.fill_path(
                &outer,
                &paint(border, false),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        if let Some(inner) = rounded(
            left + BORDER,
            top + BORDER,
            right + 1.0 - BORDER,
            bottom + 1.0 - BORDER,
            RADIUS - BORDER,
        ) {
            self.pixmap.fill_path(
                &inner,
                &paint(fill, false),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        let font = self.fonts[size];
        let line_height = font.line_height() as f64;
        let mut ty = y0 + pad as f64;
        for line in lines {
            let width = font.length(line);
            write_text(&mut self.pixmap, font, (x0 + (x1 - x0 - width) / 2.0, ty), line, INK);
            ty += line_height;
        }
    }
}

pub fn render_concept_map(spec: &Map<String, Value>) -> Result<Rendered, String> {
    let central_text = first_truthy(spec, &["central", "title"])
        .map(py_str)
        .unwrap_or_default();
    let branches = iterate(first_truthy(spec, &["branches"]))?;
    let data = font_data(false)?;
    let (central, branch, item) = (
        Font::new(data, CENTRAL_SIZE)?,
        Font::new(data, BRANCH_SIZE)?,
        Font::new(data, ITEM_SIZE)?,
    );

    let c_lines = wrap(&central, &central_text, CENTRAL_MAX);
    let (c_w, c_h) = block(&central, &c_lines, PAD + 4);

    let mut cols = Vec::new();
    for (index, raw) in branches.iter().enumerate() {
        let entry = compat::as_dict(raw)?;
        let rgb = match first_truthy(entry, &["color"]) {
            Some(Value::String(text)) => hex_to_rgb(text)?,
            Some(other) => return Err(compat::no_attribute(other, "lstrip")),
            None => hex_to_rgb(PALETTE[index % PALETTE.len()])?,
        };
        let label = first_truthy(entry, &["label", "title"]).map(py_str).unwrap_or_default();
        let lines = wrap(&branch, &label, BRANCH_MAX);
        let (width, height) = block(&branch, &lines, PAD);
        let items: Vec<Item> = iterate(first_truthy(entry, &["items"]))?
            .iter()
            .map(|raw| {
                let lines = wrap(&item, &item_text(raw), ITEM_MAX);
                let (width, height) = block(&item, &lines, PAD);
                Item { lines, width, height }
            })
            .collect();
        let col_width = items.iter().map(|it| it.width).fold(width, i64::max);
        cols.push(Column {
            color: rgb,
            lines,
            width,
            height,
            items,
            col_width,
        });
    }

    let total_cols = cols.iter().map(|col| col.col_width).sum::<i64>() + COL_GAP * (cols.len() as i64 - 1).max(0);
    let width = total_cols.max(c_w) + 2 * MARGIN;
    let branch_y = MARGIN + c_h + V_GAP;
    let branch_h = cols.iter().map(|col| col.height).max().unwrap_or(0);
    let items_h = cols
        .iter()
        .map(|col| col.items.iter().map(|it| it.height + ITEM_GAP).sum::<i64>())
        .max()
        .unwrap_or(0);
    let height = branch_y + branch_h + V_GAP + items_h + MARGIN;

    let (pixel_width, pixel_height) = (
        u32::try_from(width).map_err(|error| error.to_string())?,
        u32::try_from(height).map_err(|error| error.to_string())?,
    );
    let mut pixmap =
        Pixmap::new(pixel_width, pixel_height).ok_or_else(|| format!("cannot draw a {width}x{height} image"))?;
    pixmap.fill(color(BACKGROUND));
    let mut canvas = Canvas {
        pixmap,
        fonts: [&central, &branch, &item],
    };

    let (width, margin) = (width as f64, MARGIN as f64);
    let cx = width / 2.0;
    let c_x0 = cx - c_w as f64 / 2.0;
    canvas.draw_box(
        (c_x0, margin, c_x0 + c_w as f64, margin + c_h as f64),
        CENTRAL,
        tint(CENTRAL, 0.9),
        &c_lines,
        0,
        PAD + 4,
    );

    let branch_y = branch_y as f64;
    let mut x = margin + (width - 2.0 * margin - total_cols as f64) / 2.0;
    for col in &cols {
        let col_cx = x + col.col_width as f64 / 2.0;
        let b_x0 = col_cx - col.width as f64 / 2.0;
        canvas.line((cx, margin + c_h as f64), (col_cx, branch_y), col.color, TRUNK);
        canvas.draw_box(
            (b_x0, branch_y, b_x0 + col.width as f64, branch_y + col.height as f64),
            col.color,
            tint(col.color, 0.85),
            &col.lines,
            1,
            PAD,
        );
        let mut previous = (col_cx, branch_y + col.height as f64);
        let mut iy = branch_y + col.height as f64 + V_GAP as f64;
        for it in &col.items {
            let i_x0 = col_cx - it.width as f64 / 2.0;
            canvas.line(previous, (col_cx, iy), col.color, TWIG);
            canvas.draw_box(
                (i_x0, iy, i_x0 + it.width as f64, iy + it.height as f64),
                col.color,
                tint(col.color, 0.92),
                &it.lines,
                2,
                PAD,
            );
            previous = (col_cx, iy + it.height as f64);
            iy += (it.height + ITEM_GAP) as f64;
        }
        x += (col.col_width + COL_GAP) as f64;
    }

    Ok(Rendered {
        png: encode(&canvas.pixmap)?,
        width: pixel_width,
        height: pixel_height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_read_like_the_python_version() {
        let item: Value = serde_json::json!({"label": "Term", "text": ""});
        assert_eq!(item_text(&item), "Term");
        assert_eq!(item_text(&serde_json::json!({"label": "", "text": "only"})), "only");
        assert_eq!(item_text(&serde_json::json!(2.5)), "2.5");
    }
}
