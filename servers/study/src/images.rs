use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

use compat::{path_text, py_strip};
use fancy_regex::Regex;
use serde_json::{Value, json};
use tiny_skia::{Paint, Pixmap, Rect, Transform};
use web::net::{Failure, open_as};
use web::url::quote_plus;

use crate::draw::{Font, color, font_data, opaque, wrap, write_text};
use crate::photo::{self, Pixels};

const AGENT: &str = concat!(
    "study-mcp/",
    env!("CARGO_PKG_VERSION"),
    " (MCP server for study work; image search)"
);
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_IMAGE: u64 = 80 << 20;
const COMMONS: &str = "https://commons.wikimedia.org/w/api.php?format=json&formatversion=2&action=query";
const COMMONS_SEARCH: &str = "https://commons.wikimedia.org/w/rest.php/v1/search/page";
const COMMONS_PAGE: &str = "https://commons.wikimedia.org/?curid=";
const OPENVERSE: &str = "https://api.openverse.org/v1/images/";
const DETAILS: &str = "prop=imageinfo&iiprop=url%7Csize%7Cmime%7Cextmetadata&iiextmetadatafilter=\
LicenseShortName%7CArtist%7CLicenseUrl%7CObjectName";
const WIDTHS: [u32; 5] = [960, 1280, 1920, 2560, 3840];
const THUMB: u32 = 500;
const ASKED: usize = 50;
const MOST: usize = 24;
const DEFAULT_COUNT: usize = 12;
const PER_AUTHOR: usize = 2;
const DEFAULT_WIDTH: u32 = 1200;
const DEFAULT_PIXELS: u32 = 1920;
const DRAWN_WIDTH: u32 = 600;
const WIDE: f64 = 1.15;
const TITLE: usize = 90;
const NAME: usize = 60;
const COLUMNS: usize = 4;
const CELL: (u32, u32) = (380, 250);
const CAPTION: u32 = 52;
const GAP: u32 = 12;
const SHEET_QUALITY: u8 = 84;
const FETCH_QUALITY: u8 = 90;
const AT_ONCE: usize = 4;
const DRAWN: [&str; 4] = ["diagram", "illustration", "map", "logo"];
const CREDITS: &str = "credits.md";

static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("pattern"));
static FREE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\A(cc0|cc-zero|public domain|pd\b|no restrictions)").expect("pattern"));
static CREDIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\Acc[ -]by(-sa)?[ -]\d").expect("pattern"));

pub struct Wanted<'a> {
    pub subject: &'a str,
    pub kind: &'a str,
    pub license: &'a str,
    pub orientation: &'a str,
    pub min_width: u32,
    pub count: usize,
    pub out_dir: &'a str,
}

struct Candidate {
    id: String,
    title: String,
    author: String,
    license: String,
    license_url: String,
    page: String,
    file: String,
    thumb: String,
    width: u32,
    height: u32,
    source: &'static str,
}

pub struct Found {
    pub report: Value,
    pub sheet: Option<(Vec<u8>, String)>,
}

trait Net: Sync {
    fn get(&self, url: &str) -> Result<Vec<u8>, String>;
}

struct Web;

impl Net for Web {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut opened = open_as(AGENT, url, TIMEOUT, "*/*").map_err(|failure| match failure {
            Failure::Status { code: 429, .. } => "it asks for fewer requests; try again in a few minutes".to_string(),
            other => other.text(),
        })?;
        opened
            .response
            .body_mut()
            .with_config()
            .limit(MAX_IMAGE)
            .read_to_vec()
            .map_err(|error| error.to_string())
    }
}

fn json_from(net: &dyn Net, url: &str) -> Result<Value, String> {
    let answer: Value =
        serde_json::from_slice(&net.get(url)?).map_err(|_| "it did not answer with data".to_string())?;
    match answer.get("error") {
        Some(error) => Err(compat::clip(
            error["info"].as_str().unwrap_or("it refused the search"),
            TITLE,
        )),
        None => Ok(answer),
    }
}

fn plain(text: &str) -> String {
    let bare = TAGS.replace_all(text, " ");
    let decoded = bare
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    compat::clip(&compat::py_split(&decoded).join(" "), TITLE)
}

fn matches(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

impl Candidate {
    fn from_commons(page: &Value) -> Option<Self> {
        let info = page["imageinfo"].get(0)?;
        let meta = |key: &str| plain(info["extmetadata"][key]["value"].as_str().unwrap_or_default());
        let license = meta("LicenseShortName");
        if !matches(&FREE, &license) && !matches(&CREDIT, &license) {
            return None;
        }
        let file = page["title"].as_str()?.trim_start_matches("File:");
        let title = Some(meta("ObjectName"))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| compat::stem(file).replace('_', " "));
        Some(Self {
            id: format!("commons:{}", page["pageid"].as_u64()?),
            title,
            author: meta("Artist"),
            license,
            license_url: meta("LicenseUrl"),
            page: info["descriptionurl"].as_str()?.to_string(),
            file: info["url"].as_str()?.to_string(),
            thumb: info["thumburl"].as_str().or(info["url"].as_str())?.to_string(),
            width: info["width"].as_u64()? as u32,
            height: info["height"].as_u64()? as u32,
            source: "Wikimedia Commons",
        })
    }

    fn from_openverse(entry: &Value) -> Option<Self> {
        let text = |key: &str| plain(entry[key].as_str().unwrap_or_default());
        let version = text("license_version");
        let license = match entry["license"].as_str()? {
            "cc0" => "CC0".to_string(),
            "pdm" => "Public domain".to_string(),
            kind @ ("by" | "by-sa") => format!("CC {} {version}", kind.to_uppercase()),
            _ => return None,
        };
        Some(Self {
            id: format!("openverse:{}", entry["id"].as_str()?),
            title: text("title"),
            author: text("creator"),
            license,
            license_url: entry["license_url"].as_str().unwrap_or_default().to_string(),
            page: entry["foreign_landing_url"].as_str()?.to_string(),
            file: entry["url"].as_str()?.to_string(),
            thumb: entry["thumbnail"].as_str().or(entry["url"].as_str())?.to_string(),
            width: entry["width"].as_u64().unwrap_or(0) as u32,
            height: entry["height"].as_u64().unwrap_or(0) as u32,
            source: "Openverse",
        })
    }

    fn needs_credit(&self) -> bool {
        !matches(&FREE, &self.license)
    }

    fn credit(&self) -> String {
        let author = if self.author.is_empty() {
            "unknown author"
        } else {
            &self.author
        };
        let terms = if self.license_url.is_empty() {
            self.license.clone()
        } else {
            format!("{} ({})", self.license, self.license_url)
        };
        format!("\"{}\" by {author}, {terms}, {}", self.title, self.page)
    }

    fn fits(&self, wanted: &Wanted, drawn: bool) -> bool {
        let ratio = f64::from(self.width) / f64::from(self.height.max(1));
        let turned = match wanted.orientation {
            "landscape" => ratio >= WIDE,
            "portrait" => ratio <= 1.0 / WIDE,
            "square" => ratio < WIDE && ratio > 1.0 / WIDE,
            _ => true,
        };
        let vector = self.file.to_lowercase().ends_with(".svg");
        let least = if drawn {
            wanted.min_width.min(DRAWN_WIDTH)
        } else {
            wanted.min_width
        };
        turned && (vector || self.width >= least) && !(wanted.license == "no_credit" && self.needs_credit())
    }

    fn describe(&self, number: usize) -> Value {
        json!({
            "n": number,
            "id": self.id,
            "title": self.title,
            "author": self.author,
            "license": self.license,
            "credit_needed": self.needs_credit(),
            "size": format!("{}x{}", self.width, self.height),
            "source": self.source,
            "page": self.page,
        })
    }
}

fn commons_pages(net: &dyn Net, pick: &str, width: u32) -> Result<Vec<Value>, String> {
    let answer = json_from(net, &format!("{COMMONS}&{pick}&{DETAILS}&iiurlwidth={width}"))?;
    Ok(answer["query"]["pages"].as_array().cloned().unwrap_or_default())
}

fn search_commons(net: &dyn Net, subject: &str, drawn: bool) -> Result<Vec<Candidate>, String> {
    let kinds = if drawn { "bitmap|drawing" } else { "bitmap" };
    let query = quote_plus(&format!("{subject} filetype:{kinds}"));
    let listed = json_from(net, &format!("{COMMONS_SEARCH}?q={query}&limit={ASKED}")).map(|answer| {
        let ids: Vec<u64> = answer["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|page| page["id"].as_u64())
            .collect();
        ids
    });
    let mut found = match listed {
        Ok(ids) if ids.is_empty() => return Ok(Vec::new()),
        Ok(ids) => {
            let joined: Vec<String> = ids.iter().map(u64::to_string).collect();
            let mut pages = commons_pages(net, &format!("pageids={}", joined.join("%7C")), THUMB)?;
            let rank = |page: &Value| ids.iter().position(|id| page["pageid"].as_u64() == Some(*id));
            pages.sort_by_key(|page| rank(page).unwrap_or(ids.len()));
            pages
        }
        Err(_) => {
            let pick = format!("generator=search&gsrnamespace=6&gsrlimit={ASKED}&gsrsearch={query}");
            let mut pages = commons_pages(net, &pick, THUMB)?;
            pages.sort_by_key(|page| page["index"].as_u64().unwrap_or(u64::MAX));
            pages
        }
    };
    Ok(found
        .drain(..)
        .filter_map(|page| Candidate::from_commons(&page))
        .collect())
}

fn search_openverse(net: &dyn Net, wanted: &Wanted) -> Result<Vec<Candidate>, String> {
    let license = if wanted.license == "no_credit" {
        "cc0,pdm"
    } else {
        "cc0,pdm,by,by-sa"
    };
    let ratio = match wanted.orientation {
        "landscape" => "&aspect_ratio=wide",
        "portrait" => "&aspect_ratio=tall",
        "square" => "&aspect_ratio=square",
        _ => "",
    };
    let query = quote_plus(wanted.subject);
    let answer = json_from(
        net,
        &format!("{OPENVERSE}?q={query}&license={license}&page_size=20{ratio}"),
    )?;
    Ok(answer["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["source"].as_str() != Some("wikimedia"))
        .filter_map(Candidate::from_openverse)
        .collect())
}

fn side_by_side<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let mut done = Vec::with_capacity(items.len());
    for group in items.chunks(AT_ONCE) {
        thread::scope(|scope| {
            let running: Vec<_> = group.iter().map(|item| scope.spawn(|| work(item))).collect();
            done.extend(running.into_iter().filter_map(|thread| thread.join().ok()));
        });
    }
    done
}

fn blit(pixmap: &mut Pixmap, image: &Pixels, left: u32, top: u32) {
    let across = pixmap.width() as usize * 4;
    let data = pixmap.data_mut();
    for row in 0..image.height as usize {
        for column in 0..image.width as usize {
            let from = (row * image.width as usize + column) * image.channels;
            let to = (top as usize + row) * across + (left as usize + column) * 4;
            let pixel = &image.buffer[from..from + image.channels];
            let (rgb, alpha) = match pixel {
                [gray] => ([*gray; 3], 255u16),
                [r, g, b] => ([*r, *g, *b], 255),
                [r, g, b, a] => ([*r, *g, *b], u16::from(*a)),
                _ => continue,
            };
            for (offset, channel) in rgb.into_iter().enumerate() {
                data[to + offset] = ((u16::from(channel) * alpha + 255 * (255 - alpha)) / 255) as u8;
            }
            data[to + 3] = 255;
        }
    }
}

fn contact_sheet(found: &[Candidate], thumbs: &[Option<Pixels>]) -> Result<(Vec<u8>, u32, u32), String> {
    let columns = COLUMNS.min(found.len().max(1)) as u32;
    let rows = (found.len() as u32).div_ceil(columns);
    let width = GAP + columns * (CELL.0 + GAP);
    let height = GAP + rows * (CELL.1 + CAPTION + GAP);
    let mut pixmap = Pixmap::new(width, height).ok_or("cannot draw the sheet")?;
    pixmap.fill(color((255, 255, 255)));
    let (small, bold) = (font_data(false)?, font_data(true)?);
    let (label, number) = (Font::new(small, 14)?, Font::new(bold, 20)?);
    let mut shade = Paint::default();
    shade.set_color(color((236, 238, 241)));
    for (index, (candidate, thumb)) in found.iter().zip(thumbs).enumerate() {
        let left = GAP + index as u32 % columns * (CELL.0 + GAP);
        let top = GAP + index as u32 / columns * (CELL.1 + CAPTION + GAP);
        if let Some(cell) = Rect::from_xywh(left as f32, top as f32, CELL.0 as f32, CELL.1 as f32) {
            pixmap.fill_rect(cell, &shade, Transform::identity(), None);
        }
        if let Some(image) = thumb {
            blit(
                &mut pixmap,
                image,
                left + (CELL.0 - image.width) / 2,
                top + (CELL.1 - image.height) / 2,
            );
        }
        let at = f64::from(top + CELL.1 + 6);
        write_text(
            &mut pixmap,
            &number,
            (f64::from(left), at),
            &format!("{}", index + 1),
            (20, 24, 32),
        );
        let title = wrap(&label, &candidate.title, f64::from(CELL.0) - 44.0);
        write_text(
            &mut pixmap,
            &label,
            (f64::from(left) + 36.0, at),
            &title[0],
            (20, 24, 32),
        );
        let facts = format!("{}, {}x{}", candidate.license, candidate.width, candidate.height);
        write_text(
            &mut pixmap,
            &label,
            (f64::from(left) + 36.0, at + 20.0),
            &facts,
            (96, 102, 112),
        );
    }
    let picture = Pixels {
        buffer: opaque(&pixmap),
        width,
        height,
        channels: 3,
    };
    let data = photo::encoded(&picture, SHEET_QUALITY).ok_or("cannot encode the sheet")?;
    Ok((data, width, height))
}

fn thumbnail(net: &dyn Net, candidate: &Candidate) -> Option<Pixels> {
    let image = photo::open(&net.get(&candidate.thumb).ok()?)?;
    let scale = (f64::from(CELL.0) / f64::from(image.width)).min(f64::from(CELL.1) / f64::from(image.height));
    let size = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    photo::resized(&image, size(image.width).min(CELL.0), size(image.height).min(CELL.1))
}

fn varied(found: Vec<Candidate>, count: usize) -> Vec<Candidate> {
    let mut taken: HashMap<String, usize> = HashMap::new();
    let (mut first, rest): (Vec<Candidate>, Vec<Candidate>) = found.into_iter().partition(|candidate| {
        let seen = taken.entry(candidate.author.clone()).or_insert(0);
        *seen += 1;
        *seen <= PER_AUTHOR
    });
    first.extend(rest);
    first.truncate(count);
    first
}

fn by_hand(subject: &str) -> Value {
    let q = quote_plus(subject);
    json!([
        format!("https://commons.wikimedia.org/w/index.php?search={q}&title=Special:MediaSearch&type=image"),
        format!("https://openverse.org/search?q={q}"),
        format!("https://www.google.com/search?tbm=isch&tbs=il:cl&q={q}"),
    ])
}

fn search_with(net: &dyn Net, wanted: &Wanted) -> Result<Found, String> {
    let subject = py_strip(wanted.subject);
    if subject.is_empty() {
        return Err("say what the image must show in 'subject'".into());
    }
    if !matches!(wanted.license, "" | "any" | "no_credit") {
        return Err(format!("license is 'any' or 'no_credit', not '{}'", wanted.license));
    }
    if !matches!(wanted.orientation, "" | "landscape" | "portrait" | "square") {
        return Err(format!(
            "orientation is 'landscape', 'portrait' or 'square', not '{}'",
            wanted.orientation
        ));
    }
    let drawn = DRAWN.contains(&wanted.kind);
    let count = wanted.count.clamp(1, MOST);
    let mut unavailable = serde_json::Map::new();
    let mut found = Vec::new();
    match search_commons(net, subject, drawn) {
        Ok(more) => found.extend(more.into_iter().filter(|candidate| candidate.fits(wanted, drawn))),
        Err(reason) => {
            unavailable.insert("Wikimedia Commons".into(), json!(reason));
        }
    }
    if found.len() < count {
        match search_openverse(net, wanted) {
            Ok(more) => found.extend(more.into_iter().filter(|candidate| candidate.fits(wanted, drawn))),
            Err(reason) => {
                unavailable.insert("Openverse".into(), json!(reason));
            }
        }
    }
    let found = varied(found, count);
    let candidates: Vec<Value> = found
        .iter()
        .enumerate()
        .map(|(index, candidate)| candidate.describe(index + 1))
        .collect();
    let mut report = json!({"subject": subject, "candidates": candidates});
    if !unavailable.is_empty() {
        report["unavailable"] = Value::Object(unavailable);
    }
    if found.is_empty() {
        report["note"] = json!(
            "Nothing usable: try fewer or other words (English finds the most), a lower min_width, or search these pages \
            by hand and check the license on the file's page."
        );
        report["by_hand"] = by_hand(subject);
        return Ok(Found { report, sheet: None });
    }
    report["next"] = json!("Look at the sheet, pick by number, and download with image_fetch(ids=...).");
    let thumbs = side_by_side(&found, |candidate| thumbnail(net, candidate));
    let (data, width, height) = contact_sheet(&found, &thumbs)?;
    let target = compat::scratch("images", "jpg", wanted.out_dir)?;
    fs::write(&target, &data).map_err(|error| format!("{}: {error}", path_text(&target)))?;
    let line = format!("path={} mime=image/jpeg size={width}x{height}", path_text(&target));
    Ok(Found {
        report,
        sheet: Some((data, line)),
    })
}

fn look_up(net: &dyn Net, id: &str, max_px: u32) -> Result<Candidate, String> {
    let unusable = || format!("{id} has no license that allows reuse, or no longer exists");
    if let Some(page) = id.strip_prefix("commons:").and_then(|page| page.parse::<u64>().ok()) {
        let width = WIDTHS
            .iter()
            .rev()
            .find(|width| **width <= max_px)
            .copied()
            .unwrap_or(WIDTHS[0]);
        let pages = commons_pages(net, &format!("pageids={page}"), width)?;
        return pages
            .iter()
            .find(|found| found["pageid"].as_u64() == Some(page))
            .and_then(Candidate::from_commons)
            .ok_or_else(unusable);
    }
    if let Some(entry) = id.strip_prefix("openverse:") {
        let safe = entry.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-');
        if safe && !entry.is_empty() {
            let answer = json_from(net, &format!("{OPENVERSE}{entry}/"))?;
            return Candidate::from_openverse(&answer).ok_or_else(unusable);
        }
    }
    Err(format!("'{id}' is not an id from image_search, such as {COMMONS_PAGE}"))
}

fn slug(title: &str) -> String {
    let kept: String = title
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let joined = compat::py_split(&kept).join("-");
    let short: String = joined.chars().take(NAME).collect();
    let short = short.trim_matches('-').to_string();
    if short.is_empty() { "image".into() } else { short }
}

fn free_path(folder: &Path, stem: &str, kind: &str) -> PathBuf {
    (1..)
        .map(|attempt| match attempt {
            1 => folder.join(format!("{stem}.{kind}")),
            _ => folder.join(format!("{stem}-{attempt}.{kind}")),
        })
        .find(|path| !path.exists())
        .unwrap_or_default()
}

fn note_credit(folder: &Path, file: &str, credit: &str) -> Result<(), String> {
    let path = folder.join(CREDITS);
    let known = fs::read_to_string(&path).unwrap_or_else(|_| "# Image credits\n\n".into());
    fs::write(&path, format!("{known}- `{file}`: {credit}\n")).map_err(|error| format!("{}: {error}", path_text(&path)))
}

struct Fetched {
    candidate: Candidate,
    data: Vec<u8>,
    size: (u32, u32),
}

fn fetch_one(net: &dyn Net, id: &str, max_px: u32) -> Result<Fetched, String> {
    let candidate = look_up(net, id, max_px)?;
    let smaller = candidate.source == "Wikimedia Commons" && candidate.width > max_px;
    let drawing = candidate.file.to_lowercase().ends_with(".svg");
    let url = if smaller || drawing {
        &candidate.thumb
    } else {
        &candidate.file
    };
    let data = net.get(url)?;
    let size = photo::dimensions(&data).ok_or("the file is not an image")?;
    if size.0 <= max_px {
        return Ok(Fetched { candidate, data, size });
    }
    let image = photo::open(&data).ok_or("the file is not an image")?;
    let height = (f64::from(size.1) * f64::from(max_px) / f64::from(size.0))
        .round()
        .max(1.0) as u32;
    let fitted = photo::resized(&image, max_px, height).ok_or("the image could not be scaled")?;
    let packed = if fitted.channels == 4 || photo::is_png(&data) {
        photo::png_of(&fitted)
    } else {
        photo::encoded(&fitted, FETCH_QUALITY)
    };
    Ok(Fetched {
        candidate,
        data: packed.ok_or("the image could not be scaled")?,
        size: (max_px, height),
    })
}

fn fetch_with(net: &dyn Net, ids: &str, out_dir: &str, max_px: u32) -> Result<Value, String> {
    let wanted: Vec<&str> = ids
        .split(',')
        .map(py_strip)
        .filter(|id| !id.is_empty())
        .take(MOST)
        .collect();
    if wanted.is_empty() || out_dir.is_empty() {
        return Err("give the ids from image_search and the out_dir to save them in".into());
    }
    let max_px = if max_px == 0 { DEFAULT_PIXELS } else { max_px };
    let folder = PathBuf::from(out_dir);
    fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", path_text(&folder)))?;
    let mut saved = Vec::new();
    let mut failed = serde_json::Map::new();
    for (id, outcome) in wanted
        .iter()
        .zip(side_by_side(&wanted, |id| fetch_one(net, id, max_px)))
    {
        let Fetched { candidate, data, size } = match outcome {
            Ok(got) => got,
            Err(reason) => {
                failed.insert((*id).into(), json!(reason));
                continue;
            }
        };
        let kind = if photo::is_png(&data) {
            "png"
        } else if photo::is_jpeg(&data) {
            "jpg"
        } else {
            failed.insert((*id).into(), json!("its format cannot go in a document"));
            continue;
        };
        let target = free_path(&folder, &slug(&candidate.title), kind);
        fs::write(&target, &data).map_err(|error| format!("{}: {error}", path_text(&target)))?;
        note_credit(&folder, &compat::file_name(&target), &candidate.credit())?;
        saved.push(json!({
            "id": id,
            "path": path_text(&target),
            "size": format!("{}x{}", size.0, size.1),
            "credit_needed": candidate.needs_credit(),
            "credit": candidate.credit(),
        }));
    }
    let mut report = json!({"saved": saved, "credits": path_text(&folder.join(CREDITS))});
    if !failed.is_empty() {
        report["failed"] = Value::Object(failed);
    }
    Ok(report)
}

pub fn image_search(wanted: &Wanted) -> Result<Found, String> {
    search_with(
        &Web,
        &Wanted {
            count: if wanted.count == 0 { DEFAULT_COUNT } else { wanted.count },
            min_width: if wanted.min_width == 0 {
                DEFAULT_WIDTH
            } else {
                wanted.min_width
            },
            ..*wanted
        },
    )
}

pub fn image_fetch(ids: &str, out_dir: &str, max_px: u32) -> Result<Value, String> {
    fetch_with(&Web, ids, out_dir, max_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        busy: bool,
    }

    fn picture() -> Vec<u8> {
        photo::encoded(
            &Pixels {
                buffer: (0..1600u32 * 900).flat_map(|at| [(at % 251) as u8, 90, 140]).collect(),
                width: 1600,
                height: 900,
                channels: 3,
            },
            70,
        )
        .expect("encodes")
    }

    fn page(id: u64, license: &str, width: u32) -> Value {
        json!({"pageid": id, "title": format!("File:Team_{id}.jpg"), "index": id, "imageinfo": [{
            "url": "https://upload.example/full.jpg", "thumburl": "https://upload.example/thumb.jpg",
            "descriptionurl": format!("https://commons.example/{id}"), "width": width, "height": 900,
            "extmetadata": {"LicenseShortName": {"value": license}, "Artist": {"value": "<a href='x'>Ana &amp; Co</a>"}}
        }]})
    }

    impl Net for Fake {
        fn get(&self, url: &str) -> Result<Vec<u8>, String> {
            let answer = if url.starts_with("https://upload.example/") {
                return Ok(picture());
            } else if url.contains("rest.php") {
                if self.busy {
                    return Err("HTTP 503".into());
                }
                json!({"pages": [{"id": 7}, {"id": 5}, {"id": 9}, {"id": 4}]})
            } else if url.contains("generator=search") {
                json!({"error": {"info": "Search is currently too busy."}})
            } else if url.starts_with(COMMONS) {
                json!({"query": {"pages": [
                    page(4, "CC BY-NC 4.0", 3000), page(5, "CC BY-SA 4.0", 1600), page(7, "Public domain", 1600),
                    page(9, "CC0", 600)
                ]}})
            } else {
                json!({"results": [{"id": "ab-12", "title": "Court", "creator": "Eva", "license": "by",
                    "license_version": "2.0", "foreign_landing_url": "https://flickr.example/1",
                    "url": "https://upload.example/a.jpg", "width": 1600, "height": 900, "source": "flickr"}]})
            };
            Ok(answer.to_string().into_bytes())
        }
    }

    fn wanted(license: &'static str, out_dir: &'static str) -> Wanted<'static> {
        Wanted {
            subject: "football team",
            kind: "",
            license,
            orientation: "landscape",
            min_width: 1200,
            count: 2,
            out_dir,
        }
    }

    fn ids(found: &Found) -> Vec<String> {
        found.report["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["id"].as_str().map(String::from))
            .collect()
    }

    #[test]
    fn only_reusable_images_of_the_right_size_are_offered_in_order() {
        let found = search_with(&Fake { busy: false }, &wanted("any", "")).expect("finds");
        assert_eq!(ids(&found), ["commons:7", "commons:5"]);
        assert_eq!(found.report["candidates"][0]["credit_needed"], false);
        assert_eq!(found.report["candidates"][1]["author"], "Ana & Co");
        let (sheet, line) = found.sheet.expect("sheet");
        assert!(photo::is_jpeg(&sheet) && line.contains("mime=image/jpeg"));
        let free = search_with(&Fake { busy: false }, &wanted("no_credit", "")).expect("finds");
        assert_eq!(ids(&free)[0], "commons:7");
    }

    #[test]
    fn a_busy_source_is_named_and_the_other_answers() {
        let found = search_with(&Fake { busy: true }, &wanted("any", "")).expect("finds");
        assert_eq!(ids(&found), ["openverse:ab-12"]);
        let reason = found.report["unavailable"]["Wikimedia Commons"]
            .as_str()
            .expect("reason");
        assert!(reason.contains("too busy"));
    }

    #[test]
    fn a_download_brings_its_credit() {
        let folder = std::env::temp_dir().join(format!("fetch-{}", compat::uuid_hex()));
        let report = fetch_with(&Fake { busy: false }, "commons:5, nonsense", &path_text(&folder), 800).expect("saves");
        assert_eq!(report["saved"][0]["size"], "800x450");
        assert!(report["failed"]["nonsense"].is_string());
        let credits = fs::read_to_string(folder.join(CREDITS)).expect("credits");
        assert!(credits.contains("`team-") && credits.contains("by Ana & Co"));
        fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn names_are_safe_for_any_system() {
        assert_eq!(slug("A/B: \"Test\"? (2024)"), "a-b-test-2024");
        assert_eq!(slug("***"), "image");
    }
}
