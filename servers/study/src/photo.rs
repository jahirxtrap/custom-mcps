use std::ops::Range;
use std::sync::LazyLock;
use std::thread;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{PixelType, Resizer};
use image::{DynamicImage, ImageReader};
use mozjpeg_rs::{Encoder, Preset, Subsampling};
use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};

use crate::jpeg;

pub const SCREEN_PPI: f64 = 150.0;
const STEPS: &[(f64, u8)] = &[
    (1.0, 88),
    (1.0, 82),
    (1.0, 76),
    (1.0, 70),
    (1.0, 63),
    (0.8, 72),
    (0.8, 63),
    (0.8, 54),
    (0.65, 60),
    (0.65, 50),
    (0.5, 50),
];
const ROUNDS: [Range<usize>; 3] = [0..3, 3..7, 7..11];
const OVERSIZE: f64 = 1.15;
const PHOTO_GAIN: f64 = 0.6;
const WORTH: f64 = 0.92;
const WINDOW: usize = 8;
const STABLE_LUMA: f64 = 6.5025;
const STABLE_CONTRAST: f64 = 58.5225;
const MAX_PIXELS: u64 = 120_000_000;
const MAX_UNPACKED: usize = 512 << 20;
const PNG_EFFORT: u8 = 2;
const CMYK: u8 = 4;
const JPEG_MAGIC: &[u8] = &[0xFF, 0xD8, 0xFF];
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

static POOL: LazyLock<ThreadPool> = LazyLock::new(|| {
    let half = thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).max(1));
    ThreadPoolBuilder::new()
        .num_threads(half)
        .build()
        .expect("a thread pool")
});

pub struct Photo {
    pub data: Vec<u8>,
    pub size: usize,
    pub view: Option<u32>,
    pub png_allowed: bool,
    pub jpeg_allowed: bool,
}

#[derive(Clone)]
pub struct Variant {
    pub data: Vec<u8>,
    pub jpeg: bool,
    pub similarity: f64,
    pub width: u32,
    pub height: u32,
}

pub struct Pixels {
    pub buffer: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub channels: usize,
}

pub fn is_jpeg(data: &[u8]) -> bool {
    data.starts_with(JPEG_MAGIC)
}

pub fn is_png(data: &[u8]) -> bool {
    data.starts_with(PNG_MAGIC)
}

pub fn on_pool<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    POOL.install(work)
}

pub fn reasonable(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && u64::from(width) * u64::from(height) <= MAX_PIXELS
}

pub fn shrink_png(data: &[u8]) -> Option<Vec<u8>> {
    dimensions(data).filter(|(width, height)| reasonable(*width, *height))?;
    let mut options = oxipng::Options::from_preset(PNG_EFFORT);
    options.strip = oxipng::StripChunks::Safe;
    options.max_decompressed_size = Some(MAX_UNPACKED);
    oxipng::optimize_from_memory(data, &options)
        .ok()
        .filter(|packed| packed.len() < data.len())
}

pub fn lossless(data: &[u8]) -> Option<Vec<u8>> {
    if is_jpeg(data) {
        jpeg::repack(data)
    } else if is_png(data) {
        shrink_png(data)
    } else {
        None
    }
}

pub fn dimensions(data: &[u8]) -> Option<(u32, u32)> {
    ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

pub fn open(data: &[u8]) -> Option<Pixels> {
    if is_jpeg(data) && jpeg::channels(data) == Some(CMYK) {
        return None;
    }
    let (width, height) = dimensions(data)?;
    if !reasonable(width, height) {
        return None;
    }
    let decoded = image::load_from_memory(data).ok()?;
    let (buffer, channels) = match decoded {
        DynamicImage::ImageLuma8(gray) => (gray.into_raw(), 1),
        DynamicImage::ImageLuma16(_) => (decoded.into_luma8().into_raw(), 1),
        DynamicImage::ImageRgb8(rgb) => (rgb.into_raw(), 3),
        other if other.color().has_alpha() => {
            let rgba = other.into_rgba8();
            if rgba.pixels().all(|pixel| pixel[3] == u8::MAX) {
                (DynamicImage::ImageRgba8(rgba).into_rgb8().into_raw(), 3)
            } else {
                (rgba.into_raw(), 4)
            }
        }
        other => (other.into_rgb8().into_raw(), 3),
    };
    Some(Pixels {
        buffer,
        width,
        height,
        channels,
    })
}

pub fn resized(source: &Pixels, width: u32, height: u32) -> Option<Pixels> {
    let kind = match source.channels {
        1 => PixelType::U8,
        3 => PixelType::U8x3,
        _ => PixelType::U8x4,
    };
    let from = ImageRef::new(source.width, source.height, &source.buffer, kind).ok()?;
    let mut to = Image::new(width, height, kind);
    Resizer::new().resize(&from, &mut to, None).ok()?;
    Some(Pixels {
        buffer: to.into_vec(),
        width,
        height,
        channels: source.channels,
    })
}

fn luma(source: &Pixels) -> Vec<f64> {
    if source.channels == 1 {
        return source.buffer.iter().map(|value| f64::from(*value)).collect();
    }
    source
        .buffer
        .chunks_exact(source.channels)
        .map(|pixel| f64::from(pixel[0]) * 0.299 + f64::from(pixel[1]) * 0.587 + f64::from(pixel[2]) * 0.114)
        .collect()
}

fn similarity(one: &[f64], other: &[f64], width: usize) -> f64 {
    let height = one.len() / width;
    let (across, down) = (width.min(WINDOW), height.min(WINDOW));
    let count = (across * down) as f64;
    let (mut total, mut windows) = (0.0, 0.0);
    for top in (0..=height - down).step_by(WINDOW) {
        for left in (0..=width - across).step_by(WINDOW) {
            let mut sums = [0.0f64; 5];
            for row in top..top + down {
                let at = row * width + left;
                for (a, b) in one[at..at + across].iter().zip(&other[at..at + across]) {
                    sums[0] += a;
                    sums[1] += b;
                    sums[2] += a * a;
                    sums[3] += b * b;
                    sums[4] += a * b;
                }
            }
            let (mean_a, mean_b) = (sums[0] / count, sums[1] / count);
            let (spread_a, spread_b) = (sums[2] / count - mean_a * mean_a, sums[3] / count - mean_b * mean_b);
            let shared = sums[4] / count - mean_a * mean_b;
            total += ((2.0 * mean_a * mean_b + STABLE_LUMA) * (2.0 * shared + STABLE_CONTRAST))
                / ((mean_a * mean_a + mean_b * mean_b + STABLE_LUMA) * (spread_a + spread_b + STABLE_CONTRAST));
            windows += 1.0;
        }
    }
    total / windows
}

pub fn encoded(source: &Pixels, quality: u8) -> Option<Vec<u8>> {
    let encoder = Encoder::new(Preset::ProgressiveBalanced)
        .quality(quality)
        .subsampling(Subsampling::S420);
    if source.channels == 1 {
        encoder.encode_gray(&source.buffer, source.width, source.height).ok()
    } else {
        encoder.encode_rgb(&source.buffer, source.width, source.height).ok()
    }
}

pub fn png_of(source: &Pixels) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    let mut writer = png::Encoder::new(&mut data, source.width, source.height);
    writer.set_color(match source.channels {
        1 => png::ColorType::Grayscale,
        3 => png::ColorType::Rgb,
        _ => png::ColorType::Rgba,
    });
    writer.set_depth(png::BitDepth::Eight);
    let mut writer = writer.write_header().ok()?;
    writer.write_image_data(&source.buffer).ok()?;
    writer.finish().ok()?;
    Some(shrink_png(&data).unwrap_or(data))
}

fn carried(data: &[u8]) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut at = 2;
    while data.get(at) == Some(&0xFF) {
        let Some(marker) = data.get(at + 1).filter(|marker| (0xC0..0xFF).contains(*marker)) else {
            break;
        };
        if matches!(marker, 0xDA | 0xD9) {
            break;
        }
        let Some(size) = data
            .get(at + 2..at + 4)
            .map(|size| usize::from(size[0]) << 8 | usize::from(size[1]))
        else {
            break;
        };
        let Some(segment) = data.get(at..at + 2 + size.max(2)) else {
            break;
        };
        let body = &segment[4.min(segment.len())..];
        if (*marker == 0xE2 && body.starts_with(b"ICC_PROFILE\0"))
            || (*marker == 0xE1 && body.starts_with(b"Exif\0\0") && turned(&body[6..]))
        {
            kept.extend_from_slice(segment);
        }
        at += 2 + size.max(2);
    }
    kept
}

fn turned(tiff: &[u8]) -> bool {
    let little = tiff.starts_with(b"II");
    let word = |at: usize| {
        tiff.get(at..at + 2).map_or(0, |b| {
            if little {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        })
    };
    let start = tiff.get(4..8).map_or(0, |b| {
        let bytes = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    }) as usize;
    (0..usize::from(word(start))).any(|index| {
        let entry = start + 2 + index * 12;
        word(entry) == 0x0112 && word(entry + 8) > 1
    })
}

fn with_segments(jpeg: Vec<u8>, segments: &[u8]) -> Vec<u8> {
    if segments.is_empty() {
        return jpeg;
    }
    let after = match jpeg.get(2..6) {
        Some([0xFF, 0xE0, high, low]) => 4 + (usize::from(*high) << 8 | usize::from(*low)),
        _ => 2,
    };
    [&jpeg[..after], segments, &jpeg[after..]].concat()
}

fn scaled(source: &Pixels, limit: f64) -> Option<(u32, u32)> {
    let width = f64::from(source.width);
    (width > limit * OVERSIZE && limit >= 1.0).then(|| {
        let height = (f64::from(source.height) * limit / width).round().max(1.0);
        (limit.round() as u32, height as u32)
    })
}

fn shown_width(photo: &Photo, source: &Pixels) -> f64 {
    f64::from(photo.view.unwrap_or(source.width).min(source.width).max(1))
}

fn flat_variant(photo: &Photo, source: &Pixels) -> Option<Variant> {
    let (width, height) = scaled(source, shown_width(photo, source))?;
    let smaller = resized(source, width, height)?;
    Some(Variant {
        data: png_of(&smaller)?,
        jpeg: false,
        similarity: 1.0,
        width,
        height,
    })
}

fn variants(photo: &Photo, steps: Range<usize>) -> Vec<Variant> {
    let Some(source) = open(&photo.data) else {
        return Vec::new();
    };
    let from_jpeg = is_jpeg(&photo.data);
    let segments = if from_jpeg { carried(&photo.data) } else { Vec::new() };
    let first = steps.start == 0;
    let flat = || {
        if first && photo.png_allowed {
            flat_variant(photo, &source).into_iter().collect()
        } else {
            Vec::new()
        }
    };
    if source.channels == 4 || (!from_jpeg && !photo.jpeg_allowed) {
        return flat();
    }
    let view = shown_width(photo, &source);
    let base = match scaled(&source, view) {
        Some((width, height)) => resized(&source, width, height),
        None => None,
    };
    let base = base.as_ref().unwrap_or(&source);
    let reference = luma(base);
    let mut found = Vec::new();
    for (scale, quality) in &STEPS[steps] {
        let smaller = if *scale < 1.0 {
            scaled(base, view * scale).and_then(|(width, height)| resized(base, width, height))
        } else {
            None
        };
        let input = smaller.as_ref().unwrap_or(base);
        let Some(data) = encoded(input, *quality) else { continue };
        let Some(back) = open(&data) else { continue };
        let back = if back.width == base.width {
            Some(back)
        } else {
            resized(&back, base.width, base.height)
        };
        let Some(back) = back else { continue };
        let data = with_segments(data, &segments);
        if first && found.is_empty() && !from_jpeg && data.len() as f64 > photo.size as f64 * PHOTO_GAIN {
            return flat();
        }
        found.push(Variant {
            data,
            jpeg: true,
            similarity: similarity(&reference, &luma(&back), base.width as usize),
            width: input.width,
            height: input.height,
        });
    }
    found
}

pub fn screen(photos: &[Photo]) -> Vec<Option<Variant>> {
    on_pool(|| {
        photos
            .par_iter()
            .map(|photo| {
                variants(photo, 0..1)
                    .into_iter()
                    .next()
                    .filter(|found| (found.data.len() as f64) < photo.size as f64 * WORTH)
            })
            .collect()
    })
}

fn cheapest(photo: &Photo, ladder: &[Variant], floor: f64) -> Option<usize> {
    ladder
        .iter()
        .enumerate()
        .filter(|(_, found)| found.similarity >= floor && found.data.len() < photo.size)
        .min_by_key(|(_, found)| found.data.len())
        .map(|(index, _)| index)
}

fn cost(photos: &[Photo], ladders: &[Vec<Variant>], picks: &[Option<usize>]) -> usize {
    photos
        .iter()
        .zip(ladders)
        .zip(picks)
        .map(|((photo, ladder), pick)| pick.map_or(photo.size, |index| ladder[index].data.len()))
        .sum()
}

fn at_floor(photos: &[Photo], ladders: &[Vec<Variant>], floor: f64) -> Vec<Option<usize>> {
    photos
        .iter()
        .zip(ladders)
        .map(|(photo, ladder)| cheapest(photo, ladder, floor))
        .collect()
}

fn raise(photos: &[Photo], ladders: &[Vec<Variant>], picks: &mut [Option<usize>], budget: usize) {
    let mut spent = cost(photos, ladders, picks);
    let mut order: Vec<usize> = (0..photos.len()).filter(|index| picks[*index].is_some()).collect();
    let level = |index: usize, pick: Option<usize>| pick.map_or(1.0, |at| ladders[index][at].similarity);
    order.sort_by(|a, b| level(*a, picks[*a]).total_cmp(&level(*b, picks[*b])));
    for index in order {
        let Some(now) = picks[index] else { continue };
        let current = &ladders[index][now];
        let better = ladders[index]
            .iter()
            .enumerate()
            .filter(|(_, found)| found.similarity > current.similarity && found.data.len() > current.data.len())
            .filter(|(_, found)| spent - current.data.len() + found.data.len() <= budget)
            .max_by(|(_, a), (_, b)| a.similarity.total_cmp(&b.similarity));
        if let Some((at, found)) = better {
            spent = spent - current.data.len() + found.data.len();
            picks[index] = Some(at);
        }
    }
}

pub fn fit(photos: &[Photo], budget: usize) -> (Vec<Option<Variant>>, bool) {
    let mut ladders: Vec<Vec<Variant>> = photos.iter().map(|_| Vec::new()).collect();
    let mut picks = vec![None; photos.len()];
    let mut reached = false;
    for steps in ROUNDS {
        let added: Vec<Vec<Variant>> = on_pool(|| {
            photos
                .par_iter()
                .zip(&ladders)
                .map(|(photo, ladder)| {
                    let settled = steps.start > 0 && ladder.first().is_none_or(|found| !found.jpeg);
                    if settled {
                        Vec::new()
                    } else {
                        variants(photo, steps.clone())
                    }
                })
                .collect()
        });
        for (ladder, more) in ladders.iter_mut().zip(added) {
            ladder.extend(more);
        }
        picks = at_floor(photos, &ladders, 0.0);
        reached = cost(photos, &ladders, &picks) <= budget;
        if reached {
            break;
        }
    }
    if reached {
        let mut floors: Vec<f64> = ladders.iter().flatten().map(|found| found.similarity).collect();
        floors.push(1.0);
        floors.sort_by(f64::total_cmp);
        let fits =
            floors.partition_point(|floor| cost(photos, &ladders, &at_floor(photos, &ladders, *floor)) <= budget);
        picks = at_floor(photos, &ladders, floors[fits.saturating_sub(1)]);
        raise(photos, &ladders, &mut picks, budget);
    }
    let chosen = ladders
        .into_iter()
        .zip(picks)
        .map(|(mut ladder, pick)| pick.map(|index| ladder.swap_remove(index)))
        .collect();
    (chosen, reached)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(width: u32, height: u32, seed: u32) -> Vec<u8> {
        let buffer: Vec<u8> = (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    let noise = (x.wrapping_mul(2_654_435_761).wrapping_add(y * 40_503 + seed) >> 24) as u8 / 6;
                    let wave = (f64::from(x + seed) / 19.0).sin() * 60.0 + (f64::from(y) / 23.0).cos() * 50.0 + 120.0;
                    [
                        (wave as u8).saturating_add(noise),
                        (wave * 0.8) as u8,
                        (255 * x / width) as u8 / 2 + noise,
                    ]
                })
            })
            .collect();
        encoded(
            &Pixels {
                buffer,
                width,
                height,
                channels: 3,
            },
            93,
        )
        .expect("encodes")
    }

    fn entry(data: Vec<u8>, view: u32) -> Photo {
        Photo {
            size: data.len(),
            data,
            view: Some(view),
            png_allowed: true,
            jpeg_allowed: true,
        }
    }

    #[test]
    fn a_budget_is_met_with_the_best_quality_that_fits() {
        let photos: Vec<Photo> = (0..4).map(|seed| entry(photo(900, 600, seed * 77), 900)).collect();
        let whole: usize = photos.iter().map(|photo| photo.size).sum();
        let mut last = 1.0;
        for share in [0.7, 0.45, 0.3] {
            let budget = (whole as f64 * share) as usize;
            let (chosen, reached) = fit(&photos, budget);
            let sizes = chosen.iter().zip(&photos);
            let spent: usize = sizes
                .map(|(pick, photo)| pick.as_ref().map_or(photo.size, |pick| pick.data.len()))
                .sum();
            assert!(reached && spent <= budget, "{share}: {spent} > {budget}");
            let worst = chosen.iter().flatten().map(|pick| pick.similarity).fold(1.0, f64::min);
            assert!(worst <= last && worst > 0.8, "{share}: {worst} after {last}");
            last = worst;
        }
        assert!(!fit(&photos, 1000).1);
    }

    #[test]
    fn a_photo_larger_than_it_is_shown_is_scaled_to_its_place() {
        let found = screen(&[entry(photo(1200, 800, 5), 400)]);
        let picked = found[0].as_ref().expect("smaller");
        assert_eq!((picked.width, picked.height), (400, 267));
        assert!(picked.similarity > 0.95);
    }

    #[test]
    fn a_flat_png_never_becomes_a_photo() {
        let flat = Pixels {
            buffer: (0..300u32 * 200)
                .flat_map(|at| if at % 300 < 150 { [20, 90, 200] } else { [250, 250, 250] })
                .collect(),
            width: 300,
            height: 200,
            channels: 3,
        };
        let found = screen(&[entry(png_of(&flat).expect("png"), 300)]);
        assert!(found[0].is_none());
        let mut plain = Vec::new();
        let mut writer = png::Encoder::new(&mut plain, 300, 200);
        writer.set_color(png::ColorType::Rgb);
        writer
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&flat.buffer))
            .expect("png");
        let packed = shrink_png(&plain).expect("smaller");
        assert_eq!(open(&packed).expect("opens").buffer, flat.buffer);
    }

    #[test]
    fn the_rotation_of_a_phone_photo_travels_with_it() {
        let upright = photo(320, 200, 1);
        let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        let size = (exif.len() as u16 + 2).to_be_bytes();
        let mut segment = vec![0xFF, 0xE1, size[0], size[1]];
        segment.append(&mut exif);
        let source = with_segments(upright, &segment);
        assert_eq!(carried(&source), segment);
        let found = variants(&entry(source, 200), 0..1);
        assert_eq!(carried(&found[0].data), segment);
    }
}
