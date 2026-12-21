mod analysis;
mod audio;
mod guide;
mod random;
mod spec;
mod synth;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use compat::{failed, path_text, python_float, reply};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::audio::{Clip, Settings};

const PNG: &str = "png";
const PNG_MIME: &str = "image/png";
const DEFAULT_MIME: &str = "audio/ogg";
const MIME: &[(&str, &str)] = &[
    ("ogg", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("wav", "audio/wav"),
    ("mp3", "audio/mpeg"),
    ("flac", "audio/flac"),
];
const ENCODE_CHANNELS: i64 = 1;
const ENCODE_QUALITY: i64 = 5;

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SynthArgs {
    spec: String,
    #[serde(default)]
    out_dir: String,
    #[serde(default = "auto")]
    encoder: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct BankArgs {
    specs: String,
    out_dir: String,
    #[serde(default = "auto")]
    encoder: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct WaveformArgs {
    path: String,
    #[serde(default)]
    out_dir: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct EncodeArgs {
    path: String,
    fmt: String,
    #[serde(default)]
    out: String,
    #[serde(default = "auto")]
    encoder: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PathArgs {
    path: String,
}

fn auto() -> String {
    "auto".into()
}

fn preview(clip: &Clip, out_dir: &str) -> Result<(PathBuf, ContentBlock), String> {
    let bytes = audio::png(&audio::waveform(&clip.samples))?;
    let path = compat::scratch("waveform", PNG, out_dir)?;
    fs::write(&path, &bytes).map_err(|error| format!("{}: {error}", path_text(&path)))?;
    Ok((path, ContentBlock::image(STANDARD.encode(bytes), PNG_MIME)))
}

fn audio_result(native: &Path, out_dir: &str) -> Result<CallToolResult, String> {
    let clip = audio::read(native)?;
    let (preview_path, image) = preview(&clip, out_dir)?;
    let report = audio::inspect(&clip);
    let extension = compat::suffix(&compat::file_name(native))
        .trim_start_matches('.')
        .to_lowercase();
    let mime = MIME
        .iter()
        .find(|(name, _)| *name == extension)
        .map_or(DEFAULT_MIME, |(_, mime)| mime);
    let lufs = report
        .loudness
        .integrated
        .map_or_else(|| "silent".to_string(), python_float);
    let summary = format!(
        "path={} mime={mime} duration={}s peak={} lufs={lufs} sr={} waveform={}",
        path_text(native),
        python_float(report.duration),
        python_float(report.peak),
        report.sample_rate,
        path_text(&preview_path)
    );
    let mut blocks = vec![image, ContentBlock::text(summary)];
    if let Some(found) = &report.spectrum {
        let notes = analysis::notes(found);
        if !notes.is_empty() {
            blocks.push(ContentBlock::text(format!("notes: {}", notes.join("; "))));
        }
    }
    Ok(CallToolResult::success(blocks))
}

fn format_of(data: &Map<String, Value>) -> String {
    data.get("format")
        .filter(|value| compat::truthy(value))
        .and_then(Value::as_str)
        .unwrap_or(audio::DEFAULT_FORMAT)
        .to_string()
}

fn written(data: &Map<String, Value>, target: &Path, encoder: &str) -> Result<(), String> {
    let built = spec::build(data)?;
    let settings = Settings {
        sample_rate: built.sample_rate,
        channels: built.channels,
        format: built.format.as_deref(),
        quality: built.quality,
        encoder,
    };
    audio::write(&built.samples, target, &settings)
}

fn synth_sfx(args: &SynthArgs) -> Result<CallToolResult, String> {
    let data = compat::json_dict(&args.spec)?;
    let native = compat::out_or_scratch(&data, "sfx", &format_of(&data), &args.out_dir)?;
    written(&data, &native, &args.encoder)?;
    audio_result(&native, &args.out_dir)
}

fn plain_name(name: &str) -> Result<&str, String> {
    let fine = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.'));
    if fine {
        Ok(name)
    } else {
        Err(format!("'{name}' is not a plain file name (letters, digits, _ - .)"))
    }
}

fn synth_bank(args: &BankArgs) -> Result<Value, String> {
    let specs = compat::json_dict(&args.specs)?;
    let folder = PathBuf::from(&args.out_dir);
    fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", path_text(&folder)))?;
    let mut sounds = Vec::new();
    for (name, value) in &specs {
        let data = compat::as_dict(value)?;
        let count = data.get("variants").map_or(Ok(1), compat::py_int)?.max(1) as usize;
        let pitch = data.get("pitch").map_or(Ok(0.0), compat::py_float)?;
        let format = format_of(data);
        for (index, variant) in spec::variants(data, count, pitch)?.iter().enumerate() {
            let stem = if count == 1 {
                plain_name(name)?.to_string()
            } else {
                format!("{}_{}", plain_name(name)?, index + 1)
            };
            let target = folder.join(format!("{stem}.{format}"));
            written(variant, &target, &args.encoder)?;
            let report = audio::inspect(&audio::read(&target)?);
            sounds.push(json!({
                "name": stem,
                "path": path_text(&target),
                "duration": report.duration,
                "peak": report.peak,
                "lufs": report.loudness.integrated,
                "momentary_max_lufs": report.loudness.momentary_max,
                "notes": report.spectrum.as_ref().map(analysis::notes).unwrap_or_default(),
            }));
        }
    }
    let levels: Vec<f64> = sounds.iter().filter_map(|sound| sound["lufs"].as_f64()).collect();
    let loudest = levels.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let spread = loudest - levels.iter().copied().fold(f64::INFINITY, f64::min);
    Ok(json!({
        "folder": path_text(&folder),
        "count": sounds.len(),
        "sounds": sounds,
        "lufs_spread": if levels.is_empty() { Value::Null } else { json!((spread * 10.0).round() / 10.0) },
        "note": "lufs is the perceived loudness of each file as written. A set the player hears together should sit \
        within a few LU of each other, louder for impacts and quieter for steps and beds; adjust each spec's \
        normalize ({\"lufs\": N}) and run the bank again.",
    }))
}

fn waveform(args: &WaveformArgs) -> Result<CallToolResult, String> {
    let clip = audio::read(Path::new(&args.path))?;
    let (path, image) = preview(&clip, &args.out_dir)?;
    let line = format!(
        "path={} mime={PNG_MIME} size={}x{}",
        path_text(&path),
        audio::WIDTH,
        audio::HEIGHT
    );
    Ok(CallToolResult::success(vec![image, ContentBlock::text(line)]))
}

fn with_suffix(path: &Path, suffix: &str) -> Result<PathBuf, String> {
    let name = compat::file_name(path);
    let separators: &[char] = if cfg!(windows) { &['\\', '/'] } else { &['/'] };
    if name.is_empty() {
        return Err(format!("{} has an empty name", path_text(path)));
    }
    if suffix == "." || suffix.contains(separators) {
        return Err(format!("Invalid suffix '{suffix}'"));
    }
    Ok(path.with_file_name(format!("{}{suffix}", compat::stem(&name))))
}

fn encode(args: &EncodeArgs) -> Result<Value, String> {
    let source = Path::new(&args.path);
    let clip = audio::read(source)?;
    let target = if args.out.is_empty() {
        with_suffix(source, &format!(".{}", args.fmt))?
    } else {
        PathBuf::from(&args.out)
    };
    let settings = Settings {
        sample_rate: clip.sample_rate,
        channels: ENCODE_CHANNELS,
        format: Some(&args.fmt),
        quality: ENCODE_QUALITY,
        encoder: &args.encoder,
    };
    audio::write(&clip.samples, &target, &settings)?;
    Ok(json!({"path": path_text(&target), "format": args.fmt}))
}

struct Sfx;

#[tool_router]
impl Sfx {
    #[tool(
        description = "Return the embedded general SFX-design guidance (anatomy: transient/body/tail,\n\
        techniques by intent for coin/laser/explosion/jump/power-up/UI/retro, and rules)."
    )]
    fn sfx_guide(&self) -> CallToolResult {
        CallToolResult::success(vec![ContentBlock::text(guide::guide())])
    }

    #[tool(
        description = "Synthesize a sound effect from a declarative JSON spec; returns a waveform preview image\n\
        plus a 'path=' summary with its loudness (LUFS) and notes on how it sounds. Spec: {duration, layers:[...],\n\
        normalize?, loop?, format?, sample_rate?, channels?, quality?, out?}. layer = {type:\n\
        osc|sweep|noise|fm|ring|pluck, freq/f0,f1/carrier,mod..., env?:{shape:decay|ar|adsr,...}, gain?, lowpass?,\n\
        highpass?, bitcrush?, drive?, scatter?}. normalize = peak (0.9) | {peak: x} | {lufs: x} for a loudness\n\
        target. loop = true or a crossfade in seconds: the clip repeats with no seam (ambience beds). scatter =\n\
        {every, length?, jitter?, pitch?, gain?: [lo, hi], seed?}: the layer plays as short events at random\n\
        moments (drops, embers, chimes) instead of once. Defaults: normalize peak 0.9, ogg, 44100 Hz, mono.\n\
        encoder auto picks ffmpeg, else soundfile."
    )]
    fn synth_sfx(&self, Parameters(args): Parameters<SynthArgs>) -> CallToolResult {
        synth_sfx(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Synthesize a whole set in one call: `specs` is JSON {name: spec}, each spec as in synth_sfx plus\n\
        variants? (how many takes, default 1, written as name_1..N) and pitch? (their pitch spread, 0.08 = +-8%).\n\
        Files go to out_dir as <name>.<format>. Answers every file with its duration, peak, loudness (LUFS) and\n\
        notes, and the loudness spread of the set, so levels can be balanced before they reach the game."
    )]
    fn synth_bank(&self, Parameters(args): Parameters<BankArgs>) -> CallToolResult {
        reply(synth_bank(&args))
    }

    #[tool(
        description = "Render the waveform of an audio file as an image for inspection (you can see the\n\
        attack, body and tail). Returns the image + a 'path=' line."
    )]
    fn waveform(&self, Parameters(args): Parameters<WaveformArgs>) -> CallToolResult {
        waveform(&args).unwrap_or_else(failed)
    }

    #[tool(
        description = "Convert an audio file to another format (wav/ogg/opus/flac/mp3) with the best encoder\n\
        available (ffmpeg if present, else soundfile)."
    )]
    fn encode(&self, Parameters(args): Parameters<EncodeArgs>) -> CallToolResult {
        reply(encode(&args))
    }

    #[tool(
        description = "Report an audio file's duration, sample rate, peak, RMS, clipping and lead silence, its \
        perceived loudness (integrated LUFS, ITU-R BS.1770, and the loudest 400 ms) and what it sounds like for \
        whoever cannot hear it: spectral centroid, tonal_share (the share of the clip with a clear pitch, noise \
        near 0), share above 4 kHz, a steady tone that reads as a drone, and plain notes."
    )]
    fn inspect(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(audio::read(Path::new(&args.path)).map(|clip| audio::inspect(&clip).json()))
    }
}

#[tool_handler(
    name = "sfx",
    instructions = "Sound effects and ambience synthesized by data, engine-agnostic. No sample library and no \
    download.\nTools: sfx_guide, synth_sfx, synth_bank, waveform, encode, inspect.\nReach for it when a game or UI \
    sound is needed. Read sfx_guide first. You cannot hear the result: read the loudness and the notes every file \
    comes back with, and keep a set's levels together with synth_bank."
)]
impl ServerHandler for Sfx {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Ok(service) = Sfx.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
