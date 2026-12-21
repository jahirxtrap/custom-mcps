use compat::{as_dict, no_attribute, py_int, py_items, py_number, py_repr};
use serde_json::{Map, Value, json};

use crate::pixels::{Grid, Light, Region, Sphere, build_ramp, disc, hex_to_rgb, outline, rect, shade, sphere};

const DEFAULT_SIZE: i64 = 16;
const DEFAULT_FILL: &str = "#cccccc";
const DEFAULT_BASE: &str = "#808080";
const DEFAULT_STEPS: i64 = 5;

fn text(value: &Value) -> Result<&str, String> {
    value.as_str().ok_or_else(|| no_attribute(value, "lstrip"))
}

fn from_rows(rows: &Value) -> Result<Region, String> {
    let mut pixels = Region::new();
    for (y, row) in py_items(rows)?.iter().enumerate() {
        for (x, cell) in py_items(row)?.iter().enumerate() {
            if cell.as_str() != Some(".") {
                pixels.insert((x as i64, y as i64));
            }
        }
    }
    Ok(pixels)
}

fn integer(value: &Value) -> Result<i64, String> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .ok_or_else(|| format!("'float' object cannot be interpreted as an integer: {number}")),
        Value::Bool(flag) => Ok(i64::from(*flag)),
        other => Err(format!("{} cannot be interpreted as an integer", py_repr(other))),
    }
}

fn unpack<const N: usize>(value: &Value) -> Result<[Value; N], String> {
    let values = py_items(value)?;
    let count = values.len();
    values
        .try_into()
        .map_err(|_| format!("expected {N} values to unpack, got {count}"))
}

fn resolve_shape(shape: &Value, size: i64) -> Result<Region, String> {
    if let Value::Array(parts) = shape {
        let mut pixels = Region::new();
        for part in parts {
            pixels.extend(resolve_shape(part, size)?);
        }
        return Ok(pixels);
    }
    let Value::Object(map) = shape else {
        return Err(format!("invalid shape: {}", py_repr(shape)));
    };
    if let Some(rows) = map.get("rows") {
        return from_rows(rows);
    }
    if let Some(corners) = map.get("rect") {
        let [x0, y0, x1, y1] = unpack::<4>(corners)?;
        return Ok(rect(integer(&x0)?, integer(&y0)?, integer(&x1)?, integer(&y1)?));
    }
    if let Some(circle) = map.get("disc") {
        let [cx, cy, radius] = unpack::<3>(circle)?;
        return Ok(disc(py_number(&cx)?, py_number(&cy)?, py_number(&radius)?, size));
    }
    if let Some(points) = map.get("pixels") {
        return py_items(points)?
            .iter()
            .map(|point| {
                let coords = py_items(point)?;
                let (first, second) = (coords.first(), coords.get(1));
                match (first, second) {
                    (Some(x), Some(y)) => Ok((py_int(x)?, py_int(y)?)),
                    _ => Err("list index out of range".to_string()),
                }
            })
            .collect();
    }
    Err(format!("shape needs one of rows/rect/disc/pixels: {}", py_repr(shape)))
}

fn number_or(map: &Map<String, Value>, key: &str, default: f64) -> Result<f64, String> {
    map.get(key).map_or(Ok(default), py_number)
}

fn apply_fill(grid: &mut Grid, pixels: &Region, fill: &Value) -> Result<(), String> {
    let fill = as_dict(fill)?;
    if let Some(color) = fill.get("color") {
        grid.paint(pixels, hex_to_rgb(text(color)?)?);
        return Ok(());
    }
    let ramp_spec = fill
        .get("ramp")
        .filter(|value| compat::truthy(value))
        .ok_or("fill needs 'color' or 'ramp'")?;
    let ramp_spec = as_dict(ramp_spec)?;
    let base = ramp_spec.get("base").map_or(Ok(DEFAULT_BASE), text)?;
    let kind = ramp_spec.get("kind").and_then(Value::as_str).unwrap_or("art");
    let steps = ramp_spec.get("steps").map_or(Ok(DEFAULT_STEPS), py_int)?;
    let colors = build_ramp(hex_to_rgb(base)?, kind, steps);
    let empty = json!({});
    let lighting = fill
        .get("shade")
        .filter(|value| compat::truthy(value))
        .unwrap_or(&empty);
    let lighting = as_dict(lighting)?;
    if let Some(ball) = lighting.get("sphere") {
        let ball = as_dict(ball)?;
        let field = |key: &str| ball.get(key).ok_or_else(|| format!("'{key}'")).and_then(py_number);
        let settings = Sphere {
            cx: field("cx")?,
            cy: field("cy")?,
            radius: field("r")?,
            ambient: number_or(lighting, "ambient", 0.32)?,
        };
        return sphere(grid, pixels, &colors, &settings);
    }
    let light = Light {
        ambient: number_or(lighting, "ambient", 0.42)?,
        top: number_or(lighting, "top", 0.40)?,
        left: number_or(lighting, "left", 0.24)?,
    };
    shade(grid, pixels, &colors, &light)
}

pub fn build_from_spec(spec: &Map<String, Value>) -> Result<Grid, String> {
    let size = spec.get("size").map_or(Ok(DEFAULT_SIZE), py_int)?;
    let mut grid = Grid::new(size)?;
    let default_fill = json!({"color": DEFAULT_FILL});
    for layer in py_items(spec.get("layers").unwrap_or(&json!([])))? {
        let layer = as_dict(&layer)?;
        let shape = layer.get("shape").ok_or("each layer needs a 'shape'")?;
        let pixels = resolve_shape(shape, size)?;
        apply_fill(&mut grid, &pixels, layer.get("fill").unwrap_or(&default_fill))?;
    }
    if spec.get("symmetry").is_some_and(compat::truthy) {
        grid.mirror_left_to_right();
    }
    if let Some(border) = spec.get("outline").filter(|value| compat::truthy(value)) {
        outline(&mut grid, hex_to_rgb(text(border)?)?);
    }
    Ok(grid)
}
