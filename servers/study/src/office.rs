use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use compat::path_text;
use roxmltree::{Document, Node};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::photo::{self, Photo, Variant};

pub const EMU_PER_INCH: f64 = 914_400.0;
pub const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const MIMETYPE: &str = "mimetype";
const SIGNATURES: [&str; 2] = ["_xmlsignatures/", "META-INF/documentsignatures.xml"];
const MEDIA: [&str; 2] = ["/media/", "Pictures/"];
const MASTER: &str = "ppt/slideMasters/slideMaster1.xml";
const BODY: &str = "word/document.xml";
const MAX_UNPACKED: u64 = 2 << 30;
const BEST: i64 = 9;
const CROP_UNITS: f64 = 100_000.0;
const DEFAULT_WIDTH: f64 = 13.333;
const UNITS: [(&str, f64); 5] = [("cm", 2.54), ("mm", 25.4), ("in", 1.0), ("pt", 72.0), ("px", 96.0)];

#[derive(Clone)]
pub struct Part {
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct Package {
    pub parts: Vec<Part>,
}

impl Package {
    pub fn open(path: &Path) -> Result<Self, String> {
        let name = path_text(path);
        let file = File::open(path).map_err(|error| format!("{name}: {error}"))?;
        let mut archive = ZipArchive::new(file).map_err(|_| {
            format!(
                "{name} is not a modern Office file: an old .ppt or .doc, or one with a password. Save it as .pptx or \
                .docx first"
            )
        })?;
        let mut parts = Vec::new();
        let mut unpacked = 0u64;
        for index in 0..archive.len() {
            let entry = archive.by_index(index).map_err(|error| format!("{name}: {error}"))?;
            if entry.is_dir() {
                continue;
            }
            let inner = entry.name().map_err(|error| format!("{name}: {error}"))?.into_owned();
            let mut data = Vec::new();
            entry
                .take(MAX_UNPACKED + 1 - unpacked)
                .read_to_end(&mut data)
                .map_err(|error| format!("{name}: {error}"))?;
            unpacked += data.len() as u64;
            if unpacked > MAX_UNPACKED {
                return Err(format!("{name} unpacks to more than 2 GB"));
            }
            parts.push(Part { name: inner, data });
        }
        Ok(Self { parts })
    }

    fn find(&self, name: &str) -> Option<&Part> {
        self.parts.iter().find(|part| part.name == name)
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.find(name).and_then(|part| std::str::from_utf8(&part.data).ok())
    }

    pub fn has(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub fn signed(&self) -> bool {
        self.parts
            .iter()
            .any(|part| SIGNATURES.iter().any(|mark| part.name.starts_with(mark)))
    }

    pub fn targets(&self, part: &str) -> HashMap<String, String> {
        let (folder, name) = part.rsplit_once('/').unwrap_or(("", part));
        let relations = if folder.is_empty() {
            format!("_rels/{name}.rels")
        } else {
            format!("{folder}/_rels/{name}.rels")
        };
        let Some(document) = self.text(&relations).and_then(|text| Document::parse(text).ok()) else {
            return HashMap::new();
        };
        document
            .descendants()
            .filter(|node| node.has_tag_name("Relationship") || node.tag_name().name() == "Relationship")
            .filter(|node| node.attribute("TargetMode") != Some("External"))
            .filter_map(|node| {
                let target = resolve(folder, node.attribute("Target")?);
                Some((node.attribute("Id")?.to_string(), target))
            })
            .collect()
    }

    pub fn theme(&self) -> HashMap<String, String> {
        let theme = [MASTER, BODY]
            .iter()
            .flat_map(|part| self.targets(part).into_values())
            .find(|target| target.contains("/theme/"));
        let Some(document) = theme
            .and_then(|name| self.text(&name))
            .and_then(|text| Document::parse(text).ok())
        else {
            return HashMap::new();
        };
        let scheme = document
            .descendants()
            .find(|node| node.tag_name().name() == "clrScheme");
        scheme
            .iter()
            .flat_map(Node::children)
            .filter_map(|node| {
                let color = node.first_element_child()?;
                let value = color.attribute("lastClr").or_else(|| color.attribute("val"))?;
                Some((node.tag_name().name().to_string(), value.to_string()))
            })
            .collect()
    }

    pub fn background(&self, theme: &HashMap<String, String>) -> Option<String> {
        let document = Document::parse(self.text(MASTER)?).ok()?;
        let named = |name: &str| document.descendants().find(|node| node.tag_name().name() == name);
        let color = named("bg")?
            .descendants()
            .find(|node| matches!(node.tag_name().name(), "srgbClr" | "schemeClr"))?;
        let value = color.attribute("val")?;
        if color.tag_name().name() == "srgbClr" {
            return Some(value.to_string());
        }
        let mapped = named("clrMap").and_then(|map| map.attribute(value)).unwrap_or(value);
        theme.get(mapped).cloned()
    }

    fn slide_width(&self) -> Option<f64> {
        let document = Document::parse(self.text("ppt/presentation.xml")?).ok()?;
        let size = document
            .descendants()
            .find(|node| node.tag_name().name() == "sldSz")?
            .attribute("cx")?;
        Some(size.parse::<f64>().ok()? / EMU_PER_INCH)
    }

    fn shown_widths(&self) -> HashMap<String, f64> {
        let page = self.slide_width().unwrap_or(DEFAULT_WIDTH);
        let mut found: HashMap<String, f64> = HashMap::new();
        for part in self.parts.iter().filter(|part| part.name.ends_with(".xml")) {
            let Some(document) = std::str::from_utf8(&part.data)
                .ok()
                .and_then(|text| Document::parse(text).ok())
            else {
                continue;
            };
            let targets = self.targets(&part.name);
            for node in document.descendants().filter(Node::is_element) {
                let shown = if node.tag_name().name() == "blip" {
                    node.attribute((RELATIONS, "embed"))
                        .and_then(|id| targets.get(id).cloned())
                        .map(|media| (media, office_width(node, page).unwrap_or(page)))
                } else if node.tag_name().name() == "image" {
                    node.attribute((XLINK, "href"))
                        .map(|media| (media.to_string(), frame_width(node).unwrap_or(page)))
                } else {
                    None
                };
                if let Some((media, width)) = shown {
                    let widest = found.entry(media).or_insert(0.0);
                    *widest = widest.max(width);
                }
            }
        }
        found
    }

    pub fn photos(&self) -> Vec<(usize, Photo)> {
        let widths = self.shown_widths();
        let office = self.has(CONTENT_TYPES);
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, part)| MEDIA.iter().any(|mark| part.name.contains(mark)))
            .filter(|(_, part)| photo::is_jpeg(&part.data) || photo::is_png(&part.data))
            .map(|(index, part)| {
                let view = widths
                    .get(&part.name)
                    .map(|inches| (inches * photo::SCREEN_PPI).ceil() as u32);
                let entry = Photo {
                    size: part.data.len(),
                    data: part.data.clone(),
                    view,
                    png_allowed: true,
                    jpeg_allowed: office,
                };
                (index, entry)
            })
            .collect()
    }

    pub fn put(&mut self, index: usize, chosen: &Variant) {
        let was_png = photo::is_png(&self.parts[index].data);
        self.parts[index].data.clone_from(&chosen.data);
        if !(chosen.jpeg && was_png) {
            return;
        }
        let old = self.parts[index].name.clone();
        let (folder, file) = old.rsplit_once('/').unwrap_or(("", &old));
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let mut renamed = format!("{stem}.jpg");
        let mut attempt = 1;
        while self.has(&format!("{folder}/{renamed}")) {
            attempt += 1;
            renamed = format!("{stem}-{attempt}.jpg");
        }
        for part in self.parts.iter_mut().filter(|part| part.name.ends_with(".rels")) {
            let Ok(text) = std::str::from_utf8(&part.data) else {
                continue;
            };
            if text.contains(file) {
                let swapped = ["\"", "'"].iter().fold(text.to_string(), |text, quote| {
                    text.replace(&format!("/{file}{quote}"), &format!("/{renamed}{quote}"))
                });
                part.data = swapped.into_bytes();
            }
        }
        let new = format!("{folder}/{renamed}");
        if let Some(types) = self.parts.iter_mut().find(|part| part.name == CONTENT_TYPES) {
            let text = String::from_utf8_lossy(&types.data).replace(&format!("/{old}\""), &format!("/{new}\""));
            types.data = with_jpg(text).into_bytes();
        }
        self.parts[index].name = new;
    }

    pub fn write(&self) -> Result<Vec<u8>, String> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let fail = |error: zip::result::ZipError| error.to_string();
        let packed = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(BEST));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for part in &self.parts {
            let ready = part.name == MIMETYPE || photo::is_jpeg(&part.data) || photo::is_png(&part.data);
            writer
                .start_file(part.name.as_str(), if ready { stored } else { packed })
                .map_err(fail)?;
            writer.write_all(&part.data).map_err(|error| error.to_string())?;
        }
        Ok(writer.finish().map_err(fail)?.into_inner())
    }
}

fn with_jpg(types: String) -> String {
    if types.contains("Extension=\"jpg\"") {
        return types;
    }
    let Some(root) = types.find("<Types") else {
        return types;
    };
    let Some(end) = types[root..].find('>') else {
        return types;
    };
    let at = root + end + 1;
    format!(
        "{}<Default Extension=\"jpg\" ContentType=\"image/jpeg\"/>{}",
        &types[..at],
        &types[at..]
    )
}

fn resolve(folder: &str, target: &str) -> String {
    if let Some(rooted) = target.strip_prefix('/') {
        return rooted.to_string();
    }
    let mut pieces: Vec<&str> = folder.split('/').filter(|piece| !piece.is_empty()).collect();
    for piece in target.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                pieces.pop();
            }
            other => pieces.push(other),
        }
    }
    pieces.join("/")
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|child| child.tag_name().name() == name)
}

fn number(node: Node, name: &str) -> Option<f64> {
    node.attribute(name)?.parse().ok()
}

fn box_width(owner: Node) -> Option<f64> {
    let frame = child(child(owner, "spPr")?, "xfrm")?;
    number(child(frame, "ext")?, "cx")
}

fn office_width(blip: Node, page: f64) -> Option<f64> {
    let crop = blip.parent().and_then(|fill| child(fill, "srcRect"));
    let edge = |name: &str| crop.and_then(|crop| number(crop, name)).unwrap_or(0.0) / CROP_UNITS;
    let visible = (1.0 - edge("l") - edge("r")).clamp(0.05, 1.0);
    let mut scale = 1.0;
    let mut own = None;
    for owner in blip.ancestors().skip(1) {
        match owner.tag_name().name() {
            "bg" => return Some(page / visible),
            "inline" | "anchor" => own = child(owner, "extent").and_then(|extent| number(extent, "cx")),
            "pic" | "sp" if own.is_none() => own = box_width(owner),
            "grpSp" => {
                let frame = child(owner, "grpSpPr").and_then(|group| child(group, "xfrm"));
                let wide = |name: &str| {
                    frame
                        .and_then(|frame| child(frame, name))
                        .and_then(|ext| number(ext, "cx"))
                };
                if let (Some(outer), Some(inner)) = (wide("ext"), wide("chExt"))
                    && inner > 0.0
                {
                    scale *= outer / inner;
                }
            }
            _ => {}
        }
    }
    own.map(|width| width * scale / EMU_PER_INCH / visible)
}

fn frame_width(image: Node) -> Option<f64> {
    let frame = image.ancestors().find(|node| node.tag_name().name() == "frame")?;
    let width = frame
        .attributes()
        .find(|attribute| attribute.name() == "width")?
        .value();
    UNITS.iter().find_map(|(unit, per_inch)| {
        width
            .strip_suffix(unit)
            .and_then(|value| value.parse::<f64>().ok())
            .map(|value| value / per_inch)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, data: &[u8]) -> Part {
        Part {
            name: name.into(),
            data: data.to_vec(),
        }
    }

    #[test]
    fn a_photo_is_measured_where_it_is_shown() {
        let slide = r#"<p:sld xmlns:p="p" xmlns:a="a" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:grpSp><p:grpSpPr><a:xfrm><a:ext cx="1828800" cy="1"/><a:chExt cx="914400" cy="1"/></a:xfrm></p:grpSpPr>
            <p:pic><p:blipFill><a:blip r:embed="rId1"/><a:srcRect l="25000" r="25000"/></p:blipFill>
            <p:spPr><a:xfrm><a:ext cx="914400" cy="914400"/></a:xfrm></p:spPr></p:pic></p:grpSp></p:sld>"#;
        let relations =
            r#"<Relationships xmlns="x"><Relationship Id="rId1" Target="../media/image1.png"/></Relationships>"#;
        let package = Package {
            parts: vec![
                part("ppt/slides/slide1.xml", slide.as_bytes()),
                part("ppt/slides/_rels/slide1.xml.rels", relations.as_bytes()),
            ],
        };
        assert_eq!(package.shown_widths().get("ppt/media/image1.png"), Some(&4.0));
    }

    #[test]
    fn a_png_that_becomes_a_photo_keeps_every_reference() {
        let mut package = Package {
            parts: vec![
                part(CONTENT_TYPES, br#"<?xml version="1.0"?><Types xmlns="t"><Default Extension="png" ContentType="image/png"/></Types>"#),
                part("ppt/media/image1.png", b"\x89PNG\r\n\x1a\n..."),
                part("ppt/media/image1.jpg", b"\xFF\xD8\xFF"),
                part("ppt/media/image11.png", b"\x89PNG\r\n\x1a\n..."),
                part(
                    "ppt/slides/_rels/slide1.xml.rels",
                    br#"<R><T Target="../media/image1.png"/><T Target="../media/image11.png"/></R>"#,
                ),
            ],
        };
        let chosen = Variant {
            data: vec![0xFF, 0xD8, 0xFF, 1],
            jpeg: true,
            similarity: 1.0,
            width: 1,
            height: 1,
        };
        package.put(1, &chosen);
        assert_eq!(package.parts[1].name, "ppt/media/image1-2.jpg");
        let relations = package.text("ppt/slides/_rels/slide1.xml.rels").expect("text");
        assert!(relations.contains("../media/image1-2.jpg\"") && relations.contains("../media/image11.png\""));
        assert!(package.text(CONTENT_TYPES).expect("text").contains("Extension=\"jpg\""));
        let written = package.write().expect("writes");
        assert_eq!(ZipArchive::new(Cursor::new(written)).expect("opens").len(), 5);
    }
}
