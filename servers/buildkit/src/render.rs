use image::{Rgba, RgbaImage};

use crate::compile::{Color, Prim, py_max, py_min};

pub const SIZE: u32 = 320;
const MARGIN: f64 = 16.0;
const AZIMUTH: f64 = 45.0;
const ELEVATION: f64 = 30.0;
const LIGHT: Vector = [-0.5, 0.85, 0.4];
const UP: Vector = [0.0, 1.0, 0.0];
const FALLBACK_RIGHT: Vector = [1.0, 0.0, 0.0];
const DEGENERATE: f64 = 1e-6;
const FLAT: f64 = 1e-9;
const MIN_SPAN: f64 = 1e-3;
const INSIDE: f64 = -1e-4;
const AMBIENT: f64 = 0.35;
const DIFFUSE: f64 = 0.65;
const CHANNEL_MAX: f64 = 255.0;
const OPAQUE: u8 = 255;
const BOX_FACES: [([usize; 4], Vector); 6] = [
    ([4, 5, 6, 7], [0.0, 0.0, 1.0]),
    ([0, 1, 2, 3], [0.0, 0.0, -1.0]),
    ([0, 3, 7, 4], [-1.0, 0.0, 0.0]),
    ([1, 2, 6, 5], [1.0, 0.0, 0.0]),
    ([2, 3, 7, 6], [0.0, 1.0, 0.0]),
    ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
];
const BOX_SIGNS: [Vector; 8] = [
    [-1.0, -1.0, -1.0],
    [1.0, -1.0, -1.0],
    [1.0, 1.0, -1.0],
    [-1.0, 1.0, -1.0],
    [-1.0, -1.0, 1.0],
    [1.0, -1.0, 1.0],
    [1.0, 1.0, 1.0],
    [-1.0, 1.0, 1.0],
];

type Vector = [f64; 3];

struct Face {
    verts: Vec<Vector>,
    color: Color,
    normal: Vector,
}

struct Canvas {
    depth: Vec<f64>,
    color: Vec<Option<[u8; 3]>>,
}

fn dot(a: &Vector, b: &Vector) -> f64 {
    a[2].mul_add(b[2], a[1].mul_add(b[1], a[0] * b[0]))
}

fn norm(a: &Vector) -> f64 {
    dot(a, a).sqrt()
}

fn divide(a: Vector, by: f64) -> Vector {
    a.map(|value| value / by)
}

fn minus(a: &Vector, b: &Vector) -> Vector {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: &Vector, b: &Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn camera() -> (Vector, Vector, Vector) {
    let (azimuth, elevation) = (AZIMUTH.to_radians(), ELEVATION.to_radians());
    let forward = [
        azimuth.sin() * elevation.cos(),
        elevation.sin(),
        azimuth.cos() * elevation.cos(),
    ];
    let forward = divide(forward, norm(&forward));
    let mut right = cross(&UP, &forward);
    if norm(&right) < DEGENERATE {
        right = FALLBACK_RIGHT;
    }
    let right = divide(right, norm(&right));
    let up = cross(&forward, &right);
    (forward, right, divide(up, norm(&up)))
}

fn vertex(coords: &[f64]) -> Result<Vector, String> {
    coords
        .try_into()
        .map_err(|_| format!("a vertex needs 3 coordinates, got {}", coords.len()))
}

fn faces(prims: &[Prim]) -> Result<Vec<Face>, String> {
    let mut out = Vec::new();
    for prim in prims {
        match prim {
            Prim::Tri { verts, color } => {
                let verts = verts
                    .iter()
                    .map(|coords| vertex(coords))
                    .collect::<Result<Vec<_>, _>>()?;
                let normal = cross(&minus(&verts[1], &verts[0]), &minus(&verts[2], &verts[0]));
                let length = norm(&normal);
                let normal = if length > FLAT { divide(normal, length) } else { UP };
                out.push(Face {
                    verts,
                    color: *color,
                    normal,
                });
            }
            Prim::Box { center, size, color } => {
                let half = size.map(|side| side / 2.0);
                let corners = BOX_SIGNS.map(|signs| [0, 1, 2].map(|axis| center[axis] + signs[axis] * half[axis]));
                for (indices, normal) in BOX_FACES {
                    out.push(Face {
                        verts: indices.iter().map(|index| corners[*index]).collect(),
                        color: *color,
                        normal,
                    });
                }
            }
        }
    }
    Ok(out)
}

fn whole(value: f64) -> Result<i64, String> {
    if value.is_nan() {
        return Err("cannot convert float NaN to integer".into());
    }
    if value.is_infinite() {
        return Err("cannot convert float infinity to integer".into());
    }
    Ok(value as i64)
}

fn raster(canvas: &mut Canvas, a: &Vector, b: &Vector, c: &Vector, color: [u8; 3]) -> Result<(), String> {
    let last = i64::from(SIZE) - 1;
    let min_x = whole(py_min(py_min(a[0], b[0]), c[0]).floor())?.max(0);
    let max_x = whole(py_max(py_max(a[0], b[0]), c[0]).ceil())?.min(last);
    let min_y = whole(py_min(py_min(a[1], b[1]), c[1]).floor())?.max(0);
    let max_y = whole(py_max(py_max(a[1], b[1]), c[1]).ceil())?.min(last);
    if min_x > max_x || min_y > max_y {
        return Ok(());
    }
    let denom = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    if denom.abs() < FLAT {
        return Ok(());
    }
    for y in min_y..=max_y {
        let py = y as f64 + 0.5;
        for x in min_x..=max_x {
            let px = x as f64 + 0.5;
            let w0 = ((b[1] - c[1]) * (px - c[0]) + (c[0] - b[0]) * (py - c[1])) / denom;
            let w1 = ((c[1] - a[1]) * (px - c[0]) + (a[0] - c[0]) * (py - c[1])) / denom;
            let w2 = 1.0 - w0 - w1;
            if w0 < INSIDE || w1 < INSIDE || w2 < INSIDE {
                continue;
            }
            let depth = w0 * a[2] + w1 * b[2] + w2 * c[2];
            let slot = (y * i64::from(SIZE) + x) as usize;
            if depth > canvas.depth[slot] {
                canvas.depth[slot] = depth;
                canvas.color[slot] = Some(color);
            }
        }
    }
    Ok(())
}

fn extent(values: &[f64]) -> (f64, f64) {
    let low = values.iter().copied().reduce(py_min).unwrap_or_default();
    let high = values.iter().copied().reduce(py_max).unwrap_or_default();
    (low, high)
}

pub fn render(prims: &[Prim], silhouette: bool) -> Result<RgbaImage, String> {
    let (forward, right, up) = camera();
    let light = divide(LIGHT, norm(&LIGHT));
    let mut projected = Vec::new();
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for face in faces(prims)? {
        let points: Vec<Vector> = face
            .verts
            .iter()
            .map(|point| [dot(point, &right), dot(point, &up), dot(point, &forward)])
            .collect();
        let facing = if dot(&face.normal, &forward) >= 0.0 {
            face.normal
        } else {
            face.normal.map(|value| -value)
        };
        let shade = AMBIENT + DIFFUSE * py_max(0.0, dot(&facing, &light));
        let shaded = if silhouette {
            [0; 3]
        } else {
            face.color
                .map(|channel| (channel as f64 * shade).trunc().clamp(0.0, CHANNEL_MAX) as u8)
        };
        xs.extend(points.iter().map(|point| point[0]));
        ys.extend(points.iter().map(|point| point[1]));
        projected.push((points, shaded));
    }
    if xs.is_empty() {
        return Ok(RgbaImage::new(SIZE, SIZE));
    }
    let ((low_x, high_x), (low_y, high_y)) = (extent(&xs), extent(&ys));
    let span = py_max(py_max(high_x - low_x, high_y - low_y), MIN_SPAN);
    let scale = (f64::from(SIZE) - 2.0 * MARGIN) / span;
    let (center_x, center_y) = ((low_x + high_x) / 2.0, (low_y + high_y) / 2.0);
    let middle = f64::from(SIZE) / 2.0;
    let screen = |point: &Vector| {
        [
            middle + (point[0] - center_x) * scale,
            middle - (point[1] - center_y) * scale,
            point[2],
        ]
    };
    let cells = (SIZE * SIZE) as usize;
    let mut canvas = Canvas {
        depth: vec![f64::NEG_INFINITY; cells],
        color: vec![None; cells],
    };
    for (points, shaded) in &projected {
        let corners: Vec<Vector> = points.iter().map(screen).collect();
        for index in 1..corners.len().saturating_sub(1) {
            raster(&mut canvas, &corners[0], &corners[index], &corners[index + 1], *shaded)?;
        }
    }
    Ok(RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        match canvas.color[(y * SIZE + x) as usize] {
            Some([red, green, blue]) => Rgba([red, green, blue, OPAQUE]),
            None => Rgba([0; 4]),
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_fuses_like_openblas() {
        let a = [0.1, 0.2, 0.3];
        let b = [0.7, -0.4, 0.9];
        assert_eq!(dot(&a, &b), 0.3f64.mul_add(0.9, 0.2f64.mul_add(-0.4, 0.1 * 0.7)));
    }

    #[test]
    fn an_empty_scene_is_transparent_and_a_box_is_drawn() {
        assert!(render(&[], false).expect("empty").pixels().all(|pixel| pixel[3] == 0));
        let cube = Prim::Box {
            center: [0.0; 3],
            size: [1.0; 3],
            color: [200, 100, 50],
        };
        let picture = render(&[cube], true).expect("cube");
        assert_eq!(*picture.get_pixel(SIZE / 2, SIZE / 2), Rgba([0, 0, 0, OPAQUE]));
        assert_eq!(picture.get_pixel(0, 0)[3], 0);
    }
}
