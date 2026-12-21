use std::collections::HashSet;
use std::path::Path;

use image::{Rgba, RgbaImage};

pub type Color = [i64; 3];
pub type Coord = (i64, i64);
pub type Region = HashSet<Coord>;

pub const NEIGHBORS: [Coord; 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
const LIGHT: [f64; 3] = [-0.5, -0.55, 0.67];

pub struct Grid {
    pub size: i64,
    cells: Vec<Option<Color>>,
}

impl Grid {
    pub fn new(size: i64) -> Result<Self, String> {
        if size <= 0 {
            return Err("size must be positive".into());
        }
        let count = usize::try_from(size * size).map_err(|error| error.to_string())?;
        Ok(Self {
            size,
            cells: vec![None; count],
        })
    }

    fn inside(&self, x: i64, y: i64) -> bool {
        (0..self.size).contains(&x) && (0..self.size).contains(&y)
    }

    fn index(&self, x: i64, y: i64) -> usize {
        (y * self.size + x) as usize
    }

    pub fn get(&self, x: i64, y: i64) -> Option<Color> {
        if self.inside(x, y) {
            self.cells[self.index(x, y)]
        } else {
            None
        }
    }

    pub fn put(&mut self, x: i64, y: i64, color: Option<Color>) {
        if self.inside(x, y) {
            let index = self.index(x, y);
            self.cells[index] = color;
        }
    }

    pub fn paint(&mut self, pixels: &Region, color: Color) {
        for (x, y) in pixels {
            self.put(*x, *y, Some(color));
        }
    }

    pub fn mirror_left_to_right(&mut self) {
        let n = self.size;
        for y in 0..n {
            for x in 0..n / 2 {
                let color = self.get(x, y);
                self.put(n - 1 - x, y, color);
            }
        }
    }

    pub fn to_image(&self) -> RgbaImage {
        let side = self.size as u32;
        RgbaImage::from_fn(side, side, |x, y| match self.get(i64::from(x), i64::from(y)) {
            Some([r, g, b]) => Rgba([clamp_channel(r), clamp_channel(g), clamp_channel(b), 255]),
            None => Rgba([0, 0, 0, 0]),
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        self.to_image().save(path).map_err(|error| error.to_string())
    }
}

fn clamp_channel(value: i64) -> u8 {
    value.clamp(0, 255) as u8
}

pub fn clamp(value: f64) -> i64 {
    if value < 0.0 {
        0
    } else if value > 255.0 {
        255
    } else {
        value.round_ties_even() as i64
    }
}

pub fn hex_to_rgb(value: &str) -> Result<Color, String> {
    let text = value.trim_start_matches('#');
    let chars: Vec<char> = text.chars().collect();
    if chars.len() != 6 {
        return Err(format!("expected #rrggbb, got '{value}'"));
    }
    let channel = |from: usize| -> Result<i64, String> {
        let part: String = chars[from..from + 2].iter().collect();
        i64::from_str_radix(compat::py_strip(&part), 16)
            .map_err(|_| format!("invalid literal for int() with base 16: '{part}'"))
    };
    Ok([channel(0)?, channel(2)?, channel(4)?])
}

pub fn rgb_to_hex(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

fn factors(steps: i64, low: f64, high: f64) -> Vec<f64> {
    if steps == 1 {
        return vec![1.0];
    }
    (0..steps.max(0))
        .map(|i| low + (high - low) * i as f64 / (steps - 1) as f64)
        .collect()
}

fn art_ramp(base: Color, steps: i64, shift: f64) -> Vec<Color> {
    let [r, g, b] = base.map(|channel| channel as f64);
    factors(steps, 0.55, 1.5)
        .into_iter()
        .enumerate()
        .map(|(i, factor)| {
            let warm = if steps > 1 {
                (i as f64 / (steps - 1) as f64 - 0.5) * 2.0 * shift
            } else {
                0.0
            };
            [
                clamp(r * factor * (1.0 + warm)),
                clamp(g * factor),
                clamp(b * factor * (1.0 - warm)),
            ]
        })
        .collect()
}

fn skin_ramp(base: Color, steps: i64) -> Vec<Color> {
    let [r, g, b] = base.map(|channel| channel as f64);
    factors(steps, 0.72, 1.15)
        .into_iter()
        .enumerate()
        .map(|(i, factor)| {
            let t = if steps > 1 { i as f64 / (steps - 1) as f64 } else { 0.5 };
            let k = if t < 0.5 { (0.5 - t) * 2.0 * 0.1 } else { 0.0 };
            [
                clamp(r * factor * (1.0 + 0.04 * k)),
                clamp(g * factor * (1.0 - 0.18 * k)),
                clamp(b * factor * (1.0 - 0.45 * k)),
            ]
        })
        .collect()
}

fn hair_ramp(base: Color, steps: i64) -> Vec<Color> {
    let [r, g, b] = base.map(|channel| channel as f64);
    factors(steps, -0.36, 0.11)
        .into_iter()
        .map(|lift| {
            if lift < 0.0 {
                [
                    clamp(r * (1.0 + lift)),
                    clamp(g * (1.0 + lift)),
                    clamp(b * (1.0 + lift) * 1.06),
                ]
            } else {
                [
                    clamp(r + (255.0 - r) * lift),
                    clamp(g + (255.0 - g) * lift),
                    clamp(b + (255.0 - b) * (lift - 0.01)),
                ]
            }
        })
        .collect()
}

fn grayscale_ramp(steps: i64) -> Vec<Color> {
    let (low, high) = (32, 238);
    (0..steps.max(0))
        .map(|i| {
            let value = if steps > 1 {
                clamp(low as f64 + ((high - low) * i) as f64 / (steps - 1) as f64)
            } else {
                135
            };
            [value, value, value]
        })
        .collect()
}

pub fn build_ramp(base: Color, kind: &str, steps: i64) -> Vec<Color> {
    match kind {
        "skin" => skin_ramp(base, steps),
        "hair" => hair_ramp(base, steps),
        "gray" | "grayscale" => grayscale_ramp(steps),
        _ => art_ramp(base, steps, 0.12),
    }
}

fn pick(ramp: &[Color], brightness: f64) -> Result<Color, String> {
    let level = brightness.clamp(0.0, 1.0);
    let index = (level * (ramp.len() as f64 - 1.0)).round_ties_even();
    let slot = if index < 0.0 { ramp.len() as f64 + index } else { index };
    ramp.get(slot as usize)
        .copied()
        .filter(|_| slot >= 0.0)
        .ok_or_else(|| "list index out of range".to_string())
}

pub fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Region {
    let (low_x, high_x) = (x0.min(x1), x0.max(x1));
    let (low_y, high_y) = (y0.min(y1), y0.max(y1));
    (low_y..=high_y)
        .flat_map(|y| (low_x..=high_x).map(move |x| (x, y)))
        .collect()
}

pub fn disc(cx: f64, cy: f64, radius: f64, size: i64) -> Region {
    (0..size)
        .flat_map(|y| (0..size).map(move |x| (x, y)))
        .filter(|(x, y)| (*x as f64 + 0.5 - cx).hypot(*y as f64 + 0.5 - cy) <= radius)
        .collect()
}

pub struct Light {
    pub ambient: f64,
    pub top: f64,
    pub left: f64,
}

pub fn shade(grid: &mut Grid, pixels: &Region, ramp: &[Color], light: &Light) -> Result<(), String> {
    if pixels.is_empty() {
        return Ok(());
    }
    let (x0, x1) = (
        pixels.iter().map(|p| p.0).min().unwrap_or(0),
        pixels.iter().map(|p| p.0).max().unwrap_or(0),
    );
    let (y0, y1) = (
        pixels.iter().map(|p| p.1).min().unwrap_or(0),
        pixels.iter().map(|p| p.1).max().unwrap_or(0),
    );
    let width = (x1 - x0).max(1) as f64;
    let height = (y1 - y0).max(1) as f64;
    for &(x, y) in pixels {
        let mut brightness =
            light.ambient + light.top * (1.0 - (y - y0) as f64 / height) + light.left * (1.0 - (x - x0) as f64 / width);
        if !pixels.contains(&(x, y + 1)) {
            brightness -= 0.16;
        }
        if !pixels.contains(&(x + 1, y)) {
            brightness -= 0.08;
        }
        if !pixels.contains(&(x, y - 1)) {
            brightness += 0.08;
        }
        if !pixels.contains(&(x - 1, y)) {
            brightness += 0.05;
        }
        grid.put(x, y, Some(pick(ramp, brightness)?));
    }
    Ok(())
}

pub struct Sphere {
    pub cx: f64,
    pub cy: f64,
    pub radius: f64,
    pub ambient: f64,
}

pub fn sphere(grid: &mut Grid, pixels: &Region, ramp: &[Color], ball: &Sphere) -> Result<(), String> {
    let norm = LIGHT.iter().fold(0.0, |total, value| total + value * value).sqrt();
    let norm = if norm == 0.0 { 1.0 } else { norm };
    let [lx, ly, lz] = LIGHT.map(|value| value / norm);
    for &(x, y) in pixels {
        if ball.radius == 0.0 {
            return Err("float division by zero".into());
        }
        let dx = (x as f64 + 0.5 - ball.cx) / ball.radius;
        let dy = (y as f64 + 0.5 - ball.cy) / ball.radius;
        let nz2 = 1.0 - dx * dx - dy * dy;
        let nz = if nz2 > 0.0 { nz2.sqrt() } else { 0.0 };
        let lit = dx * lx + dy * ly + nz * lz;
        let brightness = ball.ambient + (1.0 - ball.ambient) * if lit > 0.0 { lit } else { 0.0 };
        grid.put(x, y, Some(pick(ramp, brightness)?));
    }
    Ok(())
}

pub fn outline(grid: &mut Grid, color: Color) {
    let additions: Vec<Coord> = (0..grid.size)
        .flat_map(|y| (0..grid.size).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            grid.get(x, y).is_none() && NEIGHBORS.iter().any(|(dx, dy)| grid.get(x + dx, y + dy).is_some())
        })
        .collect();
    for (x, y) in additions {
        grid.put(x, y, Some(color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramps_match_the_python_numbers() {
        assert_eq!(
            build_ramp([200, 100, 50], "art", 5),
            [
                [97, 55, 31],
                [148, 79, 42],
                [205, 102, 51],
                [255, 126, 59],
                [255, 150, 66]
            ]
        );
        assert_eq!(
            build_ramp([200, 100, 50], "skin", 4),
            [[145, 71, 34], [173, 86, 43], [201, 101, 50], [230, 115, 57]]
        );
        assert_eq!(
            build_ramp([200, 100, 50], "hair", 5),
            [
                [128, 64, 34],
                [152, 76, 40],
                [175, 88, 46],
                [198, 99, 53],
                [206, 117, 70]
            ]
        );
        assert_eq!(
            build_ramp([0, 0, 0], "gray", 3),
            [[32, 32, 32], [135, 135, 135], [238, 238, 238]]
        );
        assert!(build_ramp([1, 2, 3], "art", 0).is_empty());
        assert_eq!(hex_to_rgb("#0a0B0c"), Ok([10, 11, 12]));
        assert!(hex_to_rgb("#abc").is_err());
    }
}
