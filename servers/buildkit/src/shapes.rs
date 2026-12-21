use std::f64::consts::PI;

use compat::{as_dict, py_float, py_int, py_str};
use serde_json::Value;

use crate::compile::{Dict, Point, number};

const DEFAULT_SIDES: i64 = 8;
const DEFAULT_RINGS: i64 = 4;
const MIN_SIDES: i64 = 3;
const MAX_SIDES: i64 = 64;
const MIN_RINGS: i64 = 2;
const MAX_COPIES: i64 = 256;

pub type Tri = [Point; 3];

#[derive(Clone)]
pub enum Geometry {
    Box { center: Point, size: Point },
    Tris(Vec<Tri>),
}

fn minus(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn plus(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn cross(a: Point, b: Point) -> Point {
    [0, 1, 2].map(|axis| {
        let (next, after) = ((axis + 1) % 3, (axis + 2) % 3);
        a[next] * b[after] - a[after] * b[next]
    })
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn outward(tri: Tri, inside: Point) -> Tri {
    let normal = cross(minus(tri[1], tri[0]), minus(tri[2], tri[0]));
    let centroid = [0, 1, 2].map(|axis| (tri[0][axis] + tri[1][axis] + tri[2][axis]) / 3.0);
    if dot(normal, minus(centroid, inside)) < 0.0 {
        [tri[0], tri[2], tri[1]]
    } else {
        tri
    }
}

fn quad(a: Point, b: Point, c: Point, d: Point, inside: Point) -> [Tri; 2] {
    [outward([a, b, c], inside), outward([a, c, d], inside)]
}

pub fn box_tris(center: Point, size: Point) -> Vec<Tri> {
    let mut out = Vec::new();
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for side in [-1.0, 1.0] {
            let corner = |a: f64, b: f64| {
                let mut signs = [0.0; 3];
                (signs[axis], signs[u], signs[v]) = (side, a, b);
                [0, 1, 2].map(|index| center[index] + signs[index] * size[index] / 2.0)
            };
            let (first, second) = (corner(-1.0, -1.0), corner(1.0, -1.0));
            out.extend(quad(first, second, corner(1.0, 1.0), corner(-1.0, 1.0), center));
        }
    }
    out
}

fn ring(center: Point, radius_x: f64, radius_z: f64, sides: usize) -> Vec<Point> {
    (0..sides)
        .map(|index| {
            let angle = 2.0 * PI * index as f64 / sides as f64;
            [
                center[0] + radius_x * angle.cos(),
                center[1],
                center[2] + radius_z * angle.sin(),
            ]
        })
        .collect()
}

pub fn round_tris(base: Point, radius: (f64, f64), height: f64, sides: usize, taper: f64) -> Vec<Tri> {
    let top = [base[0], base[1] + height, base[2]];
    let inside = [base[0], base[1] + height / 2.0, base[2]];
    let bottom_ring = ring(base, radius.0, radius.1, sides);
    let mut out = Vec::new();
    if taper <= 0.0 {
        for index in 0..sides {
            let next = (index + 1) % sides;
            out.push(outward([bottom_ring[index], bottom_ring[next], top], inside));
        }
    } else {
        let top_ring = ring(top, radius.0 * taper, radius.1 * taper, sides);
        for index in 0..sides {
            let next = (index + 1) % sides;
            let (low, high) = (bottom_ring[index], top_ring[next]);
            out.extend(quad(low, bottom_ring[next], high, top_ring[index], inside));
            out.push(outward([top, top_ring[index], top_ring[next]], inside));
        }
    }
    for index in 0..sides {
        let next = (index + 1) % sides;
        out.push(outward([base, bottom_ring[next], bottom_ring[index]], inside));
    }
    out
}

pub fn ball_tris(center: Point, radii: Point, sides: usize, rings: usize) -> Vec<Tri> {
    let point = |ring: usize, side: usize| {
        let polar = PI * ring as f64 / rings as f64;
        let azimuth = 2.0 * PI * side as f64 / sides as f64;
        [
            center[0] + radii[0] * polar.sin() * azimuth.cos(),
            center[1] + radii[1] * polar.cos(),
            center[2] + radii[2] * polar.sin() * azimuth.sin(),
        ]
    };
    let mut out = Vec::new();
    for ring in 0..rings {
        for side in 0..sides {
            let next = (side + 1) % sides;
            let (a, b) = (point(ring, side), point(ring, next));
            let (c, d) = (point(ring + 1, next), point(ring + 1, side));
            if ring == 0 {
                out.push(outward([a, c, d], center));
            } else if ring == rings - 1 {
                out.push(outward([a, b, d], center));
            } else {
                out.extend(quad(a, b, c, d, center));
            }
        }
    }
    out
}

fn rotate(point: Point, pivot: Point, degrees: Point) -> Point {
    let [x, y, z] = degrees.map(f64::to_radians);
    let [mut px, mut py, mut pz] = minus(point, pivot);
    (py, pz) = (py * x.cos() - pz * x.sin(), py * x.sin() + pz * x.cos());
    (px, pz) = (px * y.cos() + pz * y.sin(), -px * y.sin() + pz * y.cos());
    (px, py) = (px * z.cos() - py * z.sin(), px * z.sin() + py * z.cos());
    plus([px, py, pz], pivot)
}

impl Geometry {
    pub fn tris(&self) -> Vec<Tri> {
        match self {
            Geometry::Box { center, size } => box_tris(*center, *size),
            Geometry::Tris(tris) => tris.clone(),
        }
    }

    fn rotated(&self, pivot: Point, degrees: Point) -> Geometry {
        Geometry::Tris(
            self.tris()
                .iter()
                .map(|tri| tri.map(|corner| rotate(corner, pivot, degrees)))
                .collect(),
        )
    }

    fn shifted(&self, offset: Point) -> Geometry {
        match self {
            Geometry::Box { center, size } => Geometry::Box {
                center: plus(*center, offset),
                size: *size,
            },
            Geometry::Tris(tris) => {
                Geometry::Tris(tris.iter().map(|tri| tri.map(|corner| plus(corner, offset))).collect())
            }
        }
    }

    fn mirrored(&self, axis: usize) -> Geometry {
        let flip = |point: Point| {
            let mut out = point;
            out[axis] = -out[axis];
            out
        };
        match self {
            Geometry::Box { center, size } => Geometry::Box {
                center: flip(*center),
                size: *size,
            },
            Geometry::Tris(tris) => Geometry::Tris(
                tris.iter()
                    .map(|tri| [flip(tri[0]), flip(tri[2]), flip(tri[1])])
                    .collect(),
            ),
        }
    }
}

fn point(value: &Value) -> Result<Point, String> {
    let items = value
        .as_array()
        .filter(|items| items.len() == 3)
        .ok_or("expected [x, y, z]")?;
    Ok([py_float(&items[0])?, py_float(&items[1])?, py_float(&items[2])?])
}

fn radii(value: Option<&Value>, default: f64) -> Result<Point, String> {
    match value {
        None => Ok([default; 3]),
        Some(Value::Array(items)) if items.len() == 2 => {
            let (x, z) = (py_float(&items[0])?, py_float(&items[1])?);
            Ok([x, (x + z) / 2.0, z])
        }
        Some(Value::Array(_)) => value.map(point).unwrap_or(Ok([default; 3])),
        Some(single) => py_float(single).map(|radius| [radius; 3]),
    }
}

fn count(map: &Dict, key: &str, default: i64, low: i64, high: i64) -> Result<usize, String> {
    let wanted = map.get(key).map_or(Ok(default), py_int)?;
    if !(low..=high).contains(&wanted) {
        return Err(format!("{key} must be between {low} and {high}, got {wanted}"));
    }
    Ok(wanted as usize)
}

pub fn round(spec: &Value, base: Point) -> Result<Geometry, String> {
    let spec = as_dict(spec)?;
    let [radius_x, _, radius_z] = radii(spec.get("radius"), 0.5)?;
    let height = number(spec, "height", 1.0)?;
    let sides = count(spec, "sides", DEFAULT_SIDES, MIN_SIDES, MAX_SIDES)?;
    let taper = number(spec, "taper", 1.0)?;
    let radius = (radius_x, radius_z);
    Ok(Geometry::Tris(round_tris(base, radius, height, sides, taper)))
}

pub fn ball(spec: &Value, center: Point) -> Result<Geometry, String> {
    let spec = as_dict(spec)?;
    let radii = radii(spec.get("radius"), 0.5)?;
    let sides = count(spec, "sides", DEFAULT_SIDES, MIN_SIDES, MAX_SIDES)?;
    let rings = count(spec, "rings", DEFAULT_RINGS, MIN_RINGS, MAX_SIDES)?;
    Ok(Geometry::Tris(ball_tris(center, radii, sides, rings)))
}

fn rotation(part: &Dict) -> Result<Option<Point>, String> {
    match part.get("rotate") {
        None => Ok(None),
        Some(Value::Array(_)) => part.get("rotate").map(point).transpose(),
        Some(yaw) => py_float(yaw).map(|yaw| Some([0.0, yaw, 0.0])),
    }
}

fn axes(value: &Value) -> Result<Vec<usize>, String> {
    let names: Vec<String> = match value {
        Value::Array(items) => items.iter().map(py_str).collect(),
        single => vec![py_str(single)],
    };
    names
        .iter()
        .map(|name| match name.to_lowercase().as_str() {
            "x" => Ok(0),
            "y" => Ok(1),
            "z" => Ok(2),
            other => Err(format!("mirror axis must be x, y or z, got '{other}'")),
        })
        .collect()
}

pub fn placed(part: &Dict, geometry: Geometry, pivot: Point) -> Result<Vec<Geometry>, String> {
    let shaped = match rotation(part)? {
        Some(degrees) if degrees.iter().any(|value| *value != 0.0) => geometry.rotated(pivot, degrees),
        _ => geometry,
    };
    let mut copies = vec![shaped.clone()];
    if let Some(repeat) = part.get("repeat") {
        let repeat = as_dict(repeat)?;
        let total = count(repeat, "count", 2, 1, MAX_COPIES)?;
        let step = repeat.get("step").map_or(Ok([1.0, 0.0, 0.0]), point)?;
        copies = (0..total)
            .map(|index| shaped.shifted(step.map(|value| value * index as f64)))
            .collect();
    }
    if let Some(radial) = part.get("radial") {
        let radial = as_dict(radial)?;
        let total = count(radial, "count", 6, 1, MAX_COPIES)?;
        let around = radial.get("center").map_or(Ok([0.0; 3]), point)?;
        copies = copies
            .iter()
            .flat_map(|copy| {
                (0..total).map(move |index| {
                    if index == 0 {
                        copy.clone()
                    } else {
                        copy.rotated(around, [0.0, 360.0 * index as f64 / total as f64, 0.0])
                    }
                })
            })
            .collect();
    }
    if let Some(mirror) = part.get("mirror") {
        for axis in axes(mirror)? {
            let reflected: Vec<Geometry> = copies.iter().map(|copy| copy.mirrored(axis)).collect();
            copies.extend(reflected);
        }
    }
    Ok(copies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn faces_out(tris: &[Tri], inside: Point) -> bool {
        tris.iter().all(|tri| {
            let normal = cross(minus(tri[1], tri[0]), minus(tri[2], tri[0]));
            let centroid = [0, 1, 2].map(|axis| (tri[0][axis] + tri[1][axis] + tri[2][axis]) / 3.0);
            dot(normal, minus(centroid, inside)) >= 0.0
        })
    }

    #[test]
    fn shapes_close_and_face_outward() {
        assert_eq!(box_tris([0.0; 3], [2.0; 3]).len(), 12);
        let cylinder = round_tris([0.0; 3], (1.0, 0.5), 2.0, 6, 1.0);
        assert_eq!(cylinder.len(), 6 * 4);
        assert!(faces_out(&cylinder, [0.0, 1.0, 0.0]));
        let cone = round_tris([0.0; 3], (1.0, 1.0), 2.0, 5, 0.0);
        assert_eq!(cone.len(), 10);
        let sphere = ball_tris([0.0, 3.0, 0.0], [1.0, 0.8, 1.2], 8, 4);
        assert_eq!(sphere.len(), 8 + 8 * 2 * 2 + 8);
        assert!(faces_out(&sphere, [0.0, 3.0, 0.0]));
    }

    #[test]
    fn copies_repeat_turn_and_mirror() {
        let post = Geometry::Box {
            center: [1.0, 0.5, 0.0],
            size: [0.2, 1.0, 0.2],
        };
        let part = json!({"repeat": {"count": 3, "step": [0, 0, 2]}, "mirror": "x"});
        let copies = placed(part.as_object().expect("part"), post.clone(), [1.0, 0.5, 0.0]).expect("copies");
        let centers: Vec<Point> = copies
            .iter()
            .map(|copy| match copy {
                Geometry::Box { center, .. } => *center,
                Geometry::Tris(_) => [f64::NAN; 3],
            })
            .collect();
        assert_eq!(centers[2], [1.0, 0.5, 4.0]);
        assert_eq!(centers[5], [-1.0, 0.5, 4.0]);
        let ring = json!({"radial": {"count": 4}});
        let turned = placed(ring.as_object().expect("part"), post, [1.0, 0.5, 0.0]).expect("copies");
        let quarter = turned[1].tris()[0][0];
        assert!(quarter[0].abs() < 0.2 && (quarter[2].abs() - 1.0).abs() < 0.2);
        let wrong = json!({"mirror": "w"});
        assert!(placed(wrong.as_object().expect("part"), turned[0].clone(), [0.0; 3]).is_err());
    }
}
