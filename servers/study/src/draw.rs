use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use compat::py_strip;
use rustybuzz::{Face, UnicodeBuffer, shape};
use serde_json::Value;
use skrifa::charmap::Charmap;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, HintingInstance, HintingOptions, OutlineGlyphCollection, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

const FONTS: &[(&str, &str)] = &[
    ("DejaVuSans.ttf", "DejaVuSans-Bold.ttf"),
    ("LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf"),
    ("NotoSans-Regular.ttf", "NotoSans-Bold.ttf"),
    ("FreeSans.ttf", "FreeSansBold.ttf"),
    ("Arial Unicode.ttf", "Arial Bold.ttf"),
    ("arial.ttf", "arialbd.ttf"),
    ("Helvetica.ttc", "Helvetica.ttc"),
];
const LINE_PROBE: &str = "Agjpq";
const LINE_GAP: i64 = 6;
const ARC: f32 = 0.552_284_8;
const ONE: i64 = 64;
const LINEAR: [f64; 3] = [0.2126, 0.7152, 0.0722];

pub type Rgb = (u8, u8, u8);

struct Family {
    regular: Vec<u8>,
    bold: Option<Vec<u8>>,
}

fn mul_fix(a: i64, b: i64) -> i64 {
    let product = a.abs() * b.abs();
    let value = (product + 0x8000) >> 16;
    if (a < 0) != (b < 0) { -value } else { value }
}

fn div_fix(a: i64, b: i64) -> i64 {
    ((a << 16) + b / 2) / b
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

fn locate(dirs: &[PathBuf], name: &str) -> Option<Vec<u8>> {
    let direct = Path::new(name);
    if direct.is_file() {
        return readable(direct);
    }
    dirs.iter()
        .find_map(|dir| walk(dir, name))
        .and_then(|path| readable(&path))
}

fn family() -> Result<&'static Family, String> {
    static FAMILY: OnceLock<Option<Family>> = OnceLock::new();
    FAMILY
        .get_or_init(|| {
            let dirs = font_dirs();
            FONTS.iter().find_map(|(regular, bold)| {
                locate(&dirs, regular).map(|data| Family {
                    regular: data,
                    bold: locate(&dirs, bold),
                })
            })
        })
        .as_ref()
        .ok_or_else(|| {
            let names: Vec<&str> = FONTS.iter().map(|(regular, _)| *regular).collect();
            format!("no font found among {}", names.join(", "))
        })
}

pub fn font_data(bold: bool) -> Result<&'static [u8], String> {
    let family = family()?;
    Ok(match &family.bold {
        Some(data) if bold => data,
        _ => &family.regular,
    })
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

pub struct Font<'a> {
    font: FontRef<'a>,
    charmap: Charmap<'a>,
    shaper: Face<'a>,
    outlines: OutlineGlyphCollection<'a>,
    hinting: Option<HintingInstance>,
    size: i64,
    em_mult: i64,
    ascender: i64,
    glyphs: RefCell<HashMap<GlyphId, (i64, i64, i64)>>,
}

impl<'a> Font<'a> {
    pub fn new(data: &'a [u8], size: i64) -> Result<Self, String> {
        let font = FontRef::from_index(data, 0).map_err(|error| error.to_string())?;
        let shaper = Face::from_slice(data, 0).ok_or("the font cannot be shaped")?;
        let outlines = font.outline_glyphs();
        let pixels = Size::new(size as f32);
        let hinting = HintingInstance::new(&outlines, pixels, LocationRef::default(), HintingOptions::default()).ok();
        let units = i64::from(font.head().map_err(|error| error.to_string())?.units_per_em());
        let x_scale = div_fix(size * ONE, units);
        let em_scale = (x_scale * units + 0x8000) >> 16;
        let ascender = font.hhea().map_or(0, |hhea| i64::from(hhea.ascender().to_i16()));
        let ascender = pix_ceil(mul_fix(ascender, x_scale)) / ONE;
        Ok(Self {
            charmap: font.charmap(),
            font,
            shaper,
            outlines,
            hinting,
            size,
            em_mult: (em_scale << 16) / units,
            ascender,
            glyphs: RefCell::default(),
        })
    }

    fn em_scaled(&self, units: i32) -> i64 {
        (i64::from(units) * self.em_mult + 0x8000) >> 16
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

    fn advances(&self, text: &str) -> Vec<(GlyphId, i64)> {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        let shaped = shape(&self.shaper, &[], buffer);
        shaped
            .glyph_infos()
            .iter()
            .zip(shaped.glyph_positions())
            .map(|(info, position)| (GlyphId::new(info.glyph_id), self.em_scaled(position.x_advance)))
            .collect()
    }

    pub fn length(&self, text: &str) -> f64 {
        self.advances(text).iter().map(|(_, advance)| advance).sum::<i64>() as f64 / ONE as f64
    }

    pub fn line_height(&self) -> i64 {
        let (low, high) = LINE_PROBE
            .chars()
            .map(|ch| self.metrics(self.glyph_id(ch)))
            .fold((0, 0), |(low, high), (_, glyph_low, glyph_high)| {
                (low.min(glyph_low), high.max(glyph_high))
            });
        high - low + LINE_GAP
    }
}

pub fn hex_to_rgb(value: &str) -> Result<Rgb, String> {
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

pub fn hex(rgb: Rgb) -> String {
    format!("{:02X}{:02X}{:02X}", rgb.0, rgb.1, rgb.2)
}

pub fn mix(from: Rgb, to: Rgb, factor: f64) -> Rgb {
    let blend = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * factor).round_ties_even() as u8;
    (blend(from.0, to.0), blend(from.1, to.1), blend(from.2, to.2))
}

pub fn tint(rgb: Rgb, factor: f64) -> Rgb {
    mix(rgb, (255, 255, 255), factor)
}

fn luminance(rgb: Rgb) -> f64 {
    [rgb.0, rgb.1, rgb.2]
        .iter()
        .zip(LINEAR)
        .map(|(channel, weight)| {
            let value = f64::from(*channel) / 255.0;
            let linear = if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            };
            linear * weight
        })
        .sum()
}

pub fn contrast(one: Rgb, other: Rgb) -> f64 {
    let (a, b) = (luminance(one), luminance(other));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn wrap(font: &Font, text: &str, max_width: f64) -> Vec<String> {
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

pub fn color(rgb: Rgb) -> Color {
    Color::from_rgba8(rgb.0, rgb.1, rgb.2, 255)
}

pub fn paint(rgb: Rgb, anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(rgb));
    paint.anti_alias = anti_alias;
    paint
}

pub fn rounded(x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> Option<tiny_skia::Path> {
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

pub fn write_text(pixmap: &mut Pixmap, font: &Font, (x, y): (f64, f64), text: &str, rgb: Rgb) {
    let (left, top) = (x.trunc(), y.trunc());
    let mut pen = ((x - left) * ONE as f64).round() as i64;
    let baseline = top as f32 + ((y - top) * ONE as f64).round() as f32 / ONE as f32 + font.ascender as f32;
    let ink = paint(rgb, true);
    for (id, advance) in font.advances(text) {
        let origin = left as f32 + ((pen + 32) >> 6) as f32;
        if let Some(path) = font.glyph(id).path {
            let transform = Transform::from_row(1.0, 0.0, 0.0, -1.0, origin, baseline.round());
            pixmap.fill_path(&path, &ink, FillRule::Winding, transform, None);
        }
        pen += advance;
    }
}

pub fn opaque(pixmap: &Pixmap) -> Vec<u8> {
    let (pixels, _) = pixmap.data().as_chunks::<4>();
    pixels
        .iter()
        .flat_map(|[red, green, blue, _]| [*red, *green, *blue])
        .collect()
}

pub fn encode(pixmap: &Pixmap) -> Result<Vec<u8>, String> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(&opaque(pixmap))
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_parse_mix_and_contrast() {
        assert_eq!(hex_to_rgb("#2d6cdf"), Ok((45, 108, 223)));
        assert_eq!(hex_to_rgb("abc"), Ok((170, 187, 204)));
        assert!(hex_to_rgb("#abcd").is_err());
        assert_eq!(tint((52, 58, 64), 0.9), (235, 235, 236));
        assert_eq!(hex((45, 108, 223)), "2D6CDF");
        assert!((contrast((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
    }
}
