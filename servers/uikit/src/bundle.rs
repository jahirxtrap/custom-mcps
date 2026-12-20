use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::fetch::fetch;
use crate::htmlparse::{Scan, Tag, scan};
use crate::py;
use crate::pyos::{dirname, is_relative_to, join, normpath, realpath, relative_to, url2pathname};
use crate::re::{Captures, Regex, captures, hit, pattern};
use crate::svg::sprite_markup;
use crate::url::{unquote, urljoin, urlsplit};

const MIME: &[(&str, &str)] = &[
    (".css", "text/css"),
    (".js", "text/javascript"),
    (".mjs", "text/javascript"),
    (".cjs", "text/javascript"),
    (".svg", "image/svg+xml"),
    (".png", "image/png"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".gif", "image/gif"),
    (".webp", "image/webp"),
    (".avif", "image/avif"),
    (".ico", "image/x-icon"),
    (".cur", "image/x-icon"),
    (".bmp", "image/bmp"),
    (".woff2", "font/woff2"),
    (".woff", "font/woff"),
    (".ttf", "font/ttf"),
    (".otf", "font/otf"),
    (".eot", "application/vnd.ms-fontobject"),
];
const SIGNATURES: &[(&[u8], &str)] = &[
    (b"\x89PNG\r\n\x1a\n", "image/png"),
    (b"\xff\xd8\xff", "image/jpeg"),
    (b"GIF8", "image/gif"),
    (b"wOF2", "font/woff2"),
    (b"wOFF", "font/woff"),
    (b"OTTO", "font/otf"),
    (b"\x00\x01\x00\x00", "font/ttf"),
    (b"true", "font/ttf"),
    (b"\x00\x00\x01\x00", "image/x-icon"),
    (b"BM", "image/bmp"),
];
const FONT_MIMES: &[&str] = &[
    "font/",
    "application/vnd.ms-fontobject",
    "application/font",
    "application/x-font",
];
const SKIP: &[&str] = &["data:", "javascript:", "about:", "blob:", "mailto:", "tel:"];
const HINTS: &[&str] = &[
    "preconnect",
    "dns-prefetch",
    "preload",
    "prefetch",
    "modulepreload",
    "prerender",
];
const ICON_RELS: &[&str] = &["icon", "apple-touch-icon", "apple-touch-icon-precomposed", "mask-icon"];
const NAVIGATION: &[&str] = &["a", "area", "form", "base"];
const MEDIA: &[&str] = &["video", "audio", "source", "track", "iframe", "embed"];
const SCRIPT_DROPPED: &[&str] = &[
    "src",
    "defer",
    "integrity",
    "crossorigin",
    "referrerpolicy",
    "fetchpriority",
    "charset",
];
const NETWORK_PATH: &str = "network:";
const NOT_LOCAL: &str = "unsupported:";
const DEPTH: usize = 8;
const SPRITE_SHEET_HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" aria-hidden="true" style="position:absolute;width:0;height:0;overflow:hidden">"#;
const NOTE: &str = "One file that opens anywhere without its folder or a connection. Stylesheets (with their @import) \
and scripts are inlined; images, srcset candidates, favicons and CSS url() fonts and backgrounds become data URIs; an \
SVG sprite is copied into the page so <use> points at #id. Deferred and async classic scripts move to the end of \
<body>, where they run at the same point they would have. An @font-face whose unicode-range holds none of the \
mockup's characters is dropped before it is downloaded. Remote files are downloaded only when remote is on, from \
public hosts, each up to max_kb; local files only from under root and only web types (CSS, JS, images, fonts, SVG). \
Left as references and reported in warnings: module scripts that import other files, fetch(), import(), workers and \
XHR, files a script names at runtime, frames, media and manifests. left lists every reference the bundle still holds; \
verified means each one is accounted for in warnings or failed. Nothing is written when nothing could be embedded \
(bytes.bundle is then the mockup as it is), and the mockup itself is never touched.";

static CSS_COMMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)/\*.*?\*/"));
static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r#"(?i)@import\s+(?:url\(\s*(['"]?)(?P<u>[^'")]+)\1\s*\)|(['"])(?P<q>[^'"]+)\3)\s*(?P<rest>[^;]*);"#)
});
static IMPORT_TAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)@import\s*\z"));
static URL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)url\(\s*(?:"(?P<d>[^"]*)"|'(?P<s>[^']*)'|(?P<b>[^)\s'"]*))\s*\)"#));
static DATA_URL: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?i)url\(\s*['"]?data:[^)]*\)"#));
static CHARSET: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?i)@charset\s+["'][^"']*["']\s*;"#));
static FONT_FACE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)@font-face\s*\{[^}]*\}"));
static UNICODE_RANGE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)unicode-range\s*:\s*([^;}]+)"));
static LAYER: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\blayer(?:\(([^)]*)\))?"));
static SUPPORTS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bsupports\(((?:[^()]|\([^()]*\))*)\)"));
static DYNAMIC: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?<![\w$])(?P<call>fetch|import|importScripts)\s*\(|\bnew\s+(?P<worker>(?:Shared)?Worker)\s*\(|\b(?P<xhr>XMLHttpRequest)\b",
    )
});
static STATIC_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r#"(?m)^\s*(?:import\s*(?:[\w$*{}\s,]+?\s*from\s*)?|export\s*(?:\*(?:\s+as\s+[\w$]+)?|\{[^}]*\})\s*from\s*)"#,
        r#"["']([^"']+)["']"#,
    ))
});
static ASSET_LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)(["'`])((?:\.{1,2}/)?[\w-]+(?:/[\w.-]+)*\.(?:png|jpe?g|gif|webp|avif|svg|ico|woff2?|ttf|otf|css|m?js|json))\1"#,
    )
});

type Outcome<T> = Result<T, String>;

fn remote(location: &str) -> bool {
    location.starts_with("http://") || location.starts_with("https://")
}

fn skipped(reference: Option<&str>) -> bool {
    let value = compat::py_strip(reference.unwrap_or_default());
    let lowered = value.to_lowercase();
    value.is_empty() || value.starts_with('#') || SKIP.iter().any(|prefix| lowered.starts_with(prefix))
}

fn suffix_of(location: &str) -> Outcome<String> {
    let path = if remote(location) {
        urlsplit(location, "")?.path
    } else {
        location.to_string()
    };
    Ok(py::suffix(Path::new(&path)).to_lowercase())
}

fn sniff(data: &[u8]) -> Option<&'static str> {
    if let Some((_, mime)) = SIGNATURES.iter().find(|(signature, _)| data.starts_with(signature)) {
        return Some(mime);
    }
    if data.get(..4) == Some(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    if matches!(data.get(4..12), Some(b"ftypavif") | Some(b"ftypavis")) {
        return Some("image/avif");
    }
    let head: Vec<u8> = data[..data.len().min(1024)]
        .iter()
        .skip_while(|byte| b" \t\n\r\x0b\x0c".contains(byte))
        .map(u8::to_ascii_lowercase)
        .collect();
    let contains = |needle: &[u8]| head.windows(needle.len()).any(|window| window == needle);
    (head.starts_with(b"<svg") || (head.starts_with(b"<?xml") && contains(b"<svg"))).then_some("image/svg+xml")
}

fn mime_of(suffix: &str, data: &[u8], served: &str) -> String {
    if let Some((_, mime)) = MIME.iter().find(|(known, _)| *known == suffix) {
        return mime.to_string();
    }
    if let Some(mime) = sniff(data) {
        return mime.to_string();
    }
    let served = compat::py_strip(served.split(';').next().unwrap_or_default()).to_lowercase();
    if served.is_empty() {
        "application/octet-stream".into()
    } else {
        served
    }
}

fn is_font(mime: &str) -> bool {
    FONT_MIMES.iter().any(|prefix| mime.starts_with(prefix))
}

fn accepts(kind: &str, mime: &str) -> bool {
    match kind {
        "stylesheet" => mime == "text/css",
        "script" => mime.contains("javascript") || mime.contains("ecmascript"),
        "sprite" => mime == "image/svg+xml",
        "image" => mime.starts_with("image/"),
        _ => mime.starts_with("image/") || is_font(mime),
    }
}

fn noun(kind: &str) -> &'static str {
    match kind {
        "stylesheet" => "a stylesheet",
        "script" => "a script",
        "image" => "an image",
        "sprite" => "an SVG sprite",
        _ => "a font or an image",
    }
}

fn escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;")
}

fn guard(content: &str, tag: &str) -> String {
    pattern(&format!("(?i)</({tag})"))
        .replace_all(content, |found: &Captures| {
            format!("<\\/{}", found.get(1).map_or("", |m| m.as_str()))
        })
        .into_owned()
}

fn opening(name: &str, pairs: &[&(String, Option<String>)]) -> String {
    let mut parts = vec![name.to_string()];
    for (key, value) in pairs {
        parts.push(match value {
            None => key.clone(),
            Some(value) => format!("{key}=\"{}\"", escape(value)),
        });
    }
    format!("<{}>", parts.join(" "))
}

fn set_attr(raw: &str, name: &str, value: &str) -> String {
    let regex = pattern(&format!(
        r#"(?i)(?<![\w:-]){}\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+)"#,
        fancy_regex::escape(name)
    ));
    let replacement = format!("{name}=\"{}\"", escape(value));
    regex.replacen(raw, 1, |_: &Captures| replacement.clone()).into_owned()
}

fn is_space(ch: char) -> bool {
    ch.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&ch)
}

pub fn candidates(srcset: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = srcset.chars().collect();
    let (mut found, mut position, size) = (Vec::new(), 0, chars.len());
    while position < size {
        while position < size && (is_space(chars[position]) || chars[position] == ',') {
            position += 1;
        }
        let start = position;
        while position < size && !is_space(chars[position]) {
            position += 1;
        }
        let url: String = chars[start..position].iter().collect();
        if url.ends_with(',') {
            found.push((url.trim_end_matches(',').to_string(), String::new()));
            continue;
        }
        let start = position;
        let mut depth = 0i64;
        while position < size && (chars[position] != ',' || depth != 0) {
            depth += match chars[position] {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            position += 1;
        }
        if !url.is_empty() {
            let descriptor: String = chars[start..position].iter().collect();
            found.push((url, compat::py_strip(&descriptor).to_string()));
        }
    }
    found
}

fn outside_comments<F>(text: &str, regex: &Regex, mut replace: F) -> Outcome<String>
where
    F: FnMut(&Captures) -> Outcome<String>,
{
    let spans: Vec<(usize, usize)> = captures(&CSS_COMMENT, text)
        .iter()
        .filter_map(|found| found.get(0).map(|m| (m.start(), m.end())))
        .collect();
    let mut out = String::new();
    let mut cursor = 0;
    for found in captures(regex, text) {
        let whole = found.get(0).expect("match");
        out.push_str(&text[cursor..whole.start()]);
        let index = spans.partition_point(|(start, _)| *start <= whole.start());
        let commented = index > 0 && whole.start() < spans[index - 1].1;
        if commented {
            out.push_str(whole.as_str());
        } else {
            out.push_str(&replace(&found)?);
        }
        cursor = whole.end();
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

fn named<'t>(found: &Captures<'t>, name: &str) -> Option<&'t str> {
    found.name(name).map(|m| m.as_str())
}

fn url_reference(found: &Captures) -> Option<String> {
    let truthy = |name: &str| named(found, name).filter(|value| !value.is_empty());
    truthy("d")
        .or_else(|| truthy("s"))
        .or_else(|| named(found, "b"))
        .map(str::to_string)
}

fn css_refs(css: &str) -> Vec<Option<String>> {
    let clean = CSS_COMMENT.replace_all(css, "").into_owned();
    let mut refs: Vec<Option<String>> = captures(&IMPORT, &clean)
        .iter()
        .map(|found| {
            let truthy = |name: &str| named(found, name).filter(|value| !value.is_empty());
            truthy("u").or_else(|| named(found, "q")).map(str::to_string)
        })
        .collect();
    let without = IMPORT.replace_all(&clean, "").into_owned();
    refs.extend(captures(&URL, &without).iter().map(url_reference));
    refs
}

fn py_int_hex(token: &str) -> Option<i128> {
    let text = compat::py_strip(token);
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let body = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X"));
    let prefixed = body.is_some();
    let body = body.unwrap_or(digits);
    let chars: Vec<char> = body.chars().collect();
    let valid_underscores = chars.iter().enumerate().all(|(index, ch)| {
        *ch != '_' || ((index > 0 || prefixed) && chars.get(index + 1).is_some_and(char::is_ascii_hexdigit))
    });
    let clean: String = chars.iter().filter(|ch| **ch != '_').collect();
    if clean.is_empty() || !valid_underscores || !clean.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let value = i128::from_str_radix(&clean, 16).unwrap_or(i128::MAX);
    Some(if negative { -value } else { value })
}

fn unicode_ranges(block: &str) -> Option<Vec<(i128, i128)>> {
    let declared = UNICODE_RANGE.captures(block).ok().flatten()?;
    let mut ranges = Vec::new();
    for part in declared.get(1).map_or("", |m| m.as_str()).split(',') {
        let upper = compat::py_strip(part).to_uppercase();
        let token = upper.strip_prefix("U+").unwrap_or(&upper);
        if token.contains('?') {
            ranges.push((
                py_int_hex(&token.replace('?', "0"))?,
                py_int_hex(&token.replace('?', "F"))?,
            ));
        } else if let Some((low, high)) = token.split_once('-') {
            ranges.push((py_int_hex(low)?, py_int_hex(high)?));
        } else if !token.is_empty() {
            let value = py_int_hex(token)?;
            ranges.push((value, value));
        }
    }
    Some(ranges)
}

fn covers(codepoints: &[i128], ranges: &[(i128, i128)]) -> bool {
    ranges.iter().any(|(low, high)| {
        let index = codepoints.partition_point(|point| point < low);
        index < codepoints.len() && codepoints[index] <= *high
    })
}

fn wrap(css: String, condition: &str) -> String {
    let rest = compat::py_strip(condition);
    let layer = LAYER.captures(rest).ok().flatten();
    let supports = SUPPORTS.captures(rest).ok().flatten();
    let without_layer = LAYER.replace_all(rest, "").into_owned();
    let media = compat::py_strip(&SUPPORTS.replace_all(&without_layer, "")).to_string();
    let mut css = css;
    if !media.is_empty() {
        css = format!("@media {media} {{\n{css}\n}}");
    }
    if let Some(found) = supports {
        css = format!("@supports ({}) {{\n{css}\n}}", found.get(1).map_or("", |m| m.as_str()));
    }
    if let Some(found) = layer {
        css = format!("@layer {} {{\n{css}\n}}", found.get(1).map_or("", |m| m.as_str()));
    }
    css
}

fn rel(tag: &Tag) -> BTreeSet<String> {
    tag.attr("rel")
        .unwrap_or_default()
        .to_lowercase()
        .split(is_space)
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn any_of(set: &BTreeSet<String>, words: &[&str]) -> bool {
    words.iter().any(|word| set.contains(*word))
}

fn is_stylesheet(tag: &Tag) -> bool {
    let words = rel(tag);
    let as_style = words.contains("preload") && tag.attr("as").unwrap_or_default().to_lowercase() == "style";
    (words.contains("stylesheet") && !words.contains("alternate")) || as_style
}

fn decode(data: &[u8]) -> String {
    String::from_utf8_lossy(data).into_owned()
}

fn back_chars(text: &str, end: usize, count: usize) -> usize {
    text[..end]
        .char_indices()
        .rev()
        .nth(count.saturating_sub(1))
        .map_or(0, |(index, _)| index)
}

struct Asset {
    data: Vec<u8>,
    mime: String,
    base: String,
    origin: &'static str,
    location: String,
}

type Read = Result<(Vec<u8>, String, String, &'static str), String>;

struct Context {
    root: PathBuf,
    remote: bool,
    max_bytes: i64,
    cache: HashMap<String, Read>,
    embedded: IndexMap<String, Map<String, Value>>,
    failed: IndexMap<String, Value>,
    warnings: Vec<Value>,
    dropped: Vec<Value>,
    kept: HashSet<String>,
    unused: HashSet<String>,
    faces_dropped: usize,
    codepoints: Vec<i128>,
    assets: bool,
    uris: HashMap<String, String>,
}

impl Context {
    fn new(root: PathBuf, remote: bool, max_bytes: i64, assets: bool) -> Self {
        Context {
            root,
            remote,
            max_bytes,
            cache: HashMap::new(),
            embedded: IndexMap::new(),
            failed: IndexMap::new(),
            warnings: Vec::new(),
            dropped: Vec::new(),
            kept: HashSet::new(),
            unused: HashSet::new(),
            faces_dropped: 0,
            codepoints: Vec::new(),
            assets,
            uris: HashMap::new(),
        }
    }

    fn label(&self, location: &str) -> String {
        if remote(location) {
            return location.to_string();
        }
        match relative_to(Path::new(location), &self.root) {
            Some(parts) if parts.is_empty() => ".".into(),
            Some(parts) => parts.join("/"),
            None => location.to_string(),
        }
    }

    fn embed(&mut self, kind: &str, asset: &Asset) {
        let label = self.label(&asset.location);
        let entry = self.embedded.entry(asset.location.clone()).or_insert_with(|| {
            json!({"ref": label, "kind": kind, "from": asset.origin, "mime": asset.mime, "bytes": asset.data.len(), "uses": 0})
                .as_object()
                .cloned()
                .unwrap_or_default()
        });
        let uses = entry.get("uses").and_then(Value::as_u64).unwrap_or(0) + 1;
        entry.insert("uses".into(), json!(uses));
    }

    fn fail(&mut self, location: &str, reason: &str) {
        let label = self.label(location);
        self.failed
            .entry(location.to_string())
            .or_insert_with(|| json!({"ref": label, "reason": reason}));
    }

    fn warn(&mut self, file: &str, line: usize, reason: &str, reference: Option<&str>) {
        let mut entry = json!({"file": file, "line": line, "reason": reason});
        if let Some(reference) = reference.filter(|value| !value.is_empty()) {
            entry["ref"] = json!(reference);
            self.kept.insert(reference.to_string());
        }
        self.warnings.push(entry);
    }

    fn locate(&self, reference: &str, base: &str) -> Outcome<String> {
        let value = compat::py_strip(reference).replace('\\', "/");
        if value.starts_with("//") {
            return Ok(format!("https:{value}"));
        }
        let parts = urlsplit(&value, "")?;
        if parts.scheme == "http" || parts.scheme == "https" {
            return Ok(value);
        }
        if remote(base) {
            return urljoin(base, &value);
        }
        if parts.scheme == "file" {
            if !parts.netloc.is_empty() && parts.netloc.to_lowercase() != "localhost" {
                return Ok(format!("{NETWORK_PATH}{value}"));
            }
            return Ok(normpath(&url2pathname(&parts.path)?));
        }
        if !parts.scheme.is_empty() {
            return Ok(format!("{NOT_LOCAL}{value}"));
        }
        let path = unquote(&parts.path);
        let anchor = if path.starts_with('/') {
            self.root.to_string_lossy().into_owned()
        } else {
            dirname(base)
        };
        Ok(normpath(&join(&anchor, path.trim_start_matches('/'))))
    }

    fn inside(&self, location: &str) -> (Option<PathBuf>, &'static str) {
        if location.starts_with(NETWORK_PATH) {
            return (None, "a network path");
        }
        if location.starts_with(NOT_LOCAL) {
            return (None, "not a local path");
        }
        let candidate = Path::new(location);
        if !candidate.is_absolute() || !is_relative_to(candidate, &self.root) {
            return (None, "outside the mockup's folder");
        }
        let resolved = PathBuf::from(realpath(location));
        if !is_relative_to(&resolved, &self.root) {
            return (None, "outside the mockup's folder");
        }
        (Some(resolved), "")
    }

    fn read(&self, location: &str) -> Outcome<Read> {
        if remote(location) {
            if !self.remote {
                return Ok(Err("remote resources are off".into()));
            }
            return Ok(fetch(location, self.max_bytes).map(|(data, served, last)| (data, served, last, "remote")));
        }
        let (path, reason) = self.inside(location);
        let Some(path) = path else {
            return Ok(Err(reason.into()));
        };
        if !path.is_file() {
            return Ok(Err("not found".into()));
        }
        let data = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Ok((data, String::new(), location.to_string(), "local")))
    }

    fn load(&mut self, reference: &str, base: &str, kind: &str) -> Outcome<Option<Asset>> {
        let location = self.locate(reference, base)?;
        if !self.cache.contains_key(&location) {
            let read = self.read(&location)?;
            self.cache.insert(location.clone(), read);
        }
        let (data, served, last, origin) = match &self.cache[&location] {
            Err(reason) => {
                let reason = reason.clone();
                self.fail(&location, &reason);
                return Ok(None);
            }
            Ok(read) => read.clone(),
        };
        let suffix = match suffix_of(&last)? {
            found if !found.is_empty() => found,
            _ => suffix_of(&location)?,
        };
        let mime = mime_of(&suffix, &data, &served);
        if !accepts(kind, &mime) {
            self.fail(&location, &format!("not {} ({mime})", noun(kind)));
            return Ok(None);
        }
        Ok(Some(Asset {
            data,
            mime,
            base: last,
            origin,
            location,
        }))
    }

    fn uri(&mut self, asset: &Asset) -> String {
        self.uris
            .entry(asset.location.clone())
            .or_insert_with(|| format!("data:{};base64,{}", asset.mime, STANDARD.encode(&asset.data)))
            .clone()
    }

    fn keep(&mut self, token: &str, reference: &str, location: &str) -> String {
        let kept = if remote(location) { location } else { reference }.to_string();
        self.kept.insert(kept.clone());
        token.replacen(reference, &kept, 1)
    }

    fn css(&mut self, text: &str, base: &str, depth: usize, seen: &HashSet<String>) -> Outcome<String> {
        let mut seen = seen.clone();
        seen.insert(base.to_string());
        let text = self.imports(&CHARSET.replace_all(text, ""), base, depth, &seen)?;
        if !self.assets {
            return Ok(text);
        }
        let faced = self.faces(&text)?;
        self.urls(&faced, base)
    }

    fn imports(&mut self, text: &str, base: &str, depth: usize, seen: &HashSet<String>) -> Outcome<String> {
        outside_comments(text, &IMPORT, |found| {
            let whole = found.get(0).map_or("", |m| m.as_str());
            let truthy = |name: &str| named(found, name).filter(|value| !value.is_empty());
            let reference = truthy("u").or_else(|| truthy("q")).unwrap_or_default();
            if skipped(Some(reference)) {
                return Ok(whole.to_string());
            }
            let location = self.locate(reference, base)?;
            if seen.contains(&location) || depth >= DEPTH {
                self.fail(&location, "import cycle or nesting too deep");
                return Ok(self.keep(whole, reference, &location));
            }
            let Some(asset) = self.load(reference, base, "stylesheet")? else {
                return Ok(self.keep(whole, reference, &location));
            };
            self.embed("stylesheet", &asset);
            let inner = self.css(&decode(&asset.data), &asset.base, depth + 1, seen)?;
            Ok(wrap(inner, named(found, "rest").unwrap_or_default()))
        })
    }

    fn faces(&mut self, text: &str) -> Outcome<String> {
        outside_comments(text, &FONT_FACE, |found| {
            let block = found.get(0).map_or("", |m| m.as_str());
            let Some(ranges) = unicode_ranges(block) else {
                return Ok(block.to_string());
            };
            if covers(&self.codepoints, &ranges) {
                return Ok(block.to_string());
            }
            self.faces_dropped += 1;
            for reference in css_refs(block) {
                let reference = reference.ok_or("'NoneType' object has no attribute 'strip'")?;
                self.unused.insert(compat::py_strip(&reference).to_string());
            }
            Ok(String::new())
        })
    }

    fn urls(&mut self, text: &str, base: &str) -> Outcome<String> {
        outside_comments(text, &URL, |found| {
            let whole = found.get(0).expect("match");
            let reference = url_reference(found).unwrap_or_default();
            let start = back_chars(text, whole.start(), 16);
            if skipped(Some(&reference)) || hit(&IMPORT_TAIL, &text[start..whole.start()]) {
                return Ok(whole.as_str().to_string());
            }
            let Some(asset) = self.load(&reference, base, "asset")? else {
                let location = self.locate(&reference, base)?;
                return Ok(self.keep(whole.as_str(), &reference, &location));
            };
            self.embed(if is_font(&asset.mime) { "font" } else { "image" }, &asset);
            Ok(format!("url({})", self.uri(&asset)))
        })
    }
}

fn characters(text: &str, scanned: &Scan, context: &mut Context, base: &str) -> Outcome<Vec<i128>> {
    let mut characters: BTreeSet<i128> = text.chars().map(|ch| ch as i128).collect();
    for tag in &scanned.tags {
        let (reference, kind) = match tag.name.as_str() {
            "script" => (tag.attr("src"), "script"),
            "link" if is_stylesheet(tag) => (tag.attr("href"), "stylesheet"),
            _ => continue,
        };
        let Some(reference) = reference.filter(|value| !skipped(Some(value))) else {
            continue;
        };
        if remote(&context.locate(reference, base)?) {
            continue;
        }
        if let Some(asset) = context.load(reference, base, kind)? {
            characters.extend(decode(&asset.data).chars().map(|ch| ch as i128));
        }
    }
    Ok(characters.into_iter().collect())
}

struct Page<'a> {
    text: &'a str,
    scanned: &'a Scan,
    base: String,
    name: String,
    edits: Vec<(usize, usize, String)>,
    tail: Vec<String>,
    sprites: HashMap<String, (String, BTreeSet<String>)>,
    sheet: IndexMap<String, String>,
    sprite_anchor: Option<usize>,
}

impl Page<'_> {
    fn line(&self, index: usize) -> usize {
        self.scanned.line(index)
    }

    fn build(&mut self, context: &mut Context) -> Outcome<String> {
        let scanned = self.scanned;
        for tag in &scanned.tags {
            match tag.name.as_str() {
                "link" => self.link(tag, context)?,
                "script" => self.script(tag, context)?,
                "style" if tag.inner.is_some() => {
                    let (start, end) = tag.inner.unwrap_or_default();
                    let css = context.css(&self.text[start..end], &self.base, 0, &HashSet::new())?;
                    self.edits.push((start, end, guard(&css, "style")));
                }
                _ => self.attributes(tag, context)?,
            }
        }
        if !self.sheet.is_empty() {
            let anchor = self.scanned.body_open.or(self.sprite_anchor).unwrap_or_default();
            let sheet = format!(
                "{SPRITE_SHEET_HEAD}{}</svg>",
                self.sheet.values().cloned().collect::<String>()
            );
            self.edits.push((anchor, anchor, sheet));
        }
        if !self.tail.is_empty() {
            let anchor = self.scanned.body_close.unwrap_or(self.text.len());
            self.edits.push((anchor, anchor, self.tail.concat()));
        }
        let mut edits = std::mem::take(&mut self.edits);
        edits.sort_by_key(|(start, end, _)| (*start, *end));
        let mut out = String::new();
        let mut cursor = 0;
        for (start, end, replacement) in edits {
            if start > cursor {
                out.push_str(&self.text[cursor..start]);
            }
            out.push_str(&replacement);
            cursor = cursor.max(end);
        }
        out.push_str(&self.text[cursor..]);
        Ok(out)
    }

    fn image(&mut self, reference: &str, kind: &str, context: &mut Context) -> Outcome<Option<String>> {
        if skipped(Some(reference)) {
            return Ok(None);
        }
        let Some(asset) = context.load(reference, &self.base, "image")? else {
            context.kept.insert(reference.to_string());
            return Ok(None);
        };
        context.embed(kind, &asset);
        Ok(Some(context.uri(&asset)))
    }

    fn srcset(&mut self, value: &str, context: &mut Context) -> Outcome<String> {
        let mut rebuilt = Vec::new();
        for (url, descriptor) in candidates(value) {
            let embedded = self.image(&url, "image", context)?.unwrap_or(url);
            rebuilt.push(compat::py_strip(&format!("{embedded} {descriptor}")).to_string());
        }
        Ok(rebuilt.join(", "))
    }

    fn sprite(&mut self, tag: &Tag, value: &str, context: &mut Context) -> Outcome<Option<String>> {
        if skipped(Some(value)) {
            return Ok(None);
        }
        let (reference, fragment) = value.split_once('#').unwrap_or((value, ""));
        if fragment.is_empty() {
            context.warn(
                &self.name,
                self.line(tag.start),
                "<use> names a whole file, not a symbol",
                Some(value),
            );
            return Ok(None);
        }
        let Some(asset) = context.load(reference, &self.base, "sprite")? else {
            context.kept.insert(value.to_string());
            return Ok(None);
        };
        if !self.sprites.contains_key(&asset.location) {
            let Some(cleaned) = sprite_markup(&asset.data) else {
                context.fail(&asset.location, "not a well-formed SVG without a DTD");
                context.kept.insert(value.to_string());
                return Ok(None);
            };
            if !cleaned.removed.is_empty() {
                let removed: BTreeSet<&String> = cleaned.removed.iter().collect();
                let listed = removed.into_iter().cloned().collect::<Vec<_>>().join(", ");
                let label = context.label(&asset.location);
                context.warn(
                    &label,
                    1,
                    &format!("removed from the sprite before inlining: {listed}"),
                    None,
                );
            }
            self.sprites
                .insert(asset.location.clone(), (cleaned.markup, cleaned.ids));
        }
        let (markup, ids) = self.sprites[&asset.location].clone();
        if !ids.contains(fragment) {
            context.fail(&asset.location, &format!("no #{fragment} in the sprite"));
            context.kept.insert(value.to_string());
            return Ok(None);
        }
        self.sheet.entry(asset.location.clone()).or_insert(markup);
        context.embed("sprite", &asset);
        if self.sprite_anchor.is_none() {
            self.sprite_anchor = Some(tag.svg_root.unwrap_or(tag.start));
        }
        Ok(Some(format!("#{fragment}")))
    }

    fn attribute(&mut self, tag: &Tag, key: &str, value: &str, context: &mut Context) -> Outcome<Option<String>> {
        let name = tag.name.as_str();
        if key == "style" && value.to_lowercase().contains("url(") {
            return context.css(value, &self.base, 0, &HashSet::new()).map(Some);
        }
        if key == "srcset" && (name == "img" || name == "source") {
            return self.srcset(value, context).map(Some);
        }
        let image_input = name == "input" && tag.attr("type").unwrap_or_default().to_lowercase() == "image";
        if (key == "src" && (name == "img" || image_input)) || (key == "poster" && name == "video") {
            return self.image(value, "image", context);
        }
        let link = key == "href" || key == "xlink:href";
        if link && name == "image" {
            return self.image(value, "image", context);
        }
        if link && name == "use" {
            return self.sprite(tag, value, context);
        }
        if ((key == "src" && MEDIA.contains(&name)) || (key == "data" && name == "object")) && !skipped(Some(value)) {
            context.warn(
                &self.name,
                self.line(tag.start),
                &format!("<{name}> is not bundled"),
                Some(value),
            );
        }
        Ok(None)
    }

    fn attributes(&mut self, tag: &Tag, context: &mut Context) -> Outcome<()> {
        let mut changed = tag.raw.clone();
        for (key, value) in &tag.pairs {
            let Some(value) = value else { continue };
            if let Some(replacement) = self.attribute(tag, key, value, context)?
                && replacement != *value
            {
                changed = set_attr(&changed, key, &replacement);
            }
        }
        if changed != tag.raw {
            self.edits.push((tag.start, tag.end, changed));
        }
        Ok(())
    }

    fn link(&mut self, tag: &Tag, context: &mut Context) -> Outcome<()> {
        let words = rel(tag);
        let Some(href) = tag.attr("href").filter(|href| !skipped(Some(href))) else {
            return Ok(());
        };
        if is_stylesheet(tag) {
            let Some(asset) = context.load(href, &self.base, "stylesheet")? else {
                context.kept.insert(href.to_string());
                return Ok(());
            };
            context.embed("stylesheet", &asset);
            let css = context.css(&decode(&asset.data), &asset.base, 0, &HashSet::new())?;
            let opening = match tag.attr("media").filter(|media| !media.is_empty()) {
                Some(media) => format!("<style media=\"{}\">", escape(media)),
                None => "<style>".into(),
            };
            self.edits
                .push((tag.start, tag.end, format!("{opening}{}</style>", guard(&css, "style"))));
        } else if any_of(&words, HINTS) {
            self.edits.push((tag.start, tag.end, String::new()));
            context
                .dropped
                .push(json!({"ref": href, "reason": "resource hint, pointless once everything is inline"}));
        } else if any_of(&words, ICON_RELS) {
            if let Some(embedded) = self.image(href, "icon", context)? {
                self.edits
                    .push((tag.start, tag.end, set_attr(&tag.raw, "href", &embedded)));
            }
        } else if words.contains("manifest") || words.contains("stylesheet") {
            let listed = words.iter().cloned().collect::<Vec<_>>().join(" ");
            let reason = format!("<link rel=\"{listed}\"> is not bundled");
            context.warn(&self.name, self.line(tag.start), &reason, Some(href));
        }
        Ok(())
    }

    fn scripted(
        &mut self,
        code: &str,
        label: &str,
        offset: usize,
        module: bool,
        context: &mut Context,
    ) -> Outcome<bool> {
        let line = |index: usize| offset + code[..index].matches('\n').count() + 1;
        for found in captures(&DYNAMIC, code) {
            let whole = found.get(0).expect("match");
            let call = named(&found, "call")
                .filter(|value| !value.is_empty())
                .or_else(|| named(&found, "worker"));
            let what = match call.filter(|value| !value.is_empty()) {
                Some(call) => format!("{call}()"),
                None => named(&found, "xhr").unwrap_or_default().to_string(),
            };
            context.warn(
                label,
                line(whole.start()),
                &format!("{what} at runtime, left as is"),
                None,
            );
        }
        let imports = if module {
            captures(&STATIC_IMPORT, code)
        } else {
            Vec::new()
        };
        let specifiers: HashSet<usize> = imports
            .iter()
            .filter_map(|found| found.get(1).map(|m| m.start()))
            .collect();
        for found in captures(&ASSET_LITERAL, code) {
            let Some(asset) = found.get(2) else { continue };
            let location = context.locate(asset.as_str(), &self.base)?;
            let path = if remote(&location) {
                None
            } else {
                context.inside(&location).0
            };
            if !specifiers.contains(&asset.start()) && path.is_some_and(|path| path.is_file()) {
                let reason = format!("{} is loaded by a script at runtime, left as is", asset.as_str());
                context.warn(label, line(asset.start()), &reason, None);
            }
        }
        for found in &imports {
            if let Some(specifier) = found.get(1) {
                let reason = format!("module imports {}, so it stays a reference", specifier.as_str());
                context.warn(label, line(specifier.start()), &reason, None);
            }
        }
        Ok(!imports.is_empty())
    }

    fn script(&mut self, tag: &Tag, context: &mut Context) -> Outcome<()> {
        let module = compat::py_strip(tag.attr("type").unwrap_or_default()).to_lowercase() == "module";
        let Some(src) = tag.attr("src") else {
            if let Some((start, end)) = tag.inner {
                let name = self.name.clone();
                let code = self.text[start..end].to_string();
                self.scripted(&code, &name, self.line(start) - 1, module, context)?;
            }
            return Ok(());
        };
        let Some(close) = tag.close.filter(|_| !skipped(Some(src))) else {
            return Ok(());
        };
        let Some(asset) = context.load(src, &self.base, "script")? else {
            context.kept.insert(src.to_string());
            return Ok(());
        };
        let code = decode(&asset.data);
        let label = context.label(&asset.location);
        let imports = if asset.origin == "local" {
            self.scripted(&code, &label, 0, module, context)?
        } else {
            let imports = module && hit(&STATIC_IMPORT, &code);
            if imports {
                context.warn(&label, 1, "module imports other modules, so it stays a reference", None);
            }
            imports
        };
        if imports {
            context.kept.insert(src.to_string());
            return Ok(());
        }
        context.embed("script", &asset);
        let dropped = |key: &str| SCRIPT_DROPPED.contains(&key) || (!module && key == "async");
        let kept: Vec<&(String, Option<String>)> = tag.pairs.iter().filter(|(key, _)| !dropped(key)).collect();
        let element = format!("{}{}</script>", opening("script", &kept), guard(&code, "script"));
        if !module && (tag.has("defer") || tag.has("async")) {
            self.edits.push((tag.start, close, String::new()));
            self.tail.push(element);
        } else {
            self.edits.push((tag.start, close, element));
        }
        Ok(())
    }
}

fn leftovers(text: &str) -> Outcome<Vec<Value>> {
    let scanned = scan(text)?;
    let mut found = Vec::new();
    let mut add = |reference: Option<&str>, place: String| {
        if let Some(reference) = reference.filter(|value| !skipped(Some(value))) {
            found.push(json!({"ref": compat::py_strip(reference), "in": place}));
        }
    };
    for tag in &scanned.tags {
        let name = tag.name.as_str();
        if NAVIGATION.contains(&name) {
            continue;
        }
        if name == "link" {
            let words = rel(tag);
            if any_of(&words, ICON_RELS)
                || words.contains("stylesheet")
                || words.contains("manifest")
                || is_stylesheet(tag)
            {
                add(tag.attr("href"), "<link>".into());
            }
            continue;
        }
        for key in ["src", "poster"] {
            add(tag.attr(key), format!("<{name}>"));
        }
        if name == "object" {
            add(tag.attr("data"), "<object>".into());
        }
        if name == "use" || name == "image" {
            let href = tag
                .attr("href")
                .filter(|value| !value.is_empty())
                .or_else(|| tag.attr("xlink:href"));
            add(href, format!("<{name}>"));
        }
        for (url, _) in candidates(tag.attr("srcset").unwrap_or_default()) {
            add(Some(&url), format!("<{name} srcset>"));
        }
        for reference in css_refs(tag.attr("style").unwrap_or_default()) {
            add(reference.as_deref(), format!("<{name} style>"));
        }
        if let Some((start, end)) = tag.inner.filter(|_| name == "style") {
            for reference in css_refs(&text[start..end]) {
                add(reference.as_deref(), "<style>".into());
            }
        }
    }
    Ok(found)
}

pub fn collect_css(html: &str, source: Option<&Path>) -> Outcome<String> {
    let scanned = scan(html)?;
    let mut context = source.map(|file| Context::new(file.parent().unwrap_or(file).to_path_buf(), false, 0, false));
    let base = source
        .map(|file| file.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut parts = Vec::new();
    for tag in &scanned.tags {
        if let Some((start, end)) = tag.inner.filter(|_| tag.name == "style") {
            let block = &html[start..end];
            parts.push(match context.as_mut() {
                Some(context) => context.css(block, &base, 0, &HashSet::new())?,
                None => block.to_string(),
            });
        } else if let Some(context) = context.as_mut().filter(|_| tag.name == "link" && is_stylesheet(tag))
            && let Some(href) = tag.attr("href").filter(|href| !skipped(Some(href)))
            && let Some(asset) = context.load(href, &base, "stylesheet")?
        {
            parts.push(context.css(&decode(&asset.data), &asset.base, 0, &HashSet::new())?);
        }
        if let Some(style) = tag.attr("style").filter(|style| !style.is_empty()) {
            parts.push(format!("{style};"));
        }
    }
    Ok(DATA_URL.replace_all(&parts.join("\n"), "url()").into_owned())
}

fn same_path(first: &Path, second: &Path) -> bool {
    py::path_key(first) == py::path_key(second)
}

pub fn bundle_mockup(mockup: &str, out: &str, remote_on: bool, max_kb: i64, root: &str) -> Outcome<Value> {
    let source = PathBuf::from(realpath(mockup));
    if !source.is_file() {
        return Err(format!("no mockup at {}", source.display()));
    }
    let folder = if root.is_empty() {
        source.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        PathBuf::from(realpath(root))
    };
    if !is_relative_to(&source, &folder) {
        return Err(format!("the mockup is not under {}", folder.display()));
    }
    let target = if out.is_empty() {
        source.with_file_name(format!("{}.bundle.html", py::stem(&source)))
    } else {
        PathBuf::from(realpath(out))
    };
    if same_path(&target, &source) {
        return Err("the output would overwrite the mockup".into());
    }
    let original = std::fs::read(&source).map_err(|error| error.to_string())?;
    let text = std::str::from_utf8(original.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&original))
        .map_err(|error| format!("'utf-8' codec can't decode: {error}"))?;
    let mut context = Context::new(folder, remote_on, max_kb.saturating_mul(1024), true);
    let scanned = scan(text)?;
    let base = source.to_string_lossy().into_owned();
    context.codepoints = characters(text, &scanned, &mut context, &base)?;
    let mut page = Page {
        text,
        scanned: &scanned,
        base: base.clone(),
        name: compat::file_name(&source),
        edits: Vec::new(),
        tail: Vec::new(),
        sprites: HashMap::new(),
        sheet: IndexMap::new(),
        sprite_anchor: None,
    };
    let built = page.build(&mut context)?;
    let written = !context.embedded.is_empty();
    let output = if written { built } else { text.to_string() };
    if written {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&target, output.as_bytes()).map_err(|error| error.to_string())?;
    }
    let left = leftovers(&output)?;
    let unexplained: Vec<&Value> = left
        .iter()
        .filter(|item| {
            let reference = item["ref"].as_str().unwrap_or_default();
            !context.kept.contains(reference) && !context.unused.contains(reference)
        })
        .collect();
    let assets: usize = context
        .embedded
        .values()
        .filter_map(|entry| entry["bytes"].as_u64())
        .sum::<u64>() as usize;
    Ok(json!({
        "mockup": base,
        "out": if written { Some(target.to_string_lossy().into_owned()) } else { None },
        "written": written,
        "bytes": {"html": original.len(), "assets": assets, "bundle": output.len()},
        "embedded": context.embedded.values().collect::<Vec<_>>(),
        "font_faces_dropped": context.faces_dropped,
        "dropped": context.dropped,
        "warnings": context.warnings,
        "failed": context.failed.values().collect::<Vec<_>>(),
        "left": left,
        "verified": unexplained.is_empty(),
        "unexplained": unexplained,
        "note": NOTE,
    }))
}
