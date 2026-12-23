use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use compat::path_text;
use libdeflater::{CompressionLvl, Compressor, DecompressionError, Decompressor};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId, SaveOptions, Stream};
use rayon::prelude::*;

use crate::jpeg;
use crate::photo::{self, Photo, Variant};

type Matrix = [f64; 6];

const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
const POINTS_PER_INCH: f64 = 72.0;
const DEPTH: usize = 8;
const FLATE: &[u8] = b"FlateDecode";
const DCT: &[u8] = b"DCTDecode";
const MODERN: &str = "1.5";
const LEVEL: i32 = 12;
const MAX_STREAM: usize = 256 << 20;
const MAX_FORM: usize = 8 << 20;
const ROW_SLACK: usize = 4096;
const MAX_DRAWING: usize = 512 << 20;
const FORM_COST: usize = 1 << 10;
const MEASURING: Duration = Duration::from_secs(30);
const PACKING: Duration = Duration::from_secs(300);
const MAX_UNPACKED: usize = 4 << 30;
const SHARED_PASSES: usize = 3;
const PNG_PREDICTOR: i64 = 15;
const SAVE_LEVEL: u32 = 9;

#[derive(Clone)]
pub struct Pdf {
    document: Document,
    pages: usize,
}

struct Budget {
    spent: AtomicUsize,
    most: usize,
    started: Instant,
    time: Duration,
}

impl Budget {
    fn new(most: usize, time: Duration) -> Self {
        Self {
            spent: AtomicUsize::new(0),
            most,
            started: Instant::now(),
            time,
        }
    }

    fn left(&self) -> usize {
        if self.started.elapsed() >= self.time {
            return 0;
        }
        self.most.saturating_sub(self.spent.load(Ordering::Relaxed))
    }

    fn spend(&self, size: usize) -> Option<()> {
        let left = self.left();
        self.spent.fetch_add(size, Ordering::Relaxed);
        (size <= left).then_some(())
    }

    fn close(&self) {
        self.spent.fetch_max(self.most, Ordering::Relaxed);
    }
}

fn name<'a>(dict: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    dict.get(key).and_then(Object::as_name).ok()
}

fn follow<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Object> {
    document.dereference(object).ok().map(|(_, found)| found)
}

fn entry<'a>(document: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    follow(document, dict.get(key).ok()?)
}

fn integer(document: &Document, dict: &Dictionary, key: &[u8]) -> Option<i64> {
    entry(document, dict, key)?.as_i64().ok()
}

fn filters(document: &Document, dict: &Dictionary) -> Vec<Vec<u8>> {
    match entry(document, dict, b"Filter") {
        Some(Object::Name(name)) => vec![name.clone()],
        Some(Object::Array(names)) => names
            .iter()
            .filter_map(|item| follow(document, item)?.as_name().ok().map(<[u8]>::to_vec))
            .collect(),
        _ => Vec::new(),
    }
}

fn inflate(data: &[u8], budget: &Budget) -> Option<Vec<u8>> {
    let most = MAX_STREAM.min(budget.left());
    let mut size = data.len().saturating_mul(6).max(1 << 12).min(most);
    loop {
        budget.spend(size)?;
        let mut out = vec![0; size];
        match Decompressor::new().zlib_decompress(data, &mut out) {
            Ok(written) => {
                out.truncate(written);
                return Some(out);
            }
            Err(DecompressionError::InsufficientSpace) if size < most => size = size.saturating_mul(3).min(most),
            Err(_) => return None,
        }
    }
}

fn deflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut packer = Compressor::new(CompressionLvl::new(LEVEL).ok()?);
    let mut out = vec![0; packer.zlib_compress_bound(data.len())];
    let written = packer.zlib_compress(data, &mut out).ok()?;
    out.truncate(written);
    Some(out)
}

fn set_filter(stream: &mut Stream, filter: &[u8], content: Vec<u8>) {
    stream.dict.set("Filter", Object::Name(filter.to_vec()));
    stream.dict.remove(b"DecodeParms");
    stream.set_content(content);
}

fn channels(document: &Document, space: &Object) -> Option<usize> {
    match follow(document, space)? {
        Object::Name(name) => match name.as_slice() {
            b"DeviceGray" | b"G" | b"CalGray" => Some(1),
            b"DeviceRGB" | b"RGB" | b"CalRGB" => Some(3),
            _ => None,
        },
        Object::Array(parts) => match follow(document, parts.first()?)?.as_name().ok()? {
            b"CalGray" => Some(1),
            b"CalRGB" => Some(3),
            b"ICCBased" => {
                let profile = follow(document, parts.get(1)?)?.as_stream().ok()?;
                usize::try_from(integer(document, &profile.dict, b"N")?)
                    .ok()
                    .filter(|count| matches!(count, 1 | 3))
            }
            _ => None,
        },
        _ => None,
    }
}

struct Raster {
    width: u32,
    height: u32,
    channels: usize,
    filters: Vec<Vec<u8>>,
}

fn raster(document: &Document, stream: &Stream) -> Option<Raster> {
    let dict = &stream.dict;
    if name(dict, b"Subtype") != Some(b"Image")
        || dict.has(b"Decode")
        || integer(document, dict, b"BitsPerComponent") != Some(8)
    {
        return None;
    }
    if matches!(entry(document, dict, b"Mask"), Some(Object::Array(_))) {
        return None;
    }
    if let Some(Object::Stream(mask)) = entry(document, dict, b"SMask")
        && mask.dict.has(b"Matte")
    {
        return None;
    }
    let side = |key: &[u8]| u32::try_from(integer(document, dict, key)?).ok();
    let (width, height) = (side(b"Width")?, side(b"Height")?);
    if !photo::reasonable(width, height) {
        return None;
    }
    Some(Raster {
        width,
        height,
        channels: channels(document, dict.get(b"ColorSpace").ok()?)?,
        filters: filters(document, dict),
    })
}

impl Raster {
    fn is_jpeg(&self) -> bool {
        self.filters.len() == 1 && self.filters[0] == DCT
    }

    fn is_raw(&self) -> bool {
        self.filters.is_empty() || (self.filters.len() == 1 && self.filters[0] == FLATE)
    }

    fn pixels(&self, stream: &Stream, budget: &Budget) -> Option<Vec<u8>> {
        let expected = self.width as usize * self.height as usize * self.channels;
        let most = expected + self.height as usize + ROW_SLACK;
        budget.spend(most)?;
        if self.filters.is_empty() {
            return stream.content.get(..expected).map(<[u8]>::to_vec);
        }
        let mut pixels = stream.decompressed_content_with_limit(most).ok()?;
        (pixels.len() >= expected).then(|| {
            pixels.truncate(expected);
            pixels
        })
    }

    fn png(&self, pixels: &[u8]) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let mut writer = png::Encoder::new(&mut data, self.width, self.height);
        writer.set_color(if self.channels == 1 {
            png::ColorType::Grayscale
        } else {
            png::ColorType::Rgb
        });
        writer.set_depth(png::BitDepth::Eight);
        writer.set_compression(png::Compression::Fast);
        writer.write_header().ok()?.write_image_data(pixels).ok()?;
        Some(data)
    }
}

fn filtered(raster: &Raster, pixels: &[u8]) -> Option<Vec<u8>> {
    let mut options = oxipng::Options::from_preset(2);
    options.strip = oxipng::StripChunks::All;
    options.bit_depth_reduction = false;
    options.color_type_reduction = false;
    options.palette_reduction = false;
    options.grayscale_reduction = false;
    let png = oxipng::optimize_from_memory(&raster.png(pixels)?, &options).ok()?;
    let (mut at, mut body) = (8, Vec::new());
    while let Some(head) = png.get(at..at + 8) {
        let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if &head[4..8] == b"IDAT" {
            body.extend_from_slice(png.get(at + 8..at + 8 + size)?);
        }
        at += size + 12;
    }
    Some(body)
}

fn tighten(document: &Document, stream: &Stream, budget: &Budget) -> Option<Stream> {
    let used = filters(document, &stream.dict);
    let mut packed = stream.clone();
    if used.len() == 1 && used[0] == DCT {
        packed.set_content(jpeg::repack(&stream.content)?);
        return Some(packed);
    }
    if !(used.is_empty() || (used.len() == 1 && used[0] == FLATE)) || stream.content.is_empty() {
        return None;
    }
    if used.is_empty() && name(&stream.dict, b"Type") == Some(b"Metadata") {
        return None;
    }
    let plain = if used.is_empty() {
        stream.content.clone()
    } else {
        inflate(&stream.content, budget)?
    };
    let direct = deflate(&plain)?;
    let image = raster(document, stream).filter(Raster::is_raw).and_then(|raster| {
        let body = filtered(&raster, &raster.pixels(stream, budget)?)?;
        Some((raster, body))
    });
    if let Some((raster, body)) = image
        && body.len() < direct.len().min(stream.content.len())
    {
        set_filter(&mut packed, FLATE, body);
        let mut settings = Dictionary::new();
        settings.set("Predictor", PNG_PREDICTOR);
        settings.set("Colors", raster.channels as i64);
        settings.set("BitsPerComponent", 8);
        settings.set("Columns", i64::from(raster.width));
        packed.dict.set("DecodeParms", settings);
        return Some(packed);
    }
    if direct.len() >= stream.content.len() {
        return None;
    }
    packed.dict.set("Filter", Object::Name(FLATE.to_vec()));
    packed.set_content(direct);
    Some(packed)
}

fn redirect(object: &mut Object, moved: &HashMap<ObjectId, ObjectId>) {
    match object {
        Object::Reference(id) => {
            if let Some(target) = moved.get(id) {
                *id = *target;
            }
        }
        Object::Array(items) => items.iter_mut().for_each(|item| redirect(item, moved)),
        Object::Dictionary(dict) => dict.iter_mut().for_each(|(_, item)| redirect(item, moved)),
        Object::Stream(stream) => stream.dict.iter_mut().for_each(|(_, item)| redirect(item, moved)),
        _ => {}
    }
}

fn share_streams(document: &mut Document) {
    for _ in 0..SHARED_PASSES {
        let mut seen: HashMap<(usize, u32, String), Vec<ObjectId>> = HashMap::new();
        let mut moved = HashMap::new();
        for (id, object) in &document.objects {
            let Object::Stream(stream) = object else { continue };
            let key = (
                stream.content.len(),
                libdeflater::crc32(&stream.content),
                format!("{:?}", stream.dict),
            );
            let known = seen.entry(key).or_default();
            let twin = known.iter().find(|other| {
                matches!(document.objects.get(other), Some(Object::Stream(first)) if first.content == stream.content)
            });
            match twin {
                Some(first) => {
                    moved.insert(*id, *first);
                }
                None => known.push(*id),
            }
        }
        if moved.is_empty() {
            return;
        }
        for object in document.objects.values_mut() {
            redirect(object, &moved);
        }
        for id in moved.keys() {
            document.objects.remove(id);
        }
    }
}

fn concat(inner: &Matrix, outer: &Matrix) -> Matrix {
    let [a, b, c, d, e, f] = *inner;
    let [g, h, i, j, k, l] = *outer;
    [
        a * g + b * i,
        a * h + b * j,
        c * g + d * i,
        c * h + d * j,
        e * g + f * i + k,
        e * h + f * j + l,
    ]
}

fn matrix(document: &Document, numbers: &[Object]) -> Option<Matrix> {
    let values: Vec<f64> = numbers
        .iter()
        .filter_map(|number| follow(document, number)?.as_float_f64().ok())
        .collect();
    values.try_into().ok()
}

fn inherited<'a>(document: &'a Document, page: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let mut node = page;
    for _ in 0..64 {
        if let Some(found) = entry(document, node, key) {
            return Some(found);
        }
        node = entry(document, node, b"Parent")?.as_dict().ok()?;
    }
    None
}

fn drawing_of(document: &Document, stream: &Stream, budget: &Budget) -> Option<Vec<u8>> {
    let layers = filters(document, &stream.dict).len();
    budget.spend(layers.saturating_sub(1) * MAX_FORM)?;
    if layers == 0 {
        return (stream.content.len() <= MAX_FORM).then(|| stream.content.clone());
    }
    stream.decompressed_content_with_limit(MAX_FORM).ok()
}

fn page_content(document: &Document, page: ObjectId, budget: &Budget) -> Option<Vec<u8>> {
    let mut whole = Vec::new();
    for part in document.get_page_contents(page) {
        let Some(stream) = document.get_object(part).ok().and_then(|part| part.as_stream().ok()) else {
            continue;
        };
        let content = drawing_of(document, stream, budget)?;
        budget.spend(content.len().max(FORM_COST))?;
        if whole.len() + content.len() > MAX_FORM {
            return None;
        }
        whole.extend_from_slice(&content);
        whole.push(b'\n');
    }
    Some(whole)
}

fn place(
    document: &Document,
    content: &[u8],
    resources: Option<&Dictionary>,
    start: Matrix,
    (depth, budget): (usize, &Budget),
    found: &mut HashMap<ObjectId, f64>,
) {
    if budget.spend(content.len().max(FORM_COST)).is_none() {
        return;
    }
    let Some(objects) = resources
        .and_then(|resources| entry(document, resources, b"XObject"))
        .and_then(|objects| objects.as_dict().ok())
    else {
        return;
    };
    let Ok(decoded) = Content::decode(content) else { return };
    let (mut now, mut saved) = (start, Vec::new());
    for operation in &decoded.operations {
        match operation.operator.as_str() {
            "q" => saved.push(now),
            "Q" => now = saved.pop().unwrap_or(start),
            "cm" => {
                if let Some(change) = matrix(document, &operation.operands) {
                    now = concat(&change, &now);
                }
            }
            "Do" => {
                let target = operation
                    .operands
                    .first()
                    .and_then(|name| name.as_name().ok())
                    .and_then(|name| objects.get(name).ok());
                let Some((Some(id), Object::Stream(stream))) =
                    target.and_then(|target| document.dereference(target).ok())
                else {
                    continue;
                };
                if name(&stream.dict, b"Subtype") == Some(b"Image") {
                    let width = now[0].hypot(now[1]) / POINTS_PER_INCH;
                    let widest = found.entry(id).or_insert(0.0);
                    *widest = widest.max(width);
                } else if budget.left() == 0 {
                    return;
                } else if depth < DEPTH {
                    let own = entry(document, &stream.dict, b"Matrix")
                        .and_then(|own| own.as_array().ok())
                        .and_then(|own| matrix(document, own))
                        .unwrap_or(IDENTITY);
                    let inner = entry(document, &stream.dict, b"Resources")
                        .and_then(|inner| inner.as_dict().ok())
                        .or(resources);
                    let Some(content) = drawing_of(document, stream, budget) else {
                        return budget.close();
                    };
                    place(
                        document,
                        &content,
                        inner,
                        concat(&own, &now),
                        (depth + 1, budget),
                        found,
                    );
                }
            }
            _ => {}
        }
    }
}

impl Pdf {
    pub fn open(path: &Path) -> Result<Self, String> {
        let shown = path_text(path);
        let mut document = Document::load(path).map_err(|error| format!("{shown}: {error}"))?;
        if document.is_encrypted() || document.was_encrypted() {
            return Err(format!(
                "{shown} is protected; compressing it would drop its protection"
            ));
        }
        let signed = document.objects.values().any(|object| {
            object
                .as_dict()
                .is_ok_and(|dict| dict.has(b"ByteRange") && dict.has(b"Contents"))
        });
        if signed {
            return Err(format!(
                "{shown} is digitally signed; compressing it would break the signature"
            ));
        }
        let pages = document.get_pages().len();
        if pages == 0 {
            return Err(format!("{shown} has no readable pages"));
        }
        document.prune_objects();
        Ok(Self { document, pages })
    }

    pub fn tidy(&mut self) {
        let document = &self.document;
        let budget = Budget::new(MAX_UNPACKED, PACKING);
        let tightened: Vec<(ObjectId, Stream)> = photo::on_pool(|| {
            document
                .objects
                .par_iter()
                .filter_map(|(id, object)| {
                    let stream = object.as_stream().ok()?;
                    budget.spend(FORM_COST)?;
                    tighten(document, stream, &budget)
                        .filter(|packed| packed.content.len() < stream.content.len())
                        .map(|packed| (*id, packed))
                })
                .collect()
        });
        for (id, stream) in tightened {
            self.document.objects.insert(id, Object::Stream(stream));
        }
        share_streams(&mut self.document);
    }

    fn shown_widths(&self) -> HashMap<ObjectId, f64> {
        let document = &self.document;
        let pages: Vec<ObjectId> = document.get_pages().into_values().collect();
        let budget = Budget::new(MAX_DRAWING, MEASURING);
        let parts: Vec<HashMap<ObjectId, f64>> = photo::on_pool(|| {
            pages
                .par_iter()
                .map(|id| {
                    let mut found = HashMap::new();
                    if let Ok(page) = document.get_dictionary(*id) {
                        let Some(content) = page_content(document, *id, &budget) else {
                            budget.close();
                            return found;
                        };
                        let resources =
                            inherited(document, page, b"Resources").and_then(|resources| resources.as_dict().ok());
                        let unit = entry(document, page, b"UserUnit").and_then(|unit| unit.as_float_f64().ok());
                        let unit = unit.unwrap_or(1.0);
                        let start = [unit, 0.0, 0.0, unit, 0.0, 0.0];
                        place(document, &content, resources, start, (0, &budget), &mut found);
                    }
                    found
                })
                .collect()
        });
        let mut widest: HashMap<ObjectId, f64> = HashMap::new();
        if budget.left() == 0 {
            return widest;
        }
        for (id, width) in parts.into_iter().flatten() {
            let known = widest.entry(id).or_insert(0.0);
            *known = known.max(width);
        }
        widest
    }

    pub fn photos(&self) -> Vec<(ObjectId, Photo)> {
        let widths = self.shown_widths();
        let document = &self.document;
        let budget = Budget::new(MAX_UNPACKED, PACKING);
        photo::on_pool(|| {
            document
                .objects
                .par_iter()
                .filter_map(|(id, object)| {
                    let stream = object.as_stream().ok()?;
                    let raster = raster(document, stream)?;
                    let data = if raster.is_jpeg() {
                        let matches = jpeg::channels(&stream.content).map(usize::from) == Some(raster.channels);
                        matches.then(|| stream.content.clone())?
                    } else if raster.is_raw() {
                        raster.png(&raster.pixels(stream, &budget)?)?
                    } else {
                        return None;
                    };
                    let entry = Photo {
                        size: stream.content.len(),
                        data,
                        view: widths.get(id).map(|inches| (inches * photo::SCREEN_PPI).ceil() as u32),
                        png_allowed: false,
                        jpeg_allowed: true,
                    };
                    Some((*id, entry))
                })
                .collect()
        })
    }

    pub fn put(&mut self, id: ObjectId, chosen: &Variant) {
        if let Some(Object::Stream(stream)) = self.document.objects.get_mut(&id) {
            set_filter(stream, DCT, chosen.data.clone());
            stream.dict.set("Width", i64::from(chosen.width));
            stream.dict.set("Height", i64::from(chosen.height));
            stream.dict.set("BitsPerComponent", 8);
        }
    }

    pub fn write(&self) -> Result<Vec<u8>, String> {
        let mut document = self.document.clone();
        if document.version.as_str() < MODERN {
            document.version = MODERN.into();
        }
        let options = SaveOptions::builder()
            .use_object_streams(true)
            .use_xref_streams(true)
            .compression_level(SAVE_LEVEL)
            .build();
        let mut out = Vec::new();
        document
            .save_with_options(&mut out, options)
            .map_err(|error| error.to_string())?;
        let back = Document::load_mem(&out).map_err(|error| format!("the result does not open: {error}"))?;
        if back.get_pages().len() != self.pages {
            return Err("the result lost pages".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices_combine_and_streams_survive_a_round_trip() {
        let shrink = [0.5, 0.0, 0.0, 0.5, 0.0, 0.0];
        let placed = [400.0, 0.0, 0.0, 300.0, 20.0, 40.0];
        assert_eq!(concat(&placed, &shrink), [200.0, 0.0, 0.0, 150.0, 10.0, 20.0]);
        let plain = b"0 0 m 10 10 l S\n".repeat(500);
        let packed = deflate(&plain).expect("packs");
        assert!(packed.len() < plain.len() / 20);
        assert_eq!(inflate(&packed, &Budget::new(1 << 20, MEASURING)), Some(plain));
    }

    #[test]
    fn a_stream_that_unpacks_past_the_budget_is_left_alone() {
        let bomb = deflate(&vec![0; 8 << 20]).expect("packs");
        let budget = Budget::new(1 << 20, MEASURING);
        assert_eq!(inflate(&bomb, &budget), None);
        assert_eq!(budget.left(), 0);
    }

    #[test]
    fn a_form_that_draws_itself_stops_at_the_budget() {
        let mut document = Document::with_version("1.5");
        let form = document.new_object_id();
        let mut names = Dictionary::new();
        names.set("Fm", Object::Reference(form));
        let mut resources = Dictionary::new();
        resources.set("XObject", names);
        let mut dict = Dictionary::new();
        dict.set("Subtype", Object::Name(b"Form".to_vec()));
        dict.set("Resources", resources.clone());
        let drawing = b"/Fm Do ".repeat(50);
        document
            .objects
            .insert(form, Object::Stream(Stream::new(dict, drawing.clone())));
        let budget = Budget::new(200 * FORM_COST, MEASURING);
        let mut found = HashMap::new();
        place(
            &document,
            &drawing,
            Some(&resources),
            IDENTITY,
            (0, &budget),
            &mut found,
        );
        assert_eq!((budget.left(), found.len()), (0, 0));
        assert!(budget.spent.load(Ordering::Relaxed) < 300 * FORM_COST);
    }

    fn left_after_drawing(filter: Object, content: Vec<u8>, times: usize) -> usize {
        let mut document = Document::with_version("1.5");
        let form = document.new_object_id();
        let mut dict = Dictionary::new();
        dict.set("Subtype", Object::Name(b"Form".to_vec()));
        dict.set("Filter", filter);
        document
            .objects
            .insert(form, Object::Stream(Stream::new(dict, content)));
        let mut names = Dictionary::new();
        names.set("Fm", Object::Reference(form));
        let mut resources = Dictionary::new();
        resources.set("XObject", names);
        let budget = Budget::new(MAX_DRAWING, MEASURING);
        let (drawing, mut found) = (b"/Fm Do ".repeat(times), HashMap::new());
        place(
            &document,
            &drawing,
            Some(&resources),
            IDENTITY,
            (0, &budget),
            &mut found,
        );
        budget.left()
    }

    #[test]
    fn a_form_that_does_not_unpack_ends_the_measuring() {
        let flate = || Object::Name(FLATE.to_vec());
        let bomb = deflate(&vec![b' '; MAX_FORM * 2]).expect("packs");
        assert_eq!(left_after_drawing(flate(), bomb, 1000), 0);
        let layered = Object::Array(vec![flate(), flate()]);
        let twice = deflate(&deflate(b"q Q").expect("packs")).expect("packs");
        assert_eq!(left_after_drawing(layered, twice, 100), 0);
        assert!(left_after_drawing(flate(), deflate(b"q Q").expect("packs"), 100) > MAX_DRAWING / 2);
    }

    #[test]
    fn a_page_that_repeats_a_broken_stream_is_not_measured() {
        let mut document = Document::with_version("1.5");
        let mut settings = Dictionary::new();
        settings.set("Predictor", PNG_PREDICTOR);
        settings.set("Columns", 7);
        let mut dict = Dictionary::new();
        dict.set("Filter", Object::Name(FLATE.to_vec()));
        dict.set("DecodeParms", settings);
        let packed = deflate(&vec![9; 100_000]).expect("packs");
        let part = document.add_object(Stream::new(dict, packed));
        let mut page = Dictionary::new();
        page.set("Contents", vec![Object::Reference(part); 500]);
        let page = document.add_object(page);
        assert_eq!(
            page_content(&document, page, &Budget::new(MAX_DRAWING, MEASURING)),
            None
        );
        assert_eq!(Budget::new(MAX_DRAWING, Duration::ZERO).spend(1), None);
    }

    #[test]
    fn an_image_unpacks_only_to_its_declared_size() {
        let raster = Raster {
            width: 10,
            height: 10,
            channels: 1,
            filters: vec![FLATE.to_vec()],
        };
        let packed = |size: usize| {
            let mut dict = Dictionary::new();
            dict.set("Filter", Object::Name(FLATE.to_vec()));
            Stream::new(dict, deflate(&vec![7; size]).expect("packs"))
        };
        let budget = Budget::new(1 << 20, MEASURING);
        assert_eq!(raster.pixels(&packed(101), &budget), Some(vec![7; 100]));
        assert_eq!(raster.pixels(&packed(4 << 20), &budget), None);
        assert_eq!(raster.pixels(&packed(99), &budget), None);
        assert_eq!(budget.spent.load(Ordering::Relaxed), 3 * (110 + ROW_SLACK));
    }

    #[test]
    fn an_image_of_impossible_size_is_not_read() {
        let mut dict = Dictionary::new();
        for (key, value) in [
            ("Width", i64::from(u32::MAX)),
            ("Height", i64::from(u32::MAX)),
            ("BitsPerComponent", 8),
        ] {
            dict.set(key, value);
        }
        dict.set("Subtype", Object::Name(b"Image".to_vec()));
        dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        assert!(raster(&Document::with_version("1.5"), &Stream::new(dict, vec![0; 64])).is_none());
    }
}
