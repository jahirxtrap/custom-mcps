use std::cell::RefCell;
use std::collections::HashMap;

use compat::{py_str, py_strip, truthy};
use serde_json::{Map, Value, json};

use crate::draw::{Font, Rgb, contrast, font_data, hex, hex_to_rgb, mix, tint};
use crate::maps::PALETTE;
use crate::organizer_kinds::{KINDS, draw_kind};

const POINTS: f64 = 72.0;
const LEADING: f64 = 1.2;
const PROBE: i64 = 200;
const SAFETY: f64 = 1.05;
const BULLET: f64 = 1.05;
const INK: Rgb = (33, 37, 41);
const GRAY: Rgb = (120, 126, 134);
const WHITE: Rgb = (255, 255, 255);
const READABLE: f64 = 4.5;
const READABLE_LARGE: f64 = 3.6;
const VISIBLE: f64 = 3.0;
const TOO_LIGHT: f64 = 2.3;
const STEP: f64 = 0.5;
const NOTE_MAX: f64 = 18.0;
const NOTE_MIN: f64 = 11.0;
const NOTE_GAP: f64 = 0.16;
const MOST: usize = 12;
const STYLES: [&str; 3] = ["solid", "soft", "outline"];
const CENTERED: [&str; 7] = ["map", "radial", "tree", "bracket", "fishbone", "cause_effect", "temple"];

pub const HEAD: (f64, f64) = (24.0, 11.0);
pub const BODY: (f64, f64) = (22.0, 10.5);
pub const PAD: f64 = 0.13;
pub const MIDDLE: (Align, Anchor) = (Align::Center, Anchor::Middle);
pub const LEFT: (Align, Anchor) = (Align::Left, Anchor::Middle);
pub const TOP_LEFT: (Align, Anchor) = (Align::Left, Anchor::Top);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn around(center: (f64, f64), w: f64, h: f64) -> Self {
        Self::new(center.0 - w / 2.0, center.1 - h / 2.0, w, h)
    }

    pub fn inset(&self, dx: f64, dy: f64) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w - 2.0 * dx, self.h - 2.0 * dy)
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
}

#[derive(Clone, Debug)]
pub struct Para {
    pub text: String,
    pub bold: bool,
    pub bullet: bool,
    pub color: Option<Rgb>,
}

impl Para {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.to_string(),
            bold: false,
            bullet: false,
            color: None,
        }
    }

    pub fn bold(text: &str) -> Self {
        Self {
            bold: true,
            ..Self::plain(text)
        }
    }

    pub fn colored(self, color: Rgb) -> Self {
        Self {
            color: Some(color),
            ..self
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Anchor {
    Top,
    Middle,
}

#[derive(Clone)]
pub struct Text {
    pub frame: Area,
    pub paras: Vec<Para>,
    pub size: f64,
    pub color: Rgb,
    pub align: Align,
    pub anchor: Anchor,
}

#[derive(Clone)]
pub enum Form {
    Rect,
    Round(f64),
    Ellipse,
    Polygon(Vec<(f64, f64)>),
    Line(Vec<(f64, f64)>),
    Nothing,
}

#[derive(Clone, Copy, Default)]
pub struct Ink {
    pub fill: Option<Rgb>,
    pub alpha: f64,
    pub stroke: Option<Rgb>,
    pub weight: f64,
    pub arrow: bool,
}

impl Ink {
    pub fn filled(fill: Rgb) -> Self {
        Self {
            fill: Some(fill),
            alpha: 1.0,
            ..Self::default()
        }
    }

    pub fn line(stroke: Rgb, weight: f64) -> Self {
        Self {
            stroke: Some(stroke),
            weight,
            ..Self::default()
        }
    }

    pub fn edged(self, stroke: Rgb, weight: f64) -> Self {
        Self {
            stroke: Some(stroke),
            weight,
            ..self
        }
    }
}

#[derive(Clone)]
pub struct Piece {
    pub form: Form,
    pub at: Area,
    pub ink: Ink,
    pub text: Option<Text>,
    pub group: Option<usize>,
}

pub struct Tone {
    pub ink: Ink,
    pub text: Rgb,
}

struct Look {
    palette: Vec<Rgb>,
    style: usize,
    offset: usize,
    ground: Rgb,
    scale: f64,
}

pub struct Entry {
    pub label: String,
    pub body: Vec<Para>,
    pub color: Option<Rgb>,
}

pub struct Spec {
    pub kind: String,
    pub center: String,
    pub base: String,
    pub items: Vec<Entry>,
    pub common: Vec<Para>,
    pub inputs: Vec<Entry>,
    pub outputs: Vec<Entry>,
    pub axes: (String, String),
    pub numbers: bool,
    pub tilt: String,
    note: String,
}

struct Measure {
    fonts: [Font<'static>; 2],
    words: RefCell<HashMap<(String, bool), f64>>,
}

impl Measure {
    fn new() -> Result<Self, String> {
        Ok(Self {
            fonts: [
                Font::new(font_data(false)?, PROBE)?,
                Font::new(font_data(true)?, PROBE)?,
            ],
            words: RefCell::default(),
        })
    }

    fn em(&self, word: &str, bold: bool) -> f64 {
        let key = (word.to_string(), bold);
        if let Some(known) = self.words.borrow().get(&key) {
            return *known;
        }
        let width = self.fonts[usize::from(bold)].length(word) / PROBE as f64 * SAFETY;
        self.words.borrow_mut().insert(key, width);
        width
    }
}

pub struct Board {
    pub pieces: Vec<Piece>,
    pub warnings: Vec<String>,
    measure: Measure,
    look: Look,
    group: Option<usize>,
    groups: usize,
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split([' ', '\t', '\r', '\n']).filter(|word| !word.is_empty())
}

pub fn wrapped(para: &Para, width: f64, size: f64, em: &dyn Fn(&str, bool) -> f64) -> Vec<String> {
    let scale = size / POINTS;
    let room = width - if para.bullet { BULLET * scale } else { 0.0 };
    let space = em(" ", para.bold) * scale;
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0.0;
    for word in words(&para.text) {
        let wide = em(word, para.bold) * scale;
        match lines.last_mut() {
            Some(line) if used + space + wide <= room => {
                line.push(' ');
                line.push_str(word);
                used += space + wide;
            }
            _ => {
                lines.push(word.to_string());
                used = wide;
            }
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

pub fn line_height(size: f64) -> f64 {
    size * LEADING / POINTS
}

pub fn gap_after(size: f64) -> f64 {
    size * 0.3 / POINTS
}

pub fn bullet_room(size: f64) -> f64 {
    BULLET * size / POINTS
}

impl Board {
    fn new(look: Look) -> Result<Self, String> {
        Ok(Self {
            pieces: Vec::new(),
            warnings: Vec::new(),
            measure: Measure::new()?,
            look,
            group: None,
            groups: 0,
        })
    }

    pub fn grouped(&mut self, draw: impl FnOnce(&mut Self)) {
        let outer = self.group;
        if outer.is_none() {
            self.groups += 1;
            self.group = Some(self.groups);
        }
        draw(self);
        self.group = outer;
    }

    pub fn height(&self, paras: &[Para], width: f64, size: f64) -> f64 {
        if paras.is_empty() {
            return 0.0;
        }
        let em = |word: &str, bold: bool| self.measure.em(word, bold);
        let lines: usize = paras.iter().map(|para| wrapped(para, width, size, &em).len()).sum();
        lines as f64 * line_height(size) + (paras.len() - 1) as f64 * gap_after(size)
    }

    pub fn width(&self, text: &str, bold: bool, size: f64) -> f64 {
        let space = self.measure.em(" ", bold);
        let total: f64 = words(text).map(|word| self.measure.em(word, bold) + space).sum();
        (total - space).max(0.0) * size / POINTS
    }

    pub fn words_fit(&self, paras: &[Para], width: f64, size: f64) -> bool {
        paras.iter().all(|para| {
            let room = width - if para.bullet { bullet_room(size) } else { 0.0 };
            words(&para.text).all(|word| self.measure.em(word, para.bold) * size / POINTS <= room)
        })
    }

    pub fn largest(&self, sizes: (f64, f64)) -> f64 {
        let steps = (sizes.0 * self.look.scale / STEP).round();
        (steps * STEP).max(sizes.1)
    }

    pub fn under(&self, head: f64) -> (f64, f64) {
        (BODY.0.min(head / self.look.scale), BODY.1)
    }

    pub fn fit(&mut self, groups: &[&[Para]], room: (f64, f64), sizes: (f64, f64), what: &str) -> f64 {
        let (width, height) = room;
        let mut size = self.largest(sizes);
        while size > sizes.1 {
            let fits = groups
                .iter()
                .all(|paras| self.height(paras, width, size) <= height && self.words_fit(paras, width, size));
            if fits {
                return size;
            }
            size -= STEP;
        }
        let worst = groups
            .iter()
            .filter(|paras| {
                self.height(paras, width, sizes.1) > height + 0.02 || !self.words_fit(paras, width, sizes.1)
            })
            .filter_map(|paras| paras.first())
            .map(|para| compat::clip(&para.text, 40))
            .next();
        if let Some(text) = worst {
            self.warnings.push(format!(
                "{what} '{text}' does not fit even at {} pt: shorten it, use fewer items or split the slide",
                sizes.1
            ));
        }
        sizes.1
    }

    pub fn tallest(&self, groups: &[&[Para]], width: f64, size: f64) -> f64 {
        groups
            .iter()
            .map(|paras| self.height(paras, width, size))
            .fold(0.0, f64::max)
    }

    pub fn base(&self, k: usize, own: Option<Rgb>) -> Rgb {
        own.unwrap_or(self.look.palette[(k + self.look.offset) % self.look.palette.len()])
    }

    fn shade(color: Rgb, on: Rgb, least: f64) -> Rgb {
        let end = if contrast(WHITE, on) > contrast(INK, on) {
            WHITE
        } else {
            INK
        };
        (0..=20)
            .map(|step| mix(color, end, f64::from(step) / 20.0))
            .find(|shade| contrast(*shade, on) >= least)
            .unwrap_or(end)
    }

    pub fn ground(&self) -> Rgb {
        self.look.ground
    }

    pub fn plain(&self) -> Rgb {
        if contrast(INK, self.look.ground) >= READABLE {
            INK
        } else {
            WHITE
        }
    }

    fn first(&self) -> Rgb {
        self.look.palette[self.look.offset % self.look.palette.len()]
    }

    pub fn strong(&self) -> Rgb {
        self.deep(mix(self.first(), INK, 0.62), self.look.ground)
    }

    pub fn deep(&self, color: Rgb, on: Rgb) -> Rgb {
        Self::shade(color, on, READABLE)
    }

    fn solid(color: Rgb) -> Tone {
        let light = contrast(WHITE, color) < TOO_LIGHT;
        Tone {
            ink: Ink::filled(if light {
                color
            } else {
                Self::shade(color, WHITE, READABLE_LARGE)
            }),
            text: if light { INK } else { WHITE },
        }
    }

    pub fn head(&self, color: Rgb) -> Tone {
        match self.look.style {
            0 => Self::solid(color),
            1 => {
                let fill = tint(color, 0.76);
                Tone {
                    ink: Ink::filled(fill),
                    text: self.deep(color, fill),
                }
            }
            _ => Tone {
                ink: Ink::filled(WHITE).edged(color, 2.25),
                text: self.deep(color, WHITE),
            },
        }
    }

    pub fn body(&self, color: Rgb) -> Tone {
        let ink = match self.look.style {
            0 => Ink::filled(tint(color, 0.9)).edged(tint(color, 0.62), 1.0),
            1 => Ink::filled(tint(color, 0.93)),
            _ => Ink::filled(WHITE).edged(tint(color, 0.45), 1.0),
        };
        Tone { ink, text: INK }
    }

    pub fn core(&self) -> Tone {
        let color = self.first();
        match self.look.style {
            0 => Self::solid(self.strong()),
            1 => Self::solid(self.deep(mix(color, INK, 0.35), self.look.ground)),
            _ => Tone {
                ink: Ink::filled(WHITE).edged(mix(color, INK, 0.62), 3.0),
                text: self.deep(color, WHITE),
            },
        }
    }

    pub fn wire(&self) -> Rgb {
        Self::shade(mix(self.first(), GRAY, 0.8), self.look.ground, VISIBLE)
    }

    pub fn piece(&mut self, form: Form, at: Area, ink: Ink, text: Option<Text>) {
        self.pieces.push(Piece {
            form,
            at,
            ink,
            text,
            group: self.group,
        });
    }

    pub fn line(&mut self, points: &[(f64, f64)], color: Rgb, weight: f64, arrow: bool) {
        let ink = Ink {
            arrow,
            ..Ink::line(color, weight)
        };
        let left = points.iter().map(|point| point.0).fold(f64::MAX, f64::min);
        let top = points.iter().map(|point| point.1).fold(f64::MAX, f64::min);
        let right = points.iter().map(|point| point.0).fold(f64::MIN, f64::max);
        let bottom = points.iter().map(|point| point.1).fold(f64::MIN, f64::max);
        let at = Area::new(left, top, right - left, bottom - top);
        self.piece(Form::Line(points.to_vec()), at, ink, None);
    }

    pub fn polygon(&mut self, points: &[(f64, f64)], ink: Ink) {
        let left = points.iter().map(|point| point.0).fold(f64::MAX, f64::min);
        let top = points.iter().map(|point| point.1).fold(f64::MAX, f64::min);
        let right = points.iter().map(|point| point.0).fold(f64::MIN, f64::max);
        let bottom = points.iter().map(|point| point.1).fold(f64::MIN, f64::max);
        let at = Area::new(left, top, right - left, bottom - top);
        self.piece(Form::Polygon(points.to_vec()), at, ink, None);
    }

    pub fn write(&mut self, frame: Area, paras: Vec<Para>, size: f64, color: Rgb, set: (Align, Anchor)) {
        let (align, anchor) = set;
        let text = Text {
            frame,
            paras,
            size,
            color,
            align,
            anchor,
        };
        self.piece(Form::Nothing, frame, Ink::default(), Some(text));
    }

    pub fn cell(&mut self, form: Form, at: Area, tone: &Tone, paras: Vec<Para>, size: f64, set: (Align, Anchor)) {
        let (align, anchor) = set;
        let frame = match anchor {
            Anchor::Top => Area::new(at.x + PAD, at.y + 0.1, at.w - 2.0 * PAD, at.h - 0.14),
            Anchor::Middle => at.inset(PAD, 0.05),
        };
        let text = Text {
            frame,
            paras,
            size,
            color: tone.text,
            align,
            anchor,
        };
        self.piece(form, at, tone.ink, Some(text));
    }

    pub fn number(&mut self, center: (f64, f64), diameter: f64, number: usize, fill: Rgb) {
        let tone = Self::solid(fill);
        let size = (diameter * 32.0).min(16.0);
        let at = Area::around(center, diameter, diameter);
        self.piece(Form::Ellipse, at, tone.ink, None);
        self.write(at, vec![Para::bold(&number.to_string())], size, tone.text, MIDDLE);
    }
}

fn text_of(map: &Map<String, Value>, keys: &[&str]) -> String {
    keys.iter()
        .filter_map(|key| map.get(*key))
        .find(|value| truthy(value) && !value.is_array() && !value.is_object())
        .map(|value| py_strip(&py_str(value)).to_string())
        .unwrap_or_default()
}

fn paragraphs(value: Option<&Value>) -> Vec<Para> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                let text = match item {
                    Value::Object(map) => {
                        let parts = [text_of(map, &["label", "title"]), text_of(map, &["text"])];
                        parts
                            .iter()
                            .filter(|part| !part.is_empty())
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(": ")
                    }
                    other => py_strip(&py_str(other)).to_string(),
                };
                Para {
                    bullet: true,
                    ..Para::plain(&text)
                }
            })
            .filter(|para| !para.text.is_empty())
            .collect(),
        Some(value) if truthy(value) => vec![Para::plain(py_strip(&py_str(value)))],
        _ => Vec::new(),
    }
}

fn entries(value: Option<&Value>, name: &str) -> Result<Vec<Entry>, String> {
    let Some(value) = value.filter(|value| truthy(value)) else {
        return Ok(Vec::new());
    };
    let items = value.as_array().ok_or_else(|| format!("organizer.{name} is a list"))?;
    items
        .iter()
        .map(|item| {
            let Value::Object(map) = item else {
                return Ok(Entry {
                    label: py_strip(&py_str(item)).to_string(),
                    body: Vec::new(),
                    color: None,
                });
            };
            let mut body = paragraphs(map.get("text"));
            body.extend(paragraphs(map.get("items")));
            let color = match map.get("color") {
                Some(Value::String(color)) => Some(hex_to_rgb(color)?),
                _ => None,
            };
            Ok(Entry {
                label: text_of(map, &["label", "title", "date"]),
                body,
                color,
            })
        })
        .collect()
}

impl Spec {
    fn read(map: &Map<String, Value>) -> Result<Self, String> {
        let kind = text_of(map, &["kind"]).to_lowercase().replace([' ', '-'], "_");
        let known: Vec<&str> = KINDS.iter().map(|(name, ..)| *name).collect();
        let Some((_, least, most, _)) = KINDS.iter().find(|(name, ..)| *name == kind) else {
            return Err(format!("organizer.kind is one of: {}", known.join(", ")));
        };
        let axes = map.get("axes").and_then(Value::as_object);
        let axis = |key: &str| axes.map(|axes| text_of(axes, &[key])).unwrap_or_default();
        let spec = Self {
            center: text_of(map, &["center", "title"]),
            base: text_of(map, &["base"]),
            items: entries(map.get("items"), "items")?,
            common: paragraphs(map.get("common")),
            inputs: entries(map.get("inputs"), "inputs")?,
            outputs: entries(map.get("outputs"), "outputs")?,
            axes: (axis("x"), axis("y")),
            numbers: map.get("numbers").map_or(kind != "cards", truthy),
            tilt: text_of(map, &["tilt"]),
            note: text_of(map, &["note"]),
            kind,
        };
        let count = if spec.kind == "cause_effect" {
            spec.inputs.len().max(spec.outputs.len())
        } else {
            spec.items.len()
        };
        if count < *least || count > (*most).min(MOST) {
            return Err(format!(
                "a {} takes {} items, not {count}",
                spec.kind,
                if least == most {
                    least.to_string()
                } else {
                    format!("{least} to {most}")
                }
            ));
        }
        if spec.center.is_empty() && CENTERED.contains(&spec.kind.as_str()) {
            return Err(format!("a {} needs 'center', the idea its items hang from", spec.kind));
        }
        Ok(spec)
    }
}

fn look_of(map: &Map<String, Value>, deck: &Map<String, Value>) -> Result<Look, String> {
    let find = |key: &str| map.get(key).or_else(|| deck.get(key));
    let palette = match find("palette") {
        Some(Value::Array(colors)) if !colors.is_empty() => colors
            .iter()
            .map(|color| hex_to_rgb(&py_str(color)))
            .collect::<Result<_, _>>()?,
        _ => PALETTE
            .iter()
            .map(|color| hex_to_rgb(color))
            .collect::<Result<Vec<Rgb>, _>>()?,
    };
    let style = match find("style").map(py_str) {
        Some(style) if !style.is_empty() => STYLES
            .iter()
            .position(|known| *known == style)
            .ok_or_else(|| format!("organizer.style is one of: {}", STYLES.join(", ")))?,
        _ => 0,
    };
    let offset = find("start_color").and_then(Value::as_u64).unwrap_or(0) as usize;
    let ground = find("background").filter(|color| truthy(color));
    Ok(Look {
        palette,
        style,
        offset,
        ground: ground.map_or(Ok(WHITE), |color| hex_to_rgb(&py_str(color)))?,
        scale: find("text_scale").and_then(Value::as_f64).unwrap_or(1.0),
    })
}

fn note(board: &mut Board, text: &str, area: Area) -> Area {
    let paras = vec![Para::plain(text)];
    let room = area.w - 0.5;
    let size = board.fit(&[&paras], (room, area.h * 0.22), (NOTE_MAX, NOTE_MIN), "the note");
    let height = board.height(&paras, room, size) + 0.22;
    let color = board.base(0, None);
    let at = Area::new(area.x, area.bottom() - height, area.w, height);
    board.grouped(|board| {
        board.piece(Form::Rect, at, Ink::filled(tint(color, 0.9)), None);
        board.piece(Form::Rect, Area::new(at.x, at.y, 0.08, at.h), Ink::filled(color), None);
        let frame = Area::new(at.x + 0.24, at.y, at.w - 0.36, at.h);
        board.write(frame, paras, size, INK, LEFT);
    });
    Area::new(area.x, area.y, area.w, area.h - height - NOTE_GAP)
}

pub fn lay_out(spec: &Map<String, Value>, deck: &Map<String, Value>, area: Area) -> Result<Board, String> {
    let read = Spec::read(spec)?;
    let mut board = Board::new(look_of(spec, deck)?)?;
    let mut free = area;
    if !read.note.is_empty() {
        free = note(&mut board, &read.note, free);
    }
    if free.w < 2.0 || free.h < 1.2 {
        return Err("the place for the organizer is too small: use a layout with a title only".into());
    }
    draw_kind(&mut board, &read, free);
    Ok(board)
}

fn round(value: f64) -> f64 {
    compat::round_to(value, 4)
}

fn place(area: &Area) -> Value {
    json!([round(area.x), round(area.y), round(area.w), round(area.h)])
}

fn points(list: &[(f64, f64)]) -> Value {
    list.iter().map(|(x, y)| json!([round(*x), round(*y)])).collect()
}

impl Piece {
    fn json(&self) -> Value {
        let mut out = json!({"at": place(&self.at), "group": self.group});
        let (form, extra) = match &self.form {
            Form::Rect => ("rect", Value::Null),
            Form::Round(radius) => ("round", json!(round(*radius))),
            Form::Ellipse => ("ellipse", Value::Null),
            Form::Polygon(list) => ("polygon", points(list)),
            Form::Line(list) => ("line", points(list)),
            Form::Nothing => ("text", Value::Null),
        };
        out["form"] = json!(form);
        if !extra.is_null() {
            out["shape"] = extra;
        }
        if let Some(fill) = self.ink.fill {
            out["fill"] = json!(hex(fill));
            out["alpha"] = json!(self.ink.alpha);
        }
        if let Some(stroke) = self.ink.stroke {
            out["stroke"] = json!(hex(stroke));
            out["weight"] = json!(self.ink.weight);
            out["arrow"] = json!(self.ink.arrow);
        }
        if let Some(text) = &self.text {
            let paras: Vec<Value> = text
                .paras
                .iter()
                .map(|para| {
                    json!({"text": para.text, "bold": para.bold, "bullet": para.bullet, "color": para.color.map(hex)})
                })
                .collect();
            out["text"] = json!({
                "frame": place(&text.frame),
                "paras": paras,
                "size": text.size,
                "color": hex(text.color),
                "align": match text.align { Align::Left => "left", Align::Center => "center", Align::Right => "right" },
                "anchor": if text.anchor == Anchor::Top { "top" } else { "middle" },
            });
        }
        out
    }
}

fn laid(entry: &Value, deck: &Map<String, Value>) -> Result<Value, String> {
    let spec = compat::as_dict(&entry["organizer"])?;
    let side = |index: usize| entry["area"][index].as_f64().unwrap_or(0.0);
    let board = lay_out(spec, deck, Area::new(side(0), side(1), side(2), side(3)))?;
    let pieces: Vec<Value> = board.pieces.iter().map(Piece::json).collect();
    Ok(json!({"pieces": pieces, "warnings": board.warnings}))
}

pub fn answer(request: &Value) -> Value {
    let empty = Map::new();
    let deck = request["deck"].as_object().unwrap_or(&empty);
    request["organizers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| laid(entry, deck).unwrap_or_else(|error| json!({"error": error})))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(kind: &str, least: usize, most: usize, long: bool) -> Map<String, Value> {
        let text = if long {
            "Training loads rise step by step so the body adapts, recovers and improves without injuries"
        } else {
            "A short idea"
        };
        let items: Vec<Value> = (0..most.min(if long { 6.max(least) } else { most }))
            .map(|index| json!({"label": format!("Phase {}", index + 1), "text": text}))
            .collect();
        json!({
            "kind": kind, "center": "Training principles", "base": "Health", "items": items,
            "inputs": [{"label": "Load", "text": text}, "Rest"], "outputs": ["Adaptation", {"label": "Form", "items": [text]}],
            "common": ["Shared idea"], "axes": {"x": "Effort", "y": "Impact"}, "note": "One sentence that closes the slide."
        })
        .as_object()
        .cloned()
        .expect("object")
    }

    #[test]
    fn every_kind_stays_inside_its_place_and_its_text_fits() {
        let area = Area::new(0.92, 1.9, 11.5, 4.9);
        for (kind, least, most, _) in KINDS {
            for long in [false, true] {
                let board = lay_out(&sample(kind, *least, *most, long), &Map::new(), area).expect(kind);
                assert!(!board.pieces.is_empty(), "{kind}");
                for piece in &board.pieces {
                    let inside = piece.at.x >= area.x - 0.02
                        && piece.at.y >= area.y - 0.02
                        && piece.at.right() <= area.right() + 0.02
                        && piece.at.bottom() <= area.bottom() + 0.02;
                    assert!(inside, "{kind} long={long}: {:?} leaves {area:?}", piece.at);
                    if let Some(text) = &piece.text {
                        let needed = board.height(&text.paras, text.frame.w, text.size);
                        let warned = !board.warnings.is_empty();
                        assert!(
                            needed <= text.frame.h + 0.06 || warned,
                            "{kind} long={long}: '{}' needs {needed:.2} of {:.2}",
                            text.paras[0].text,
                            text.frame.h
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn text_without_a_box_reads_on_a_dark_slide() {
        let deck = json!({"background": "14213D"});
        let ground = hex_to_rgb("14213D").expect("color");
        for kind in ["pyramid", "fishbone", "target", "venn", "figures"] {
            let (_, least, most, _) = KINDS.iter().find(|(name, ..)| *name == kind).expect(kind);
            let spec = sample(kind, *least, *most, false);
            let place = Area::new(0.9, 1.9, 11.5, 4.9);
            let board = lay_out(&spec, deck.as_object().expect("object"), place).expect(kind);
            let boxed: Vec<Area> = board
                .pieces
                .iter()
                .filter(|piece| piece.ink.fill.is_some() && piece.ink.alpha == 1.0)
                .map(|piece| piece.at)
                .collect();
            let free = board
                .pieces
                .iter()
                .filter_map(|piece| piece.text.as_ref())
                .filter(|text| {
                    let (x, y) = text.frame.center();
                    !boxed
                        .iter()
                        .any(|at| at.x <= x && x <= at.right() && at.y <= y && y <= at.bottom())
                });
            for text in free {
                for para in &text.paras {
                    let ink = para.color.unwrap_or(text.color);
                    assert!(contrast(ink, ground) >= READABLE, "{kind}: {}", para.text);
                }
            }
        }
    }

    #[test]
    fn wrong_specs_say_what_is_expected() {
        let area = Area::new(0.0, 0.0, 10.0, 5.0);
        let read = |value: Value| {
            lay_out(value.as_object().expect("object"), &Map::new(), area)
                .err()
                .unwrap_or_default()
        };
        assert!(read(json!({"kind": "spiral", "items": ["a", "b"]})).contains("fishbone"));
        assert!(read(json!({"kind": "versus", "items": ["a"]})).contains("takes 2 items"));
        assert!(read(json!({"kind": "cards", "items": ["a", "b"], "style": "neon"})).contains("solid"));
        assert!(read(json!({"kind": "map", "items": ["a", "b"]})).contains("needs 'center'"));
    }

    #[test]
    fn text_that_cannot_fit_is_reported() {
        let wall = "word ".repeat(400);
        let spec = json!({"kind": "cards", "items": [{"label": "A", "text": wall}, {"label": "B", "text": wall}]});
        let board = lay_out(
            spec.as_object().expect("object"),
            &Map::new(),
            Area::new(0.0, 0.0, 6.0, 3.0),
        )
        .expect("lays out");
        assert!(board.warnings[0].contains("does not fit"));
    }
}
