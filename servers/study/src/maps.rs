use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use compat::{py_str, py_strip, truthy};
use serde_json::{Map, Value};
use skrifa::charmap::Charmap;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, HintingInstance, HintingOptions, OutlineGlyphCollection, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::kern::{Subtable, SubtableKind};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

const PALETTE: &[&str] = &["#2d6cdf", "#e07b39", "#3a9d6b", "#9b5de5", "#c84b6b"];
const INK: Rgb = (33, 37, 41);
const CENTRAL: Rgb = (52, 58, 64);
const BACKGROUND: Rgb = (255, 255, 255);
const FONT_CANDIDATES: &[&str] = &[
    "DejaVuSans.ttf",
    "LiberationSans-Regular.ttf",
    "NotoSans-Regular.ttf",
    "FreeSans.ttf",
    "Arial Unicode.ttf",
    "arial.ttf",
    "Helvetica.ttc",
];
const LINE_PROBE: &str = "Agjpq";
const LINE_GAP: i64 = 6;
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
const KERN_FULL_PPEM: i64 = 25;
const ARC: f32 = 0.552_284_8;
const ONE: i64 = 64;

type Rgb = (u8, u8, u8);

pub struct Rendered {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

fn mul_fix(a: i64, b: i64) -> i64 {
    let product = a.abs() * b.abs();
    let value = (product + 0x8000) >> 16;
    if (a < 0) != (b < 0) { -value } else { value }
}

fn div_fix(a: i64, b: i64) -> i64 {
    ((a << 16) + b / 2) / b
}

fn mul_div(a: i64, b: i64, c: i64) -> i64 {
    let value = (a.abs() * b + c / 2) / c;
    if a < 0 { -value } else { value }
}

fn pix_round(value: i64) -> i64 {
    (value + 32) & -ONE
}

fn pix_ceil(value: i64) -> i64 {
    (value + 63) & -ONE
}

fn walk(folder: &Path, name: &str) -> Option<PathBuf> {
    let listing: Vec<fs::DirEntry> = fs::read_dir(folder).ok()?.filter_map(Result::ok).collect();
    let is_dir = |entry: &fs::DirEntry| entry.file_type().is_ok_and(|kind| kind.is_dir());
    listing
        .iter()
        .find(|entry| !is_dir(entry) && entry.file_name() == name)
        .map(fs::DirEntry::path)
        .or_else(|| {
            listing
                .iter()
                .filter(|entry| is_dir(entry))
                .find_map(|entry| walk(&entry.path(), name))
        })
}

fn font_dirs() -> Vec<PathBuf> {
    let home = env::home_dir().unwrap_or_default();
    if cfg!(windows) {
        return env::var_os("WINDIR")
            .filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(dir).join("fonts"))
            .into_iter()
            .collect();
    }
    if cfg!(target_os = "macos") {
        return vec![
            "/Library/Fonts".into(),
            "/System/Library/Fonts".into(),
            home.join("Library/Fonts"),
        ];
    }
    if cfg!(target_os = "linux") {
        let data_home = env::var("XDG_DATA_HOME").ok().filter(|dir| !dir.is_empty());
        let data_dirs = env::var("XDG_DATA_DIRS").ok().filter(|dirs| !dirs.is_empty());
        let mut dirs = vec![data_home.map_or_else(|| home.join(".local/share"), PathBuf::from)];
        dirs.extend(
            data_dirs
                .as_deref()
                .unwrap_or("/usr/local/share:/usr/share")
                .split(':')
                .map(PathBuf::from),
        );
        return dirs.into_iter().map(|dir| dir.join("fonts")).collect();
    }
    Vec::new()
}

fn readable(path: &Path) -> Option<Vec<u8>> {
    let data = fs::read(path).ok()?;
    FontRef::from_index(&data, 0).ok()?;
    Some(data)
}

fn find_font() -> Option<Vec<u8>> {
    let dirs = font_dirs();
    FONT_CANDIDATES.iter().find_map(|name| {
        let direct = Path::new(name);
        if direct.is_file() {
            return readable(direct);
        }
        dirs.iter()
            .find_map(|dir| walk(dir, name))
            .and_then(|path| readable(&path))
    })
}

fn font_data() -> Result<&'static [u8], String> {
    static FONT: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    FONT.get_or_init(find_font)
        .as_deref()
        .ok_or_else(|| format!("no font found among {}", FONT_CANDIDATES.join(", ")))
}

#[derive(Default)]
struct GlyphPath {
    builder: PathBuilder,
    low: Option<f32>,
    high: Option<f32>,
}

impl GlyphPath {
    fn track(&mut self, ys: &[f32]) {
        for y in ys {
            self.low = Some(self.low.map_or(*y, |low| low.min(*y)));
            self.high = Some(self.high.map_or(*y, |high| high.max(*y)));
        }
    }
}

impl OutlinePen for GlyphPath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.track(&[y]);
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.track(&[y]);
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.track(&[cy0, y]);
        self.builder.quad_to(cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.track(&[cy0, cy1, y]);
        self.builder.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

struct Glyph {
    advance: i64,
    path: Option<tiny_skia::Path>,
    low: i64,
    high: i64,
}

struct Font<'a> {
    font: FontRef<'a>,
    charmap: Charmap<'a>,
    outlines: OutlineGlyphCollection<'a>,
    hinting: Option<HintingInstance>,
    size: i64,
    x_scale: i64,
    ascender: i64,
    glyphs: RefCell<HashMap<GlyphId, (i64, i64, i64)>>,
}

impl<'a> Font<'a> {
    fn new(data: &'a [u8], size: i64) -> Result<Self, String> {
        let font = FontRef::from_index(data, 0).map_err(|error| error.to_string())?;
        let outlines = font.outline_glyphs();
        let pixels = Size::new(size as f32);
        let hinting = HintingInstance::new(&outlines, pixels, LocationRef::default(), HintingOptions::default()).ok();
        let units = i64::from(font.head().map_err(|error| error.to_string())?.units_per_em());
        let x_scale = div_fix(size * ONE, units);
        let ascender = font.hhea().map_or(0, |hhea| i64::from(hhea.ascender().to_i16()));
        let ascender = pix_ceil(mul_fix(ascender, x_scale)) / ONE;
        Ok(Self {
            charmap: font.charmap(),
            font,
            outlines,
            hinting,
            size,
            x_scale,
            ascender,
            glyphs: RefCell::default(),
        })
    }

    fn glyph_id(&self, ch: char) -> GlyphId {
        self.charmap.map(ch).unwrap_or(GlyphId::NOTDEF)
    }

    fn glyph(&self, id: GlyphId) -> Glyph {
        let mut pen = GlyphPath::default();
        let advance = self.outlines.get(id).and_then(|outline| {
            let drawn = match &self.hinting {
                Some(hinting) => outline.draw(DrawSettings::hinted(hinting, false), &mut pen),
                None => outline.draw(
                    DrawSettings::unhinted(Size::new(self.size as f32), LocationRef::default()),
                    &mut pen,
                ),
            };
            drawn.ok()?.advance_width
        });
        let advance = advance.unwrap_or_else(|| {
            let linear = self
                .font
                .glyph_metrics(Size::new(self.size as f32), LocationRef::default());
            linear.advance_width(id).unwrap_or(0.0).round()
        });
        Glyph {
            advance: (f64::from(advance) * ONE as f64).round() as i64,
            low: pen
                .low
                .map_or(0, |low| (f64::from(low) * ONE as f64).round() as i64)
                .div_euclid(ONE),
            high: pen
                .high
                .map_or(0, |high| pix_ceil((f64::from(high) * ONE as f64).round() as i64) / ONE),
            path: pen.builder.finish(),
        }
    }

    fn metrics(&self, id: GlyphId) -> (i64, i64, i64) {
        if let Some(found) = self.glyphs.borrow().get(&id) {
            return *found;
        }
        let glyph = self.glyph(id);
        let found = (glyph.advance, glyph.low, glyph.high);
        self.glyphs.borrow_mut().insert(id, found);
        found
    }

    fn kerning(&self, left: GlyphId, right: GlyphId) -> i64 {
        let Ok(kern) = self.font.kern() else { return 0 };
        let mut total = 0i64;
        for subtable in kern.subtables().filter_map(Result::ok) {
            let Subtable::Ot(table) = &subtable else { continue };
            let coverage = table.coverage();
            if coverage >> 8 != 0 || coverage & 3 != 1 {
                continue;
            }
            let Ok(SubtableKind::Format0(pairs)) = subtable.kind() else {
                continue;
            };
            if let Some(value) = pairs.kerning(left, right) {
                total = if coverage & 8 != 0 {
                    i64::from(value)
                } else {
                    total + i64::from(value)
                };
            }
        }
        let mut scaled = mul_fix(total, self.x_scale);
        if self.size < KERN_FULL_PPEM {
            scaled = mul_div(scaled, self.size, KERN_FULL_PPEM);
        }
        pix_round(scaled) / ONE
    }

    fn advances(&self, text: &str) -> Vec<(GlyphId, i64)> {
        let ids: Vec<GlyphId> = text.chars().map(|ch| self.glyph_id(ch)).collect();
        let mut advances: Vec<(GlyphId, i64)> = ids.iter().map(|id| (*id, self.metrics(*id).0)).collect();
        for index in 1..ids.len() {
            if ids[index - 1] != GlyphId::NOTDEF && ids[index] != GlyphId::NOTDEF {
                advances[index - 1].1 += self.kerning(ids[index - 1], ids[index]);
            }
        }
        advances
    }

    fn length(&self, text: &str) -> f64 {
        self.advances(text).iter().map(|(_, advance)| advance).sum::<i64>() as f64 / ONE as f64
    }

    fn line_height(&self) -> i64 {
        let (low, high) = LINE_PROBE
            .chars()
            .map(|ch| self.metrics(self.glyph_id(ch)))
            .fold((0, 0), |(low, high), (_, glyph_low, glyph_high)| {
                (low.min(glyph_low), high.max(glyph_high))
            });
        high - low + LINE_GAP
    }
}

fn hex_to_rgb(value: &str) -> Result<Rgb, String> {
    let text = value.trim_start_matches('#');
    let text: String = if text.chars().count() == 3 {
        text.chars().flat_map(|ch| [ch, ch]).collect()
    } else {
        text.to_string()
    };
    let chars: Vec<char> = text.chars().collect();
    let channel = |from: usize| -> Result<u8, String> {
        let part: String = chars.iter().skip(from).take(2).collect();
        i64::from_str_radix(py_strip(&part), 16)
            .map(|number| number.clamp(0, 255) as u8)
            .map_err(|_| {
                format!(
                    "invalid literal for int() with base 16: {}",
                    compat::py_repr(&Value::String(part))
                )
            })
    };
    Ok((channel(0)?, channel(2)?, channel(4)?))
}

fn tint(rgb: Rgb, factor: f64) -> Rgb {
    let mix = |channel: u8| (f64::from(channel) + (255.0 - f64::from(channel)) * factor).round_ties_even() as u8;
    (mix(rgb.0), mix(rgb.1), mix(rgb.2))
}

fn wrap(font: &Font, text: &str, max_width: f64) -> Vec<String> {
    let words = compat::py_split(text);
    let Some((first, rest)) = words.split_first() else {
        return vec![String::new()];
    };
    let mut lines = Vec::new();
    let mut current = first.to_string();
    for word in rest {
        let joined = format!("{current} {word}");
        if font.length(&joined) <= max_width {
            current = joined;
        } else {
            lines.push(std::mem::replace(&mut current, word.to_string()));
        }
    }
    lines.push(current);
    lines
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

fn color(rgb: Rgb) -> Color {
    Color::from_rgba8(rgb.0, rgb.1, rgb.2, 255)
}

fn paint(rgb: Rgb, anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(rgb));
    paint.anti_alias = anti_alias;
    paint
}

fn rounded(x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> Option<tiny_skia::Path> {
    let r = radius.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
    let k = r * ARC;
    let mut builder = PathBuilder::new();
    builder.move_to(x0 + r, y0);
    builder.line_to(x1 - r, y0);
    builder.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
    builder.line_to(x1, y1 - r);
    builder.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    builder.line_to(x0 + r, y1);
    builder.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
    builder.line_to(x0, y0 + r);
    builder.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
    builder.close();
    builder.finish()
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

    fn text(&mut self, font: &Font, x: f64, y: f64, text: &str, rgb: Rgb) {
        let (left, top) = (x.trunc(), y.trunc());
        let mut pen = ((x - left) * ONE as f64).round() as i64;
        let baseline = top as f32 + ((y - top) * ONE as f64).round() as f32 / ONE as f32 + font.ascender as f32;
        let ink = paint(rgb, true);
        for (id, advance) in font.advances(text) {
            let origin = left as f32 + ((pen + 32) >> 6) as f32;
            if let Some(path) = font.glyph(id).path {
                let transform = Transform::from_row(1.0, 0.0, 0.0, -1.0, origin, baseline.round());
                self.pixmap.fill_path(&path, &ink, FillRule::Winding, transform, None);
            }
            pen += advance;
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
            self.text(font, x0 + (x1 - x0 - width) / 2.0, ty, line, INK);
            ty += line_height;
        }
    }
}

fn encode(pixmap: &Pixmap) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer.write_image_data(&rgb).map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    Ok(png)
}

pub fn render_concept_map(spec: &Map<String, Value>) -> Result<Rendered, String> {
    let central_text = first_truthy(spec, &["central", "title"])
        .map(py_str)
        .unwrap_or_default();
    let branches = iterate(first_truthy(spec, &["branches"]))?;
    let data = font_data()?;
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
    fn colors_and_items_read_like_the_python_version() {
        assert_eq!(hex_to_rgb("#2d6cdf"), Ok((45, 108, 223)));
        assert_eq!(hex_to_rgb("abc"), Ok((170, 187, 204)));
        assert!(hex_to_rgb("#abcd").is_err());
        assert_eq!(tint((52, 58, 64), 0.9), (235, 235, 236));
        let item: Value = serde_json::json!({"label": "Term", "text": ""});
        assert_eq!(item_text(&item), "Term");
        assert_eq!(item_text(&serde_json::json!({"label": "", "text": "only"})), "only");
        assert_eq!(item_text(&serde_json::json!(2.5)), "2.5");
    }
}
