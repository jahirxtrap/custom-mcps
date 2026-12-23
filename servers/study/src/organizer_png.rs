use std::collections::HashMap;

use compat::{py_float, truthy};
use serde_json::{Map, Value};
use tiny_skia::{FillRule, LineCap, LineJoin, PathBuilder, Pixmap, Rect, Stroke, Transform};

use crate::draw::{Font, Rgb, color, encode, font_data, paint, rounded, write_text};
use crate::maps::Rendered;
use crate::organizer::{
    Align, Anchor, Area, Board, Form, Piece, Text, bullet_room, gap_after, lay_out, line_height, wrapped,
};

const SCALE: f64 = 144.0;
const POINT: f64 = SCALE / 72.0;
const SIZE: (f64, f64) = (11.0, 6.2);
const LIMITS: (f64, f64) = (4.0, 20.0);
const MARGIN: f64 = 0.15;
const ARROW: f64 = 5.0;
const SAFETY: f64 = 1.05;

struct Fonts {
    data: [&'static [u8]; 2],
    known: HashMap<(i64, bool), Font<'static>>,
}

impl Fonts {
    fn load(&mut self, size: f64, bold: bool) -> Result<(i64, bool), String> {
        let key = ((size * POINT).round() as i64, bold);
        if !self.known.contains_key(&key) {
            self.known.insert(key, Font::new(self.data[usize::from(bold)], key.0)?);
        }
        Ok(key)
    }
}

fn px(value: f64) -> f32 {
    (value * SCALE) as f32
}

fn outline(piece: &Piece) -> Option<tiny_skia::Path> {
    let at = &piece.at;
    let (left, top, right, bottom) = (px(at.x), px(at.y), px(at.right()), px(at.bottom()));
    match &piece.form {
        Form::Rect => Rect::from_ltrb(left, top, right, bottom).map(PathBuilder::from_rect),
        Form::Round(radius) => rounded(left, top, right, bottom, px(*radius)),
        Form::Ellipse => Rect::from_ltrb(left, top, right, bottom).and_then(PathBuilder::from_oval),
        Form::Polygon(points) | Form::Line(points) => {
            let mut builder = PathBuilder::new();
            for (index, (x, y)) in points.iter().enumerate() {
                if index == 0 {
                    builder.move_to(px(*x), px(*y));
                } else {
                    builder.line_to(px(*x), px(*y));
                }
            }
            if matches!(piece.form, Form::Polygon(_)) {
                builder.close();
            }
            builder.finish()
        }
        Form::Nothing => None,
    }
}

fn arrow_head(pixmap: &mut Pixmap, points: &[(f64, f64)], rgb: Rgb, weight: f64) {
    let [.., from, to] = points else { return };
    let far = (to.0 - from.0).hypot(to.1 - from.1);
    if far == 0.0 {
        return;
    }
    let (dx, dy) = ((to.0 - from.0) / far, (to.1 - from.1) / far);
    let size = weight * ARROW / 72.0;
    let base = (to.0 - dx * size, to.1 - dy * size);
    let half = size * 0.55;
    let mut builder = PathBuilder::new();
    builder.move_to(px(to.0), px(to.1));
    builder.line_to(px(base.0 - dy * half), px(base.1 + dx * half));
    builder.line_to(px(base.0 + dy * half), px(base.1 - dx * half));
    builder.close();
    if let Some(path) = builder.finish() {
        pixmap.fill_path(&path, &paint(rgb, true), FillRule::Winding, Transform::identity(), None);
    }
}

fn shape(pixmap: &mut Pixmap, piece: &Piece) {
    let Some(path) = outline(piece) else { return };
    if let Some(fill) = piece.ink.fill {
        let mut ink = paint(fill, true);
        ink.set_color_rgba8(fill.0, fill.1, fill.2, (piece.ink.alpha * 255.0).round() as u8);
        pixmap.fill_path(&path, &ink, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(line) = piece.ink.stroke {
        let stroke = Stroke {
            width: (piece.ink.weight * POINT) as f32,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint(line, true), &stroke, Transform::identity(), None);
        if let (true, Form::Line(points)) = (piece.ink.arrow, &piece.form) {
            arrow_head(pixmap, points, line, piece.ink.weight);
        }
    }
}

fn letters(pixmap: &mut Pixmap, text: &Text, fonts: &mut Fonts) -> Result<(), String> {
    let keys = [fonts.load(text.size, false)?, fonts.load(text.size, true)?];
    let font = |bold: bool| &fonts.known[&keys[usize::from(bold)]];
    let em = |word: &str, bold: bool| font(bold).length(word) / keys[0].0 as f64 * SAFETY;
    let blocks: Vec<Vec<String>> = text
        .paras
        .iter()
        .map(|para| wrapped(para, text.frame.w, text.size, &em))
        .collect();
    let (line, gap) = (line_height(text.size), gap_after(text.size));
    let count: usize = blocks.iter().map(Vec::len).sum();
    let tall = count as f64 * line + blocks.len().saturating_sub(1) as f64 * gap;
    let mut y = match text.anchor {
        Anchor::Top => text.frame.y,
        Anchor::Middle => text.frame.y + (text.frame.h - tall) / 2.0,
    };
    for (para, lines) in text.paras.iter().zip(&blocks) {
        let font = font(para.bold);
        let ink = para.color.unwrap_or(text.color);
        let indent = if para.bullet { bullet_room(text.size) } else { 0.0 };
        for (index, words) in lines.iter().enumerate() {
            let width = font.length(words) / SCALE;
            let x = match text.align {
                Align::Left => text.frame.x + indent,
                Align::Center => text.frame.x + (text.frame.w - width) / 2.0,
                Align::Right => text.frame.right() - width,
            };
            if para.bullet && index == 0 {
                let dot = x - indent * 0.72;
                write_text(pixmap, font, (dot * SCALE, y * SCALE), "\u{2022}", ink);
            }
            write_text(pixmap, font, (x * SCALE, y * SCALE), words, ink);
            y += line;
        }
        y += gap;
    }
    Ok(())
}

fn cropped(board: &mut Board) -> f64 {
    let top = board.pieces.iter().map(|piece| piece.at.y).fold(f64::MAX, f64::min) - MARGIN;
    let bottom = board
        .pieces
        .iter()
        .map(|piece| piece.at.bottom())
        .fold(f64::MIN, f64::max);
    for piece in &mut board.pieces {
        piece.at.y -= top;
        if let Some(text) = &mut piece.text {
            text.frame.y -= top;
        }
        if let Form::Polygon(points) | Form::Line(points) = &mut piece.form {
            points.iter_mut().for_each(|point| point.1 -= top);
        }
    }
    bottom - top + MARGIN
}

fn render(board: &Board, width: f64, height: f64) -> Result<Rendered, String> {
    let size = ((width * SCALE).round() as u32, (height * SCALE).round() as u32);
    let mut pixmap = Pixmap::new(size.0, size.1).ok_or("cannot draw an organizer of that size")?;
    pixmap.fill(color(board.ground()));
    let mut fonts = Fonts {
        data: [font_data(false)?, font_data(true)?],
        known: HashMap::new(),
    };
    for piece in &board.pieces {
        shape(&mut pixmap, piece);
        if let Some(text) = &piece.text {
            letters(&mut pixmap, text, &mut fonts)?;
        }
    }
    Ok(Rendered {
        png: encode(&pixmap)?,
        width: size.0,
        height: size.1,
    })
}

pub fn draw(spec: &Map<String, Value>, deck: &Map<String, Value>) -> Result<(Rendered, Vec<String>), String> {
    let side = |key: &str, usual: f64| match spec.get(key).filter(|value| truthy(value)) {
        Some(value) => py_float(value).map(|size| size.clamp(LIMITS.0, LIMITS.1)),
        None => Ok(usual),
    };
    let width = side("width", SIZE.0)?;
    let height = side("height", width * SIZE.1 / SIZE.0)?;
    let area = Area::new(MARGIN, MARGIN, width - 2.0 * MARGIN, height - 2.0 * MARGIN);
    let mut board = lay_out(spec, deck, area)?;
    let height = if spec.contains_key("height") {
        height
    } else {
        cropped(&mut board)
    };
    let image = render(&board, width, height)?;
    Ok((image, board.warnings))
}
