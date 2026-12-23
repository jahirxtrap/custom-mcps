use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use compat::{path_text, run_with_timeout};
use indexmap::IndexMap;
use lopdf::{Dictionary, Document, Object};
use serde_json::{Value, json};
use web::net::http_error;

use crate::WORKER;

const POINTS_PER_MM: f64 = 72.0 / 25.4;
const PAPER_TOLERANCE_MM: f64 = 2.0;
const PAPERS: [(&str, f64, f64); 6] = [
    ("A3", 297.0, 420.0),
    ("A4", 210.0, 297.0),
    ("A5", 148.0, 210.0),
    ("B5", 176.0, 250.0),
    ("Letter", 215.9, 279.4),
    ("Legal", 215.9, 355.6),
];
const FONT_FILES: [&[u8]; 3] = [b"FontFile", b"FontFile2", b"FontFile3"];
const SUBSET_TAG: usize = 6;
const URL_VAR: &str = "GOTENBERG_URL";
const ROUTE: &str = "/forms/libreoffice/convert";
const SOFFICE: &[&str] = &["soffice", "libreoffice"];
const TIMEOUT: Duration = Duration::from_secs(300);
const PDF_SUFFIX: &str = ".pdf";

enum Converter {
    Gotenberg(String),
    LibreOffice(PathBuf),
}

impl Converter {
    fn kind(&self) -> &'static str {
        match self {
            Converter::Gotenberg(_) => "gotenberg",
            Converter::LibreOffice(_) => "libreoffice",
        }
    }
}

fn converter() -> Option<Converter> {
    let url = env::var(URL_VAR).unwrap_or_default();
    let url = compat::py_strip(&url);
    if !url.is_empty() {
        return Some(Converter::Gotenberg(url.to_string()));
    }
    SOFFICE
        .iter()
        .find_map(|name| compat::which(name))
        .map(Converter::LibreOffice)
}

fn io_error(path: &Path, error: std::io::Error) -> String {
    format!("{}: {error}", path_text(path))
}

fn form_field(text: &str) -> String {
    text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A")
}

fn multipart(source: &Path, skip_empty: bool) -> Result<(Vec<u8>, String), String> {
    let boundary = compat::uuid_hex();
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"skipEmptyPages\"\r\n\r\n{skip_empty}\r\n\
        --{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{}\"\r\n\
        Content-Type: application/octet-stream\r\n\r\n",
        form_field(&compat::file_name(source))
    )
    .into_bytes();
    body.extend(fs::read(source).map_err(|error| io_error(source, error))?);
    body.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
    Ok((body, format!("multipart/form-data; boundary={boundary}")))
}

fn via_gotenberg(url: &str, source: &Path, target: &Path, skip_empty: bool) -> Result<(), String> {
    let (body, kind) = multipart(source, skip_empty)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .post(format!("{}{ROUTE}", url.trim_end_matches('/')))
        .header("Content-Type", &kind)
        .send(&body[..])
        .map_err(|error| http_error(&error))?;
    let pdf = response
        .body_mut()
        .with_config()
        .limit(u64::MAX)
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    fs::write(target, pdf).map_err(|error| io_error(target, error))
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to).map_err(|error| io_error(from, error))?;
    fs::remove_file(from).map_err(|error| io_error(from, error))
}

fn convert_in(folder: &Path, binary: &Path, source: &Path, target: &Path, skip_empty: bool) -> Result<(), String> {
    let export =
        format!("pdf:writer_pdf_Export:{{\"IsSkipEmptyPages\":{{\"type\":\"boolean\",\"value\":\"{skip_empty}\"}}}}");
    let mut command = Command::new(binary);
    command
        .args(["--headless", "--convert-to", &export, "--outdir"])
        .arg(folder)
        .arg(path_text(source));
    let done = run_with_timeout(command, TIMEOUT)?;
    let produced = folder.join(format!("{}{PDF_SUFFIX}", compat::stem(&compat::file_name(source))));
    if !done.status.success() || !produced.is_file() {
        let stderr = String::from_utf8_lossy(&done.stderr);
        let stdout = String::from_utf8_lossy(&done.stdout);
        let detail = compat::py_strip(if stderr.is_empty() { &stdout } else { &stderr });
        return Err(compat::splitlines(detail).last().map_or_else(
            || format!("LibreOffice exited with {}", done.status.code().unwrap_or(-1)),
            |line| line.to_string(),
        ));
    }
    move_file(&produced, target)
}

fn via_libreoffice(binary: &Path, source: &Path, target: &Path, skip_empty: bool) -> Result<(), String> {
    let folder = env::temp_dir().join(format!("tmp{}", &compat::uuid_hex()[..8]));
    fs::create_dir(&folder).map_err(|error| io_error(&folder, error))?;
    let outcome = convert_in(&folder, binary, source, target, skip_empty);
    fs::remove_dir_all(&folder).ok();
    outcome
}

fn pages(target: &Path) -> Value {
    Document::load(target).map_or(Value::Null, |document| json!(document.get_pages().len()))
}

pub fn to_pdf(path: &str, out_dir: &str, skip_empty_pages: bool) -> Result<Value, String> {
    let source = PathBuf::from(path);
    if !source.is_file() {
        return Ok(json!({"error": format!("{} is not a file", compat::py_path(path))}));
    }
    if compat::suffix(&compat::file_name(&source)).eq_ignore_ascii_case(PDF_SUFFIX) {
        return Ok(json!({"error": format!("{} is already a PDF", path_text(&source))}));
    }
    let Some(found) = converter() else {
        return Ok(json!({
            "available": false,
            "reason": format!(
                "no converter: set the plugin option gotenberg_url ({URL_VAR}) to a Gotenberg server, \
                or put LibreOffice's soffice on PATH; see toolkit('documents')"
            ),
        }));
    };
    let folder = if out_dir.is_empty() {
        source.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        PathBuf::from(out_dir)
    };
    let target = folder.join(format!("{}{PDF_SUFFIX}", compat::stem(&compat::file_name(&source))));
    fs::create_dir_all(&folder).map_err(|error| io_error(&folder, error))?;
    let converted = match &found {
        Converter::Gotenberg(url) => via_gotenberg(url, &source, &target, skip_empty_pages),
        Converter::LibreOffice(binary) => via_libreoffice(binary, &source, &target, skip_empty_pages),
    };
    if let Err(error) = converted {
        return Ok(json!({"available": true, "converter": found.kind(), "error": error}));
    }
    Ok(json!({
        "path": path_text(&target),
        "converter": found.kind(),
        "pages": pages(&target),
        "skip_empty_pages": skip_empty_pages,
    }))
}

fn ranges(pages: &[u64]) -> String {
    let mut parts = Vec::new();
    let mut index = 0;
    while index < pages.len() {
        let start = pages[index];
        while index + 1 < pages.len() && pages[index + 1] == pages[index] + 1 {
            index += 1;
        }
        let end = pages[index];
        parts.push(if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
        index += 1;
    }
    parts.join(", ")
}

fn paper(width: f64, height: f64) -> Value {
    let (short, long) = (width.min(height), width.max(height));
    PAPERS
        .iter()
        .find(|(_, side, other)| {
            (short - side).abs() <= PAPER_TOLERANCE_MM && (long - other).abs() <= PAPER_TOLERANCE_MM
        })
        .map_or(Value::Null, |(name, ..)| json!(name))
}

fn page_sizes(sizes: &[Value]) -> Vec<Value> {
    let mut groups: Vec<((i64, i64), Vec<u64>)> = Vec::new();
    for (index, size) in sizes.iter().enumerate() {
        let millimetres = |axis: usize| (size[axis].as_f64().unwrap_or_default() / POINTS_PER_MM).round() as i64;
        let key = (millimetres(0), millimetres(1));
        let number = index as u64 + 1;
        match groups.last_mut() {
            Some((last, pages)) if *last == key => pages.push(number),
            _ => groups.push((key, vec![number])),
        }
    }
    groups
        .iter()
        .map(|((width, height), pages)| {
            json!({
                "size": format!("{width} x {height} mm"),
                "paper": paper(*width as f64, *height as f64),
                "orientation": if width > height { "landscape" } else { "portrait" },
                "pages": ranges(pages),
            })
        })
        .collect()
}

fn name_of(object: lopdf::Result<&Object>) -> String {
    object
        .and_then(Object::as_name)
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .unwrap_or_default()
}

fn embedded(document: &Document, font: &Dictionary, kind: &str) -> bool {
    if kind == "Type3" {
        return true;
    }
    let described = if kind == "Type0" {
        font.get_deref(b"DescendantFonts", document)
            .and_then(Object::as_array)
            .ok()
            .and_then(|fonts| fonts.first())
            .and_then(|first| document.dereference(first).ok())
            .and_then(|(_, object)| object.as_dict().ok())
    } else {
        Some(font)
    };
    described
        .and_then(|font| {
            font.get_deref(b"FontDescriptor", document)
                .and_then(Object::as_dict)
                .ok()
        })
        .is_some_and(|descriptor| FONT_FILES.iter().any(|key| descriptor.has(key)))
}

fn subset_name(base: &str) -> Option<&str> {
    let bytes = base.as_bytes();
    let tagged = bytes.len() > SUBSET_TAG + 1
        && bytes[SUBSET_TAG] == b'+'
        && bytes[..SUBSET_TAG].iter().all(u8::is_ascii_uppercase);
    tagged.then(|| &base[SUBSET_TAG + 1..])
}

fn fonts(path: &Path) -> Value {
    let Ok(document) = Document::load(path) else {
        return Value::Null;
    };
    let mut found: IndexMap<(String, String), (bool, bool, Vec<u64>)> = IndexMap::new();
    for (number, page) in document.get_pages() {
        for font in document
            .get_page_fonts(page)
            .into_iter()
            .flat_map(|fonts| fonts.into_values())
        {
            let kind = name_of(font.get(b"Subtype"));
            let base = name_of(font.get(b"BaseFont"));
            let (name, subset) = subset_name(&base).map_or((base.clone(), false), |name| (name.to_string(), true));
            let entry = found
                .entry((name, kind.clone()))
                .or_insert_with(|| (embedded(&document, font, &kind), subset, Vec::new()));
            if entry.2.last() != Some(&u64::from(number)) {
                entry.2.push(u64::from(number));
            }
        }
    }
    found
        .into_iter()
        .map(|((name, kind), (embedded, subset, pages))| {
            json!({"name": name, "type": kind, "embedded": embedded, "subset": subset, "pages": ranges(&pages)})
        })
        .collect()
}

fn numbers(value: &Value) -> Vec<u64> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect()
}

pub struct Inspected {
    pub report: Value,
    pub sheet: Option<(Vec<u8>, String)>,
}

fn refused(report: Value) -> Inspected {
    Inspected { report, sheet: None }
}

pub fn document_inspect(path: &str, pages: &str, text: bool, render: bool, out_dir: &str) -> Result<Inspected, String> {
    let source = PathBuf::from(path);
    if !source.is_file() {
        return Ok(refused(
            json!({"error": format!("{} is not a file", compat::py_path(path))}),
        ));
    }
    if compat::suffix(&compat::file_name(&source)).eq_ignore_ascii_case(PDF_SUFFIX) {
        return inspect(&source, pages, text, render, out_dir);
    }
    let folder = env::temp_dir().join(format!("inspect-{}", &compat::uuid_hex()[..8]));
    let converted = to_pdf(path, &path_text(&folder), false);
    let outcome = converted.and_then(|made| {
        let Some(copy) = made["path"].as_str().map(PathBuf::from) else {
            return Ok(refused(made));
        };
        let mut inspected = inspect(&copy, pages, text, render, out_dir)?;
        if let Some(report) = inspected.report.as_object_mut() {
            for own in ["metadata", "fonts", "fonts_not_embedded"] {
                report.shift_remove(own);
            }
            report.insert("path".into(), json!(path_text(&source)));
            report.insert("converted_by".into(), made["converter"].clone());
        }
        Ok(inspected)
    });
    fs::remove_dir_all(&folder).ok();
    outcome
}

fn inspect(source: &Path, pages: &str, text: bool, render: bool, out_dir: &str) -> Result<Inspected, String> {
    let target = if render {
        let prefix = format!("{}-pages", compat::stem(&compat::file_name(source)));
        Some(compat::scratch(&prefix, "png", out_dir)?)
    } else {
        None
    };
    let found = pyworker::run(
        WORKER,
        "document_inspect",
        json!({
            "path": path_text(source),
            "pages": pages,
            "text": text,
            "target": target.as_deref().map(path_text),
        }),
    )?;
    let fonts = fonts(source);
    let not_embedded = fonts
        .as_array()
        .map(|fonts| fonts.iter().filter(|font| font["embedded"] == false).count());
    let mut report = json!({
        "path": path_text(source),
        "pages": found["pages"],
        "page_sizes": page_sizes(found["sizes"].as_array().map_or(&[], Vec::as_slice)),
        "blank_pages": ranges(&numbers(&found["blank"])),
        "metadata": found["metadata"],
        "fonts": fonts,
        "fonts_not_embedded": not_embedded,
    });
    if text {
        report["text"] = found["text"].clone();
    }
    let sheet = match (target, found.get("sheet")) {
        (Some(target), Some(sheet)) => {
            let chosen = numbers(&found["chosen"]);
            let rendered = numbers(&sheet["rendered"]);
            report["sheet"] = json!(path_text(&target));
            report["rendered_pages"] = json!(ranges(&rendered));
            if rendered.len() < chosen.len() {
                report["note"] = json!(format!(
                    "the sheet holds the first {} of the {} pages chosen; pass pages for the rest",
                    rendered.len(),
                    chosen.len()
                ));
            }
            let png = fs::read(&target).map_err(|error| io_error(&target, error))?;
            let line = format!(
                "path={} mime=image/png size={}x{} pages={}",
                path_text(&target),
                sheet["size"][0],
                sheet["size"][1],
                ranges(&rendered)
            );
            Some((png, line))
        }
        _ => None,
    };
    Ok(Inspected { report, sheet })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_stays_inside_its_form_field() {
        assert_eq!(form_field("a\"b\r\nc.docx"), "a%22b%0D%0Ac.docx");
    }

    #[test]
    fn page_numbers_collapse_into_ranges() {
        assert_eq!(ranges(&[1, 2, 3, 5, 7, 8]), "1-3, 5, 7-8");
        assert_eq!(ranges(&[]), "");
    }

    #[test]
    fn sizes_are_named_and_grouped() {
        let a4 = json!([595.28, 841.89]);
        let letter = json!([792.0, 612.0]);
        let groups = page_sizes(&[a4.clone(), a4, letter]);
        assert_eq!(groups[0]["paper"], "A4");
        assert_eq!(groups[0]["pages"], "1-2");
        assert_eq!(
            (groups[1]["paper"].as_str(), groups[1]["orientation"].as_str()),
            (Some("Letter"), Some("landscape"))
        );
    }

    #[test]
    fn a_subset_tag_is_split_from_the_font_name() {
        assert_eq!(subset_name("ABCDEF+DejaVuSans"), Some("DejaVuSans"));
        assert_eq!(subset_name("Helvetica"), None);
        assert_eq!(subset_name("ÁBCDEF+X"), None);
    }
}
