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
use serde_json::{Value, json};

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
    let summary = format!(
        "path={} mime={mime} duration={}s peak={} sr={} waveform={}",
        path_text(native),
        python_float(report.duration),
        python_float(report.peak),
        report.sample_rate,
        path_text(&preview_path)
    );
    Ok(CallToolResult::success(vec![image, ContentBlock::text(summary)]))
}

fn synth_sfx(args: &SynthArgs) -> Result<CallToolResult, String> {
    let data = compat::json_dict(&args.spec)?;
    let built = spec::build(&data)?;
    let format = built.format.as_deref();
    let native = compat::out_or_scratch(&data, "sfx", format.unwrap_or(audio::DEFAULT_FORMAT), &args.out_dir)?;
    let settings = Settings {
        sample_rate: built.sample_rate,
        channels: built.channels,
        format,
        quality: built.quality,
        encoder: &args.encoder,
    };
    audio::write(&built.samples, &native, &settings)?;
    audio_result(&native, &args.out_dir)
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
        plus a 'path=' summary. Spec: {duration, layers:[...], normalize?, format?, sample_rate?,\n\
        channels?, quality?, out?}. layer = {type: osc|sweep|noise|fm, freq/f0,f1/carrier,mod...,\n\
        env?:{shape:decay|ar|adsr,...}, gain?, lowpass?, highpass?, bitcrush?, drive?}.\n\
        Defaults: normalize peak 0.9, ogg, 44100 Hz, mono. encoder auto picks ffmpeg, else soundfile."
    )]
    fn synth_sfx(&self, Parameters(args): Parameters<SynthArgs>) -> CallToolResult {
        synth_sfx(&args).unwrap_or_else(failed)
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

    #[tool(description = "Report an audio file's duration, sample rate, peak, RMS, clipping and lead silence.")]
    fn inspect(&self, Parameters(args): Parameters<PathArgs>) -> CallToolResult {
        reply(audio::read(Path::new(&args.path)).map(|clip| audio::inspect(&clip).json()))
    }
}

#[tool_handler(
    name = "sfx",
    instructions = "Sound effects synthesized by data, engine-agnostic. No sample library and no download.\n\
    Tools: sfx_guide, synth_sfx, waveform, encode, inspect.\n\
    Reach for it when a game or UI sound is needed. Read sfx_guide first."
)]
impl ServerHandler for Sfx {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Ok(service) = Sfx.serve(stdio()).await {
        service.waiting().await?;
    }
    Ok(())
}
