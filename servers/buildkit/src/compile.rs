use compat::{as_dict, py_float, py_int, py_items, py_number, py_repr, py_str, py_strip, truthy, type_name};
use serde_json::{Map, Value};

use crate::shapes::{self, Geometry};

pub const WALL_THICK: f64 = 0.3;
pub const DOOR_W: f64 = 1.8;
const DOOR_H: f64 = 2.2;
const OVERHANG: f64 = 0.5;
const DEFAULT_RGB: Color = [180, 160, 140];
const HEX_DIGITS: u32 = 16;
const CHANNEL_MAX: i64 = 255;
const SOUTH: &str = "south";

pub const WALL: Swatch = ("wall", "#b8a884");
pub const ROOF: Swatch = ("roof", "#7a3b2a");
pub const DOOR: Swatch = ("door", "#5a3b2a");
pub const WINDOW: Swatch = ("window", "#3a4a55");
pub const TRUNK: Swatch = ("trunk", "#5a3b2a");
pub const LEAVES: Swatch = ("leaves", "#3a6b3a");
const PART_COLOR: &str = "#888888";

pub type Color = [i64; 3];
pub type Dict = Map<String, Value>;
pub type Swatch = (&'static str, &'static str);
pub type Point = [f64; 3];

const TRANSFORMS: [&str; 4] = ["rotate", "repeat", "radial", "mirror"];

pub enum Prim {
    Box { center: Point, size: Point, color: Color },
    Tri { verts: Vec<Vec<f64>>, color: Color },
}

pub struct Palette<'a>(Option<&'a Dict>);

impl Palette<'_> {
    pub fn raw(&self, (key, fallback): Swatch) -> Value {
        self.0
            .and_then(|map| map.get(key))
            .cloned()
            .unwrap_or_else(|| Value::String(fallback.into()))
    }

    pub fn color(&self, swatch: Swatch) -> Result<Color, String> {
        hex_to_rgb(&self.raw(swatch))
    }
}

pub struct Building {
    pub width: f64,
    pub depth: f64,
    pub storeys: i64,
    pub storey_height: f64,
}

pub fn py_index(value: &Value, position: usize) -> Result<Value, String> {
    match value {
        Value::Array(items) => items
            .get(position)
            .cloned()
            .ok_or_else(|| "list index out of range".into()),
        Value::String(text) => text
            .chars()
            .nth(position)
            .map(|ch| Value::String(ch.to_string()))
            .ok_or_else(|| "string index out of range".into()),
        Value::Object(_) => Err(position.to_string()),
        other => Err(format!("'{}' object is not subscriptable", type_name(other))),
    }
}

pub fn py_len(value: &Value) -> Result<usize, String> {
    match value {
        Value::Array(items) => Ok(items.len()),
        Value::String(text) => Ok(text.chars().count()),
        Value::Object(map) => Ok(map.len()),
        other => Err(format!("object of type '{}' has no len()", type_name(other))),
    }
}

pub fn py_max(first: f64, second: f64) -> f64 {
    if second > first { second } else { first }
}

pub fn py_min(first: f64, second: f64) -> f64 {
    if second < first { second } else { first }
}

pub fn number(map: &Dict, key: &str, default: f64) -> Result<f64, String> {
    map.get(key).map_or(Ok(default), py_float)
}

pub fn nested<'a>(map: Option<&'a Dict>, key: &str) -> Result<Option<&'a Dict>, String> {
    map.and_then(|map| map.get(key)).map(as_dict).transpose()
}

pub fn palette(spec: &Dict) -> Result<Palette<'_>, String> {
    nested(Some(spec), "palette").map(Palette)
}

pub fn kind(spec: &Dict) -> String {
    spec.get("type")
        .map_or_else(|| "building".to_string(), py_str)
        .to_lowercase()
}

pub fn is_building(kind: &str) -> bool {
    matches!(kind, "building" | "house")
}

pub fn along_x(side: &str) -> bool {
    matches!(side, "north" | SOUTH)
}

pub fn door_fallback(spec: &Dict) -> String {
    spec.get("door").map_or_else(|| SOUTH.to_string(), py_str)
}

pub fn door_side(spec: &Dict) -> Result<String, String> {
    let door = nested(nested(Some(spec), "openings")?, "door")?;
    Ok(door
        .and_then(|door| door.get("side"))
        .map_or_else(|| door_fallback(spec), py_str))
}

pub fn building(spec: &Dict) -> Result<Building, String> {
    let fallback = serde_json::json!([6, 6]);
    let footprint = spec.get("footprint").or(spec.get("size")).unwrap_or(&fallback);
    let width = py_float(&py_index(footprint, 0)?)?;
    let second = if py_len(footprint)? > 1 { 1 } else { 0 };
    Ok(Building {
        width,
        depth: py_float(&py_index(footprint, second)?)?,
        storeys: spec.get("storeys").map_or(Ok(1), py_int)?,
        storey_height: number(spec, "storey_height", 3.0)?,
    })
}

pub fn height(spec: &Dict, shape: &Building) -> Result<f64, String> {
    spec.get("height")
        .map_or(Ok(shape.storeys as f64 * shape.storey_height), py_float)
}

fn hex_pair(chars: &[char]) -> Result<i64, String> {
    let text: String = chars.iter().collect();
    let stripped = py_strip(&text);
    let (negative, digits) = match stripped.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, stripped.strip_prefix('+').unwrap_or(stripped)),
    };
    if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid literal for int() with base 16: {}",
            py_repr(&Value::String(text))
        ));
    }
    let value = i64::from_str_radix(digits, HEX_DIGITS).map_err(|error| error.to_string())?;
    Ok(if negative { -value } else { value })
}

pub fn hex_to_rgb(value: &Value) -> Result<Color, String> {
    if let Value::Array(items) = value
        && items.len() >= 3
    {
        return Ok([py_int(&items[0])?, py_int(&items[1])?, py_int(&items[2])?]);
    }
    let text = py_str(value);
    let mut chars: Vec<char> = text.trim_start_matches('#').chars().collect();
    if chars.len() == 3 {
        chars = chars.iter().flat_map(|ch| [*ch, *ch]).collect();
    }
    if chars.len() >= 6 {
        return Ok([
            hex_pair(&chars[0..2])?,
            hex_pair(&chars[2..4])?,
            hex_pair(&chars[4..6])?,
        ]);
    }
    Ok(DEFAULT_RGB)
}

pub fn rgb_to_hex(color: Color) -> String {
    let [red, green, blue] = color.map(|channel| channel.clamp(0, CHANNEL_MAX));
    format!("#{red:02x}{green:02x}{blue:02x}")
}

fn shade(color: Color, factor: f64) -> Color {
    color.map(|channel| ((channel as f64 * factor).trunc() as i64).clamp(0, CHANNEL_MAX))
}

fn solid(center: Point, size: Point, color: Color) -> Prim {
    Prim::Box { center, size, color }
}

fn facet(a: Point, b: Point, c: Point, color: Color) -> Prim {
    Prim::Tri {
        verts: vec![a.to_vec(), b.to_vec(), c.to_vec()],
        color,
    }
}

fn floats(value: &Value) -> Result<Vec<f64>, String> {
    py_items(value)?.iter().map(py_float).collect()
}

fn triple(value: &Value) -> Result<Point, String> {
    let items = [py_index(value, 0)?, py_index(value, 1)?, py_index(value, 2)?];
    Ok([py_float(&items[0])?, py_float(&items[1])?, py_float(&items[2])?])
}

fn wall(side: &str, center: Point, size: Point, color: Color, door: &str, door_color: Color) -> Vec<Prim> {
    if side != door {
        return vec![solid(center, size, color)];
    }
    let along = along_x(side);
    let length = if along { size[0] } else { size[2] };
    let seg = (length - DOOR_W) / 2.0;
    if seg <= 0.15 {
        return vec![solid(center, size, color)];
    }
    let offset = DOOR_W / 2.0 + seg / 2.0;
    let mut out: Vec<Prim> = [-1.0, 1.0]
        .iter()
        .map(|sign| {
            if along {
                solid(
                    [center[0] + sign * offset, center[1], center[2]],
                    [seg, size[1], size[2]],
                    color,
                )
            } else {
                solid(
                    [center[0], center[1], center[2] + sign * offset],
                    [size[0], size[1], seg],
                    color,
                )
            }
        })
        .collect();
    let door_h = py_min(DOOR_H, size[1] - 0.2);
    let header = size[1] - door_h;
    if header > 0.05 {
        let middle = [center[0], door_h + header / 2.0, center[2]];
        let span = if along {
            [DOOR_W, header, size[2]]
        } else {
            [size[0], header, DOOR_W]
        };
        out.push(solid(middle, span, color));
    }
    let leaf = [center[0], door_h / 2.0, center[2]];
    let leaf_size = if along {
        [DOOR_W, door_h, WALL_THICK * 0.6]
    } else {
        [WALL_THICK * 0.6, door_h, DOOR_W]
    };
    out.push(solid(leaf, leaf_size, shade(door_color, 1.0)));
    out
}

fn unpack_pair(value: &Value) -> Result<(f64, f64), String> {
    match py_items(value)?.as_slice() {
        [first, second] => Ok((py_float(first)?, py_float(second)?)),
        [_, _, ..] => Err("too many values to unpack (expected 2)".into()),
        short => Err(format!("not enough values to unpack (expected 2, got {})", short.len())),
    }
}

fn windows(
    spec: &Dict,
    width: f64,
    height: f64,
    half_depth: f64,
    door: &str,
    color: Color,
) -> Result<Vec<Prim>, String> {
    let openings = nested(Some(spec), "openings")?;
    let Some(win) = openings
        .and_then(|map| map.get("windows"))
        .filter(|value| truthy(value))
    else {
        return Ok(Vec::new());
    };
    let win = as_dict(win)?;
    let grid_default = serde_json::json!([2, 1]);
    let grid = win.get("grid").unwrap_or(&grid_default);
    let cols = py_int(&py_index(grid, 0)?)?;
    let rows = if py_len(grid)? > 1 {
        py_int(&py_index(grid, 1)?)?
    } else {
        1
    };
    let size_default = serde_json::json!([1.0, 1.2]);
    let (window_w, window_h) = unpack_pair(win.get("size").unwrap_or(&size_default))?;
    let sill = number(win, "sill", 0.9)?;
    let mut out = Vec::new();
    for (side, z) in [(SOUTH, height * 0.0 + half_depth), ("north", -half_depth)] {
        if side == door {
            continue;
        }
        for row in 0..rows {
            let y = sill + window_h / 2.0 + row as f64 * (window_h + 0.4);
            if y + window_h / 2.0 > height - 0.3 {
                continue;
            }
            for col in 0..cols {
                let x = -width / 2.0 + width / (cols + 1) as f64 * (col + 1) as f64;
                out.push(solid([x, y, z], [window_w, window_h, WALL_THICK * 1.2], color));
            }
        }
    }
    Ok(out)
}

fn roof(spec: &Dict, width: f64, depth: f64, height: f64, color: Color) -> Result<Vec<Prim>, String> {
    let roof = nested(Some(spec), "roof")?;
    let style = roof
        .and_then(|map| map.get("type"))
        .map_or_else(|| "gable".to_string(), py_str)
        .to_lowercase();
    let rise = roof.map_or(Ok(1.6), |map| number(map, "height", 1.6))?;
    let overhang = roof.map_or(Ok(OVERHANG), |map| number(map, "overhang", OVERHANG))?;
    let (half_w, half_d) = (width / 2.0 + overhang, depth / 2.0 + overhang);
    let mut out = vec![solid([0.0, height, 0.0], [width, 0.1, depth], shade(color, 0.7))];
    let corners = [
        [-half_w, height, -half_d],
        [half_w, height, -half_d],
        [half_w, height, half_d],
        [-half_w, height, half_d],
    ];
    let [c0, c1, c2, c3] = corners;
    if style == "flat" {
        out.push(solid(
            [0.0, height + 0.15, 0.0],
            [width + overhang, 0.3, depth + overhang],
            color,
        ));
        return Ok(out);
    }
    if matches!(style.as_str(), "pyramid" | "hip") {
        let apex = [0.0, height + rise, 0.0];
        for (a, b) in [(c0, c1), (c1, c2), (c2, c3), (c3, c0)] {
            out.push(facet(a, b, apex, color));
        }
        return Ok(out);
    }
    let ridge_a = [-half_w, height + rise, 0.0];
    let ridge_b = [half_w, height + rise, 0.0];
    let gable = shade(color, 0.85);
    out.extend([
        facet(c3, c2, ridge_b, color),
        facet(c3, ridge_b, ridge_a, color),
        facet(c1, c0, ridge_a, color),
        facet(c1, ridge_a, ridge_b, color),
        facet(c3, c0, ridge_a, gable),
        facet(c1, c2, ridge_b, gable),
    ]);
    Ok(out)
}

fn compile_building(spec: &Dict) -> Result<Vec<Prim>, String> {
    let shape = building(spec)?;
    let (width, depth) = (shape.width, shape.depth);
    let height = height(spec, &shape)?;
    let colors = palette(spec)?;
    let wall_color = colors.color(WALL)?;
    let roof_color = colors.color(ROOF)?;
    let door_color = colors.color(DOOR)?;
    let window_color = colors.color(WINDOW)?;
    let door = door_side(spec)?;
    let (half_w, half_d) = (width / 2.0, depth / 2.0);
    let mut prims = vec![solid([0.0, 0.1, 0.0], [width, 0.2, depth], shade(wall_color, 0.55))];
    let walls = [
        ("north", [0.0, height / 2.0, -half_d], [width, height, WALL_THICK]),
        (SOUTH, [0.0, height / 2.0, half_d], [width, height, WALL_THICK]),
        ("west", [-half_w, height / 2.0, 0.0], [WALL_THICK, height, depth]),
        ("east", [half_w, height / 2.0, 0.0], [WALL_THICK, height, depth]),
    ];
    for (side, center, size) in walls {
        prims.extend(wall(side, center, size, wall_color, &door, door_color));
    }
    prims.extend(windows(spec, width, height, half_d, &door, window_color)?);
    prims.extend(roof(spec, width, depth, height, roof_color)?);
    Ok(prims)
}

struct Foliage {
    shape: String,
    radius: f64,
    height: f64,
    y: f64,
}

fn foliage(spec: &Dict, trunk_height: f64) -> Result<Vec<Foliage>, String> {
    let Some(masses) = spec.get("foliage") else {
        return Ok(vec![Foliage {
            shape: "cone".into(),
            radius: 1.4,
            height: 2.0,
            y: trunk_height,
        }]);
    };
    py_items(masses)?
        .iter()
        .map(|mass| {
            let mass = as_dict(mass)?;
            Ok(Foliage {
                shape: mass
                    .get("shape")
                    .map_or_else(|| "cone".to_string(), py_str)
                    .to_lowercase(),
                radius: number(mass, "radius", 1.2)?,
                height: number(mass, "height", 1.6)?,
                y: number(mass, "y", trunk_height)?,
            })
        })
        .collect()
}

fn compile_tree(spec: &Dict) -> Result<Vec<Prim>, String> {
    let trunk = nested(Some(spec), "trunk")?;
    let trunk_height = trunk.map_or(Ok(2.5), |map| number(map, "height", 2.5))?;
    let trunk_radius = trunk.map_or(Ok(0.25), |map| number(map, "radius", 0.25))?;
    let colors = palette(spec)?;
    let trunk_color = colors.color(TRUNK)?;
    let leaf_color = colors.color(LEAVES)?;
    let mut out = vec![solid(
        [0.0, trunk_height / 2.0, 0.0],
        [trunk_radius * 2.0, trunk_height, trunk_radius * 2.0],
        trunk_color,
    )];
    for mass in foliage(spec, trunk_height)? {
        let (radius, y) = (mass.radius, mass.y);
        if mass.shape == "cone" {
            let base = [
                [-radius, y, -radius],
                [radius, y, -radius],
                [radius, y, radius],
                [-radius, y, radius],
            ];
            let apex = [0.0, y + mass.height, 0.0];
            for index in 0..4 {
                out.push(facet(base[index], base[(index + 1) % 4], apex, leaf_color));
            }
        } else {
            out.push(solid(
                [0.0, y + mass.height / 2.0, 0.0],
                [radius * 2.0, mass.height, radius * 2.0],
                leaf_color,
            ));
        }
    }
    Ok(out)
}

pub fn part_color(part: &Dict) -> Result<Color, String> {
    part.get("color")
        .map_or_else(|| hex_to_rgb(&Value::String(PART_COLOR.into())), hex_to_rgb)
}

fn arranged(part: &Dict) -> bool {
    TRANSFORMS.iter().any(|key| part.contains_key(*key))
}

fn shaped(part: &Dict, pivot: Point) -> Result<Option<Geometry>, String> {
    if let Some(size) = part.get("box") {
        return Ok(Some(Geometry::Box {
            center: pivot,
            size: triple(size)?,
        }));
    }
    if let Some(spec) = part.get("round") {
        return shapes::round(spec, pivot).map(Some);
    }
    if let Some(spec) = part.get("ball") {
        return shapes::ball(spec, pivot).map(Some);
    }
    let mut flat = Vec::new();
    compile_plain(part, &mut flat, [0, 0, 0])?;
    let tris = flat
        .into_iter()
        .filter_map(|prim| match prim {
            Prim::Tri { verts, .. } => Some(verts),
            Prim::Box { .. } => None,
        })
        .map(|verts| {
            let corner = |index: usize| -> Result<Point, String> {
                verts
                    .get(index)
                    .and_then(|coords| <[f64; 3]>::try_from(coords.as_slice()).ok())
                    .ok_or_else(|| "a vertex needs 3 coordinates".to_string())
            };
            Ok([corner(0)?, corner(1)?, corner(2)?])
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((!tris.is_empty()).then_some(Geometry::Tris(tris)))
}

fn compile_plain(part: &Dict, out: &mut Vec<Prim>, color: Color) -> Result<(), String> {
    let origin = serde_json::json!([0, 0, 0]);
    let at = part.get("at").unwrap_or(&origin);
    if let Some(size) = part.get("box") {
        out.push(solid(triple(at)?, triple(size)?, color));
    } else if let Some(prism) = part.get("prism") {
        let prism = as_dict(prism)?;
        let base_default = serde_json::json!([1, 1]);
        let base = prism.get("base").unwrap_or(&base_default);
        let rise = prism.get("height").map_or(Ok(1.0), py_float)?;
        let half_w = py_number(&py_index(base, 0)?)? / 2.0;
        let half_d = py_number(&py_index(base, 1)?)? / 2.0;
        let [x, y, z] = [
            py_number(&py_index(at, 0)?)?,
            py_number(&py_index(at, 1)?)?,
            py_number(&py_index(at, 2)?)?,
        ];
        let corners = [
            [x - half_w, y, z - half_d],
            [x + half_w, y, z - half_d],
            [x + half_w, y, z + half_d],
            [x - half_w, y, z + half_d],
        ];
        let apex = [x, y + rise, z];
        for index in 0..4 {
            out.push(facet(corners[index], corners[(index + 1) % 4], apex, color));
        }
    } else if let Some(verts) = part.get("tri") {
        out.push(Prim::Tri {
            verts: vec![
                floats(&py_index(verts, 0)?)?,
                floats(&py_index(verts, 1)?)?,
                floats(&py_index(verts, 2)?)?,
            ],
            color,
        });
    }
    Ok(())
}

fn compile_group(spec: &Dict) -> Result<Vec<Prim>, String> {
    let parts = spec.get("parts").map_or(Ok(Vec::new()), py_items)?;
    let origin = serde_json::json!([0, 0, 0]);
    let mut out = Vec::new();
    for part in &parts {
        let part = as_dict(part)?;
        let color = part_color(part)?;
        if !arranged(part) && !part.contains_key("round") && !part.contains_key("ball") {
            compile_plain(part, &mut out, color)?;
            continue;
        }
        let pivot = triple(part.get("at").unwrap_or(&origin))?;
        let Some(geometry) = shaped(part, pivot)? else {
            continue;
        };
        for copy in shapes::placed(part, geometry, pivot)? {
            match copy {
                Geometry::Box { center, size } => out.push(solid(center, size, color)),
                Geometry::Tris(tris) => out.extend(tris.iter().map(|[a, b, c]| facet(*a, *b, *c, color))),
            }
        }
    }
    Ok(out)
}

pub fn compile_spec(spec: &Dict) -> Result<Vec<Prim>, String> {
    let kind = kind(spec);
    if is_building(&kind) {
        return compile_building(spec);
    }
    match kind.as_str() {
        "tree" => compile_tree(spec),
        "group" => compile_group(spec),
        _ => Err(format!("unknown spec type '{kind}' (building/house/tree/group)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn colors_parse_like_python() {
        assert_eq!(hex_to_rgb(&json!("#abc")), Ok([170, 187, 204]));
        assert_eq!(hex_to_rgb(&json!([1.9, "2", true])), Ok([1, 2, 1]));
        assert_eq!(hex_to_rgb(&json!("#-f+f 1")), Ok([-15, 15, 1]));
        assert_eq!(hex_to_rgb(&json!(null)), Ok(DEFAULT_RGB));
        assert!(hex_to_rgb(&json!("#zz0000")).is_err());
        assert_eq!(rgb_to_hex([-4, 300, 16]), "#00ff10");
    }

    #[test]
    fn a_door_splits_its_wall() {
        let prims = wall(
            SOUTH,
            [0.0, 1.5, 3.0],
            [6.0, 3.0, WALL_THICK],
            [1, 2, 3],
            SOUTH,
            [9, 9, 9],
        );
        assert_eq!(prims.len(), 4);
        assert!(matches!(prims[3], Prim::Box { color: [9, 9, 9], .. }));
        assert_eq!(wall("east", [0.0; 3], [1.0; 3], [0; 3], SOUTH, [0; 3]).len(), 1);
    }
}
