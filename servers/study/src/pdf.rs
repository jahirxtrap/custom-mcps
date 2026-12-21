use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use compat::path_text;
use lopdf::Document;
use serde_json::{Value, json};
use web::net::http_error;

use crate::process::run_with_timeout;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_stays_inside_its_form_field() {
        assert_eq!(form_field("a\"b\r\nc.docx"), "a%22b%0D%0Ac.docx");
    }
}
