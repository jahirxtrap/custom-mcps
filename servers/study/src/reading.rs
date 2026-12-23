use std::collections::HashSet;
use std::path::Path;

use compat::{file_name, path_text, py_str, py_strip, read_text, suffix};
use roxmltree::{Document, Node};
use serde_json::json;

use crate::WORKER;
use crate::normalize::normalize_extracted;
use crate::office::{Package, RELATIONS};

const SLIDES: [&str; 4] = [".pptx", ".ppsx", ".potx", ".pptm"];
const WORDS: [&str; 3] = [".docx", ".dotx", ".docm"];
const OPEN_DOCUMENT: [&str; 2] = [".odt", ".odp"];
const PLAIN: [&str; 7] = [".md", ".txt", ".tex", ".typ", ".qmd", ".rst", ".markdown"];
const PRESENTATION: &str = "ppt/presentation.xml";
const BODY: &str = "word/document.xml";

pub struct Reading {
    pub text: String,
    places: Vec<(usize, String)>,
}

impl Reading {
    pub fn whole(text: &str) -> Self {
        Self {
            text: text.to_string(),
            places: Vec::new(),
        }
    }

    fn joined(blocks: Vec<(Option<String>, String)>) -> Self {
        let mut reading = Self::whole("");
        let mut line = 1;
        for (place, block) in blocks {
            if let Some(place) = place {
                reading.places.push((line, place));
            }
            reading.text.push_str(&block);
            reading.text.push_str("\n\n");
            line += block.matches('\n').count() + 2;
        }
        reading
    }

    pub fn place(&self, line: usize) -> Option<&str> {
        self.places
            .iter()
            .rev()
            .find(|(start, _)| *start <= line)
            .map(|(_, place)| place.as_str())
    }
}

fn parsed<'a>(package: &'a Package, name: &str) -> Result<Document<'a>, String> {
    let text = package.text(name).ok_or_else(|| format!("{name} is missing"))?;
    Document::parse(text).map_err(|error| format!("{name}: {error}"))
}

fn named(node: &Node, name: &str) -> bool {
    node.tag_name().name() == name
}

fn paragraph(node: Node) -> String {
    let mut text = String::new();
    for piece in node.descendants().filter(Node::is_element) {
        match piece.tag_name().name() {
            "t" => {
                let field = piece
                    .ancestors()
                    .any(|owner| named(&owner, "fld") && owner.attribute("type") == Some("slidenum"));
                if !field {
                    text.push_str(piece.text().unwrap_or_default());
                }
            }
            "tab" if piece.parent().is_some_and(|run| named(&run, "r")) => text.push(' '),
            "br" | "cr" => text.push(' '),
            _ => {}
        }
    }
    py_strip(&text).to_string()
}

fn slides(package: &Package) -> Result<Reading, String> {
    let deck = parsed(package, PRESENTATION)?;
    let targets = package.targets(PRESENTATION);
    let order: Vec<&String> = deck
        .descendants()
        .filter(|node| named(node, "sldId"))
        .filter_map(|node| targets.get(node.attribute((RELATIONS, "id"))?))
        .collect();
    let mut blocks = Vec::new();
    for (index, name) in order.into_iter().enumerate() {
        let slide = parsed(package, name)?;
        let mut place = Some(format!("slide {}", index + 1));
        let bodies = slide.descendants().filter(|node| named(node, "txBody"));
        for body in bodies {
            let lines: Vec<String> = body
                .children()
                .filter(|node| named(node, "p"))
                .map(paragraph)
                .filter(|line| !line.is_empty())
                .collect();
            if !lines.is_empty() {
                blocks.push((place.take(), lines.join("\n")));
            }
        }
    }
    Ok(Reading::joined(blocks))
}

fn heading_styles(package: &Package) -> HashSet<String> {
    let Ok(styles) = parsed(package, "word/styles.xml") else {
        return HashSet::new();
    };
    styles
        .descendants()
        .filter(|node| named(node, "style"))
        .filter(|style| {
            style.children().any(|child| {
                let name = child.attributes().find(|attribute| attribute.name() == "val");
                named(&child, "name") && name.is_some_and(|name| name.value().to_lowercase().starts_with("heading"))
            })
        })
        .filter_map(|style| {
            style
                .attributes()
                .find(|attribute| attribute.name() == "styleId")
                .map(|id| id.value().to_string())
        })
        .collect()
}

fn words(package: &Package) -> Result<Reading, String> {
    let body = parsed(package, BODY)?;
    let headings = heading_styles(package);
    let blocks = body
        .descendants()
        .filter(|node| named(node, "p") && !node.ancestors().skip(1).any(|owner| named(&owner, "p")))
        .filter_map(|node| {
            let text = paragraph(node);
            let heading = node.descendants().any(|child| {
                named(&child, "pStyle") && child.attributes().any(|style| headings.contains(style.value()))
            });
            (!text.is_empty()).then(|| (heading.then(|| format!("section '{text}'")), text))
        })
        .collect();
    Ok(Reading::joined(blocks))
}

fn open_document(package: &Package) -> Result<Reading, String> {
    let content = parsed(package, "content.xml")?;
    let (mut blocks, mut page) = (Vec::new(), 0);
    let mut place = None;
    for node in content.descendants().filter(Node::is_element) {
        if named(&node, "page") {
            page += 1;
            place = Some(format!("slide {page}"));
        }
        if named(&node, "p") || named(&node, "h") {
            let text: String = node
                .descendants()
                .filter_map(|piece| piece.is_text().then(|| piece.text())?)
                .collect();
            let text = py_strip(&text).to_string();
            if !text.is_empty() {
                let heading = named(&node, "h").then(|| format!("section '{text}'"));
                blocks.push((place.take().or(heading), text));
            }
        }
    }
    Ok(Reading::joined(blocks))
}

fn pdf(path: &Path) -> Result<Reading, String> {
    let pages = pyworker::run(WORKER, "pdf_pages", json!({"path": path_text(path)}))?;
    let blocks = pages
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, page)| {
            let text = normalize_extracted(&py_str(page));
            (Some(format!("page {}", index + 1)), py_strip(&text).to_string())
        })
        .filter(|(_, text)| !text.is_empty())
        .collect();
    Ok(Reading::joined(blocks))
}

pub fn read(path: &Path) -> Result<Reading, String> {
    if !path.is_file() {
        return Err(format!("{} is not a file", path_text(path)));
    }
    let kind = suffix(&file_name(path)).to_lowercase();
    let kind = kind.as_str();
    let reading = if SLIDES.contains(&kind) {
        slides(&Package::open(path)?)?
    } else if WORDS.contains(&kind) {
        words(&Package::open(path)?)?
    } else if OPEN_DOCUMENT.contains(&kind) {
        open_document(&Package::open(path)?)?
    } else if kind == ".pdf" {
        pdf(path)?
    } else if PLAIN.contains(&kind) {
        Reading::whole(&read_text(path)?)
    } else {
        return Err(format!(
            "reads .pptx, .docx, .odt, .odp, .pdf, Markdown and plain text, not '{kind}'"
        ));
    };
    if py_strip(&reading.text).is_empty() {
        return Err(format!(
            "{} has no text to read: it may be scanned images",
            path_text(path)
        ));
    }
    Ok(reading)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_traced_to_its_slide() {
        let reading = Reading::joined(vec![
            (Some("slide 1".into()), "Title".into()),
            (None, "one\ntwo".into()),
            (Some("slide 2".into()), "Other".into()),
        ]);
        assert_eq!(reading.text, "Title\n\none\ntwo\n\nOther\n\n");
        let lines: Vec<&str> = reading.text.split('\n').collect();
        assert_eq!((lines[3], reading.place(4)), ("two", Some("slide 1")));
        assert_eq!((lines[5], reading.place(6)), ("Other", Some("slide 2")));
        assert_eq!(Reading::whole("x").place(1), None);
    }

    #[test]
    fn paragraphs_join_their_runs_and_skip_the_slide_number() {
        let source = r#"<a:p xmlns:a="a"><a:r><a:t>Two </a:t></a:r><a:br/><a:r><a:t>runs</a:t></a:r>
            <a:fld type="slidenum"><a:t>7</a:t></a:fld></a:p>"#;
        let document = Document::parse(source).expect("xml");
        assert_eq!(paragraph(document.root_element()), "Two  runs");
    }
}
