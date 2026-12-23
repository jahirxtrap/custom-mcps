use std::fs;
use std::path::{Path, PathBuf};

use compat::{file_name, path_text, round_to, stem, suffix};
use lopdf::ObjectId;
use rayon::prelude::*;
use serde_json::{Value, json};

use crate::office::Package;
use crate::pdf_parts::Pdf;
use crate::photo::{self, Photo, Variant};

const MB: f64 = 1_000_000.0;
const LOSSLESS: &str = "lossless";
const SCREEN: &str = "screen";
const OFFICE: [&str; 13] = [
    ".pptx", ".ppsx", ".potx", ".pptm", ".docx", ".dotx", ".docm", ".xlsx", ".xlsm", ".odp", ".odt", ".ods", ".odg",
];
const IMAGES: [&str; 3] = [".jpg", ".jpeg", ".png"];
const PDF: &str = ".pdf";
const ATTEMPTS: usize = 4;
const HEAVY: usize = 500_000;
const SHOWN: usize = 5;

#[derive(Clone)]
enum File {
    Office(Package),
    Pdf(Box<Pdf>),
    Image { data: Vec<u8>, jpeg: bool },
}

enum Slot {
    Part(usize),
    Object(ObjectId),
    Whole,
}

struct Outcome {
    data: Vec<u8>,
    changed: Vec<Variant>,
    photos: usize,
}

fn megabytes(size: usize) -> f64 {
    round_to(size as f64 / MB, 2)
}

impl File {
    fn open(path: &Path) -> Result<Self, String> {
        let kind = suffix(&file_name(path)).to_lowercase();
        if OFFICE.contains(&kind.as_str()) {
            let package = Package::open(path)?;
            if package.signed() {
                return Err(format!(
                    "{} is digitally signed; compressing it would break the signature",
                    path_text(path)
                ));
            }
            return Ok(File::Office(package));
        }
        if kind == PDF {
            return Ok(File::Pdf(Box::new(Pdf::open(path)?)));
        }
        if IMAGES.contains(&kind.as_str()) {
            let data = fs::read(path).map_err(|error| format!("{}: {error}", path_text(path)))?;
            let jpeg = photo::is_jpeg(&data);
            if !jpeg && !photo::is_png(&data) {
                return Err(format!("{} is not a JPEG or PNG image", path_text(path)));
            }
            return Ok(File::Image { data, jpeg });
        }
        Err(format!(
            "compress takes PowerPoint, Word, Excel and OpenDocument files, PDFs, JPEGs and PNGs, not '{kind}'"
        ))
    }

    fn tidy(&mut self) {
        match self {
            File::Office(package) => {
                let packed: Vec<Option<Vec<u8>>> = photo::on_pool(|| {
                    package
                        .parts
                        .par_iter()
                        .map(|part| photo::lossless(&part.data))
                        .collect()
                });
                for (part, packed) in package.parts.iter_mut().zip(packed) {
                    if let Some(data) = packed {
                        part.data = data;
                    }
                }
            }
            File::Pdf(pdf) => pdf.tidy(),
            File::Image { data, .. } => {
                if let Some(packed) = photo::on_pool(|| photo::lossless(data)) {
                    *data = packed;
                }
            }
        }
    }

    fn photos(&self) -> (Vec<Slot>, Vec<Photo>) {
        match self {
            File::Office(package) => package
                .photos()
                .into_iter()
                .map(|(index, photo)| (Slot::Part(index), photo))
                .unzip(),
            File::Pdf(pdf) => pdf
                .photos()
                .into_iter()
                .map(|(id, photo)| (Slot::Object(id), photo))
                .unzip(),
            File::Image { data, jpeg } => {
                let photo = Photo {
                    size: data.len(),
                    data: data.clone(),
                    view: None,
                    png_allowed: true,
                    jpeg_allowed: *jpeg,
                };
                (vec![Slot::Whole], vec![photo])
            }
        }
    }

    fn put(&mut self, slot: &Slot, chosen: &Variant) {
        match (self, slot) {
            (File::Office(package), Slot::Part(index)) => package.put(*index, chosen),
            (File::Pdf(pdf), Slot::Object(id)) => pdf.put(*id, chosen),
            (File::Image { data, .. }, Slot::Whole) => data.clone_from(&chosen.data),
            _ => {}
        }
    }

    fn write(&self) -> Result<Vec<u8>, String> {
        match self {
            File::Office(package) => package.write(),
            File::Pdf(pdf) => pdf.write(),
            File::Image { data, .. } => Ok(data.clone()),
        }
    }

    fn other_weight(&self) -> Vec<Value> {
        let File::Office(package) = self else {
            return Vec::new();
        };
        let mut heavy: Vec<(&str, usize)> = package
            .parts
            .iter()
            .filter(|part| part.data.len() > HEAVY && !photo::is_jpeg(&part.data) && !photo::is_png(&part.data))
            .map(|part| (part.name.as_str(), part.data.len()))
            .collect();
        heavy.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
        heavy
            .into_iter()
            .take(SHOWN)
            .map(|(name, size)| json!({"part": name, "mb_unpacked": megabytes(size)}))
            .collect()
    }
}

fn applied(tidied: &File, slots: &[Slot], picks: Vec<Option<Variant>>) -> Result<Outcome, String> {
    let mut file = tidied.clone();
    let photos = picks.len();
    let mut changed = Vec::new();
    for (slot, pick) in slots.iter().zip(picks) {
        if let Some(chosen) = pick {
            file.put(slot, &chosen);
            changed.push(Variant {
                data: Vec::new(),
                ..chosen
            });
        }
    }
    Ok(Outcome {
        data: file.write()?,
        changed,
        photos,
    })
}

fn free_target(path: &Path, out_dir: &str) -> Result<PathBuf, String> {
    let folder = if out_dir.is_empty() {
        path.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        PathBuf::from(out_dir)
    };
    fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", path_text(&folder)))?;
    let whole = file_name(path);
    let (base, kind) = (stem(&whole), suffix(&whole));
    Ok((1..)
        .map(|attempt| match attempt {
            1 => folder.join(format!("{base}-compressed{kind}")),
            _ => folder.join(format!("{base}-compressed-{attempt}{kind}")),
        })
        .find(|target| !target.exists())
        .unwrap_or_default())
}

fn save(path: &Path, out_dir: &str, data: &[u8]) -> Result<String, String> {
    let target = free_target(path, out_dir)?;
    fs::write(&target, data).map_err(|error| format!("{}: {error}", path_text(&target)))?;
    Ok(path_text(&target))
}

fn describe(outcome: &Outcome) -> Value {
    let levels: Vec<f64> = outcome.changed.iter().map(|chosen| chosen.similarity).collect();
    let lowest = levels.iter().copied().fold(1.0, f64::min);
    let mean = if levels.is_empty() {
        1.0
    } else {
        levels.iter().sum::<f64>() / levels.len() as f64
    };
    json!({
        "photos": outcome.photos,
        "photos_changed": outcome.changed.len(),
        "similarity_mean": round_to(mean, 3),
        "similarity_lowest": round_to(lowest, 3),
    })
}

fn within(
    tidied: &File,
    slots: &[Slot],
    photos: &[Photo],
    plain: usize,
    limit: usize,
) -> Result<(Outcome, bool), String> {
    let heavy: usize = photos.iter().map(|photo| photo.size).sum();
    let mut budget = limit.saturating_sub(plain.saturating_sub(heavy));
    let mut best: Option<Outcome> = None;
    for _ in 0..ATTEMPTS {
        let (picks, reached) = photo::fit(photos, budget);
        let outcome = applied(tidied, slots, picks)?;
        let size = outcome.data.len();
        if best.as_ref().is_none_or(|known| size < known.data.len()) {
            best = Some(outcome);
        }
        if size <= limit || !reached {
            break;
        }
        budget = budget.saturating_sub(size - limit + (size - limit) / 4);
    }
    let best = best.ok_or("nothing to compress")?;
    let reached = best.data.len() <= limit;
    Ok((best, reached))
}

pub fn compress(path: &str, max_mb: f64, quality: &str, out_dir: &str) -> Result<Value, String> {
    let source = PathBuf::from(path);
    if !source.is_file() {
        return Err(format!("{} is not a file", compat::py_path(path)));
    }
    let quality = if quality.is_empty() { LOSSLESS } else { quality };
    if quality != LOSSLESS && quality != SCREEN {
        return Err(format!("quality is '{LOSSLESS}' or '{SCREEN}', not '{quality}'"));
    }
    if max_mb < 0.0 || !max_mb.is_finite() {
        return Err("max_mb is a size in MB, such as 5, or 0 for no limit".into());
    }
    let before = fs::metadata(&source).map_err(|error| format!("{path}: {error}"))?.len() as usize;
    let limit = (max_mb > 0.0).then_some((max_mb * MB) as usize);
    let mut report = json!({
        "source": path_text(&source),
        "before_mb": megabytes(before),
    });
    if let Some(limit) = limit
        && before <= limit
        && quality == LOSSLESS
    {
        report["result"] = json!("already_under_the_limit");
        report["note"] = json!("The file already fits, so nothing was written: deliver the original.");
        return Ok(report);
    }
    let mut file = File::open(&source)?;
    file.tidy();
    let plain = file.write()?;
    let (slots, photos) = file.photos();
    let other = file.other_weight();

    let fits = |size: usize| limit.is_none_or(|limit| size <= limit);
    let (outcome, mode, reached) = if quality == LOSSLESS && fits(plain.len()) {
        let count = photos.len();
        let untouched = Outcome {
            data: plain,
            changed: Vec::new(),
            photos: count,
        };
        (untouched, LOSSLESS, true)
    } else {
        let screen = if quality == SCREEN {
            Some(applied(&file, &slots, photo::screen(&photos))?)
        } else {
            None
        };
        match (screen, limit) {
            (Some(screen), limit) if limit.is_none_or(|limit| screen.data.len() <= limit) => (screen, SCREEN, true),
            (_, limit) => {
                let limit = limit.unwrap_or(before);
                let (outcome, reached) = within(&file, &slots, &photos, plain.len(), limit)?;
                (outcome, "limit", reached)
            }
        }
    };
    let after = outcome.data.len();
    report["mode"] = json!(mode);
    if limit.is_none() && mode == LOSSLESS {
        let spent: usize = photos.iter().map(|photo| photo.size).sum();
        let lighter: usize = photo::screen(&photos)
            .iter()
            .zip(&photos)
            .map(|(pick, photo)| pick.as_ref().map_or(photo.size, |pick| pick.data.len()))
            .sum();
        let estimate = after - spent.min(after) + lighter;
        if (estimate as f64) < after as f64 * 0.95 {
            report["with_quality_screen_mb"] = json!(megabytes(estimate));
        }
    }
    if after >= before {
        report["result"] = json!("nothing_to_gain");
        report["note"] = json!("The result would not be smaller, so nothing was written: deliver the original.");
        return Ok(report);
    }
    report["path"] = json!(save(&source, out_dir, &outcome.data)?);
    report["after_mb"] = json!(megabytes(after));
    report["saved_percent"] = json!(round_to(100.0 * (before - after) as f64 / before as f64, 1));
    report["quality"] = describe(&outcome);
    report["result"] = json!(if reached { "written" } else { "over_the_limit" });
    if !reached {
        report["note"] = json!(
            "This is the smallest the photos can go without looking bad, and it is still over the limit: split the file, \
            remove photos, or look at `other_weight`."
        );
    }
    if !other.is_empty() {
        report["other_weight"] = json!(other);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_never_overwrites_a_file() {
        let folder = std::env::temp_dir().join(format!("compress-{}", compat::uuid_hex()));
        fs::create_dir_all(&folder).expect("folder");
        let source = folder.join("deck.pptx");
        let first = free_target(&source, "").expect("target");
        assert_eq!(file_name(&first), "deck-compressed.pptx");
        fs::write(&first, b"x").expect("file");
        assert_eq!(
            file_name(&free_target(&source, "").expect("target")),
            "deck-compressed-2.pptx"
        );
        fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn a_strange_request_is_refused_with_the_reason() {
        assert!(
            compress("missing.pptx", 5.0, "", "")
                .unwrap_err()
                .contains("is not a file")
        );
        let path = std::env::temp_dir().join(format!("note-{}.txt", compat::uuid_hex()));
        fs::write(&path, "text").expect("file");
        let shown = path_text(&path);
        assert!(compress(&shown, 0.0, "tiny", "").unwrap_err().contains("quality is"));
        assert!(compress(&shown, 0.0, "", "").unwrap_err().contains("compress takes"));
        fs::remove_file(&path).ok();
    }
}
