use std::env;
use std::fs;
use std::iter;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use compat::path_text;
use image::codecs::png::PngEncoder;
use image::{Rgba, RgbaImage};
use pyworker::Answer;
use serde_json::{Value, json};

use crate::analysis::{Loudness, Spectrum, loudness, notes, spectrum};
use crate::synth::{pairwise_sum, peak};

const WORKER: &str = "sfxworker";
const WAV: &str = "wav";
pub const DEFAULT_FORMAT: &str = "ogg";
const DEFAULT_CODEC: &str = "libvorbis";
const CODECS: &[(&str, &str)] = &[
    ("ogg", "libvorbis"),
    ("opus", "libopus"),
    ("mp3", "libmp3lame"),
    ("flac", "flac"),
    (WAV, "pcm_s16le"),
];
const SOUNDFILE: &[(&str, &str, &str)] = &[
    ("ogg", "OGG", "VORBIS"),
    ("opus", "OGG", "OPUS"),
    (WAV, "WAV", "PCM_16"),
    ("flac", "FLAC", "PCM_16"),
];
const WITH_QUALITY: &[&str] = &["ogg", "mp3"];
const PCM: u16 = 1;
const PCM32_SCALE: f64 = 2_147_483_648.0;
const PCM16_SHIFT: u32 = 16;
const FLOAT: u16 = 3;
const EXTENSIBLE: u16 = 0xfffe;
const SUBFORMAT_AT: usize = 24;
pub const WIDTH: u32 = 640;
pub const HEIGHT: u32 = 200;
const EDGE: f64 = 3.0;
const BACKGROUND: Rgba<u8> = Rgba([24, 24, 30, 255]);
const MIDLINE: Rgba<u8> = Rgba([60, 60, 72, 255]);
const TRACE: Rgba<u8> = Rgba([120, 200, 150, 255]);
const CLIPPING: f64 = 0.999;
const AUDIBLE: f64 = 1e-4;
const DIGITS: usize = 4;

pub struct Settings<'a> {
    pub sample_rate: i64,
    pub channels: i64,
    pub format: Option<&'a str>,
    pub quality: i64,
    pub encoder: &'a str,
}

pub struct Clip {
    pub samples: Vec<f64>,
    pub sample_rate: i64,
}

struct Wave {
    channels: usize,
    sample_rate: i64,
    samples: Vec<f32>,
}

pub struct Report {
    pub duration: f64,
    pub sample_rate: i64,
    pub peak: f64,
    pub rms: f64,
    pub clipping_samples: usize,
    pub lead_silence: f64,
    pub loudness: Loudness,
    pub spectrum: Option<Spectrum>,
}

impl Report {
    pub fn json(&self) -> Value {
        json!({
            "duration": self.duration,
            "sample_rate": self.sample_rate,
            "peak": self.peak,
            "rms": self.rms,
            "clipping_samples": self.clipping_samples,
            "lead_silence": self.lead_silence,
            "lufs": self.loudness.integrated,
            "momentary_max_lufs": self.loudness.momentary_max,
            "centroid_hz": self.spectrum.as_ref().map(|found| found.centroid_hz),
            "tonal_share": self.spectrum.as_ref().map(|found| found.tonal_share),
            "bright_share": self.spectrum.as_ref().map(|found| found.bright_share),
            "drone_hz": self.spectrum.as_ref().and_then(|found| found.drone_hz),
            "notes": self.spectrum.as_ref().map(notes).unwrap_or_default(),
        })
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        compat::scratch("sfx", WAV, "").map(Self)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_file(&self.0).ok();
    }
}

fn failure(path: &Path, error: std::io::Error) -> String {
    format!("{}: {error}", path_text(path))
}

fn ffmpeg_path() -> Option<PathBuf> {
    env::var_os("FFMPEG")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| compat::which("ffmpeg"))
}

fn run_ffmpeg(ffmpeg: &Path, source: &Path, options: &[String], target: &Path) -> Result<(), String> {
    let done = Command::new(ffmpeg)
        .args(["-nostdin", "-y", "-i"])
        .arg(source)
        .args(options)
        .arg(target)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("{}: {error}", path_text(ffmpeg)))?;
    if done.status.success() {
        return Ok(());
    }
    let log = String::from_utf8_lossy(&done.stderr);
    let last = compat::splitlines(compat::py_strip(&log))
        .last()
        .copied()
        .unwrap_or("no output");
    Err(format!("ffmpeg failed: {last}"))
}

fn wave_bytes(tag: u16, bytes_per_sample: u16, channels: u16, sample_rate: u32, data: &[u8]) -> Vec<u8> {
    let block = channels * bytes_per_sample;
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend(b"RIFF");
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(channels.to_le_bytes());
    out.extend(sample_rate.to_le_bytes());
    out.extend((sample_rate * u32::from(block)).to_le_bytes());
    out.extend(block.to_le_bytes());
    out.extend((8 * bytes_per_sample).to_le_bytes());
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

fn to_pcm16(sample: f32) -> i16 {
    ((f64::from(sample) * PCM32_SCALE).round_ties_even() as i32 >> PCM16_SHIFT) as i16
}

fn interleave(samples: &[f64], channels: u16) -> impl Iterator<Item = f32> {
    samples
        .iter()
        .flat_map(move |sample| iter::repeat_n(*sample as f32, usize::from(channels)))
}

fn save_wave(samples: &[f64], path: &Path, channels: u16, sample_rate: u32, float: bool) -> Result<(), String> {
    let bytes = if float {
        let data: Vec<u8> = interleave(samples, channels).flat_map(f32::to_le_bytes).collect();
        wave_bytes(FLOAT, 4, channels, sample_rate, &data)
    } else {
        let data: Vec<u8> = interleave(samples, channels)
            .flat_map(|sample| to_pcm16(sample).to_le_bytes())
            .collect();
        wave_bytes(PCM, 2, channels, sample_rate, &data)
    };
    fs::write(path, bytes).map_err(|error| failure(path, error))
}

pub fn write(samples: &[f64], path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| failure(parent, error))?;
    }
    let name = compat::file_name(path);
    let suffix = compat::suffix(&name).trim_start_matches('.');
    let format = settings
        .format
        .into_iter()
        .chain([suffix, DEFAULT_FORMAT])
        .find(|candidate| !candidate.is_empty())
        .unwrap_or(DEFAULT_FORMAT)
        .to_lowercase();
    let channels = u16::try_from(settings.channels.max(1)).map_err(|error| error.to_string())?;
    let sample_rate = u32::try_from(settings.sample_rate)
        .ok()
        .filter(|rate| *rate > 0)
        .ok_or_else(|| format!("Invalid sample rate: {}", settings.sample_rate))?;
    let codec = CODECS.iter().find(|(name, _)| *name == format).map(|(_, codec)| *codec);
    let ffmpeg = ffmpeg_path();
    let forced = settings.encoder == "ffmpeg";
    if forced && ffmpeg.is_none() {
        return Err("encoder='ffmpeg' but ffmpeg was not found on PATH".into());
    }
    if let Some(ffmpeg) = ffmpeg.filter(|_| forced || (settings.encoder == "auto" && codec.is_some())) {
        let source = Scratch::new()?;
        save_wave(samples, &source.0, channels, sample_rate, false)?;
        let mut options = vec![
            "-ac".to_string(),
            settings.channels.to_string(),
            "-c:a".into(),
            codec.unwrap_or(DEFAULT_CODEC).into(),
        ];
        if WITH_QUALITY.contains(&format.as_str()) {
            options.extend(["-q:a".into(), settings.quality.to_string()]);
        }
        return run_ffmpeg(&ffmpeg, &source.0, &options, path);
    }
    let Some((_, container, subtype)) = SOUNDFILE.iter().find(|(name, ..)| *name == format) else {
        let known: Vec<&str> = SOUNDFILE.iter().map(|(name, ..)| *name).collect();
        return Err(format!(
            "soundfile cannot write '{format}' (use {}, or install ffmpeg)",
            known.join("/")
        ));
    };
    if format == WAV {
        return save_wave(samples, path, channels, sample_rate, false);
    }
    let source = Scratch::new()?;
    save_wave(samples, &source.0, channels, sample_rate, true)?;
    let args = json!({
        "source": path_text(&source.0),
        "target": path_text(path),
        "container": container,
        "subtype": subtype,
    });
    pyworker::run(WORKER, "write", args).map(|_| ())
}

fn little<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at + N)?.try_into().ok()
}

fn decode(tag: u16, bits: u16, data: &[u8]) -> Option<Vec<f32>> {
    Some(match (tag, bits) {
        (PCM, 8) => data.iter().map(|byte| (f32::from(*byte) - 128.0) / 128.0).collect(),
        (PCM, 16) => {
            let (samples, _) = data.as_chunks::<2>();
            samples
                .iter()
                .map(|raw| f32::from(i16::from_le_bytes(*raw)) / 32768.0)
                .collect()
        }
        (PCM, 24) => {
            let (samples, _) = data.as_chunks::<3>();
            samples
                .iter()
                .map(|raw| (i32::from_le_bytes([0, raw[0], raw[1], raw[2]]) >> 8) as f32 / 8_388_608.0)
                .collect()
        }
        (PCM, 32) => {
            let (samples, _) = data.as_chunks::<4>();
            samples
                .iter()
                .map(|raw| i32::from_le_bytes(*raw) as f32 / 2_147_483_648.0)
                .collect()
        }
        (FLOAT, 32) => {
            let (samples, _) = data.as_chunks::<4>();
            samples.iter().map(|raw| f32::from_le_bytes(*raw)).collect()
        }
        (FLOAT, 64) => {
            let (samples, _) = data.as_chunks::<8>();
            samples.iter().map(|raw| f64::from_le_bytes(*raw) as f32).collect()
        }
        _ => return None,
    })
}

fn parse_wave(bytes: &[u8]) -> Option<Wave> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut format = None;
    let mut at = 12;
    while let Some(size) = little::<4>(bytes, at + 4) {
        let size = u32::from_le_bytes(size) as usize;
        let body = at + 8;
        match &bytes[at..at + 4] {
            b"fmt " => {
                let tag = u16::from_le_bytes(little(bytes, body)?);
                let channels = u16::from_le_bytes(little(bytes, body + 2)?);
                let sample_rate = u32::from_le_bytes(little(bytes, body + 4)?);
                let bits = u16::from_le_bytes(little(bytes, body + 14)?);
                let tag = if tag == EXTENSIBLE {
                    u16::from_le_bytes(little(bytes, body + SUBFORMAT_AT)?)
                } else {
                    tag
                };
                format = Some((tag, usize::from(channels), i64::from(sample_rate), bits));
            }
            b"data" => {
                let (tag, channels, sample_rate, bits) = format?;
                let end = bytes.len().min(body.saturating_add(size));
                return Some(Wave {
                    channels: channels.max(1),
                    sample_rate,
                    samples: decode(tag, bits, &bytes[body..end])?,
                });
            }
            _ => {}
        }
        at = body.saturating_add(size).saturating_add(size % 2);
    }
    None
}

fn mono(wave: Wave) -> Clip {
    let samples = if wave.channels == 1 {
        wave.samples.into_iter().map(f64::from).collect()
    } else {
        wave.samples
            .chunks_exact(wave.channels)
            .map(|frame| f64::from(frame.iter().sum::<f32>() / wave.channels as f32))
            .collect()
    };
    Clip {
        samples,
        sample_rate: wave.sample_rate,
    }
}

fn open_wave(path: &Path) -> Result<Option<Wave>, String> {
    let bytes = fs::read(path).map_err(|error| failure(path, error))?;
    Ok(parse_wave(&bytes))
}

pub fn read(path: &Path) -> Result<Clip, String> {
    if let Some(wave) = open_wave(path)? {
        return Ok(mono(wave));
    }
    let target = Scratch::new()?;
    let args = json!({"source": path_text(path), "target": path_text(&target.0)});
    if let Answer::Raised { message, .. } = pyworker::call(WORKER, "read", args)? {
        let ffmpeg = ffmpeg_path().ok_or(message)?;
        run_ffmpeg(&ffmpeg, path, &[], &target.0)?;
    }
    open_wave(&target.0)?
        .map(mono)
        .ok_or_else(|| format!("{} is not readable audio", path_text(path)))
}

pub fn waveform(samples: &[f64]) -> RgbaImage {
    let mut picture = RgbaImage::from_pixel(WIDTH, HEIGHT, BACKGROUND);
    let middle = f64::from(HEIGHT) / 2.0;
    for x in 0..WIDTH {
        picture.put_pixel(x, middle as u32, MIDLINE);
    }
    let count = samples.len();
    if count == 0 {
        return picture;
    }
    let top = peak(samples);
    let top = if top == 0.0 { 1.0 } else { top };
    let amplitude = middle - EDGE;
    let position = |x: usize| ((x * count) as f64 / f64::from(WIDTH)) as usize;
    for x in 0..WIDTH as usize {
        let start = position(x);
        let end = position(x + 1).max(start + 1);
        let (low, high) = samples[start..end]
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
                (low.min(*value), high.max(*value))
            });
        let first = (middle - high / top * amplitude) as u32;
        let last = (middle - low / top * amplitude) as u32;
        for y in first..=last {
            picture.put_pixel(x as u32, y, TRACE);
        }
    }
    picture
}

pub fn png(picture: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    picture
        .write_with_encoder(PngEncoder::new(&mut bytes))
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

pub fn inspect(clip: &Clip) -> Report {
    let samples = &clip.samples;
    let count = samples.len();
    if count == 0 {
        return Report {
            duration: 0.0,
            sample_rate: clip.sample_rate,
            peak: 0.0,
            rms: 0.0,
            clipping_samples: 0,
            lead_silence: 0.0,
            loudness: Loudness {
                integrated: None,
                momentary_max: None,
            },
            spectrum: None,
        };
    }
    let rate = clip.sample_rate as f64;
    let squares: Vec<f64> = samples.iter().map(|value| value * value).collect();
    let rms = (pairwise_sum(&squares) / count as f64).sqrt();
    let voiced = samples.iter().position(|value| value.abs() > AUDIBLE);
    let lead = voiced.map_or(0.0, |index| index as f64 / rate);
    Report {
        duration: compat::round_to(count as f64 / rate, DIGITS),
        sample_rate: clip.sample_rate,
        peak: compat::round_to(peak(samples), DIGITS),
        rms: compat::round_to(rms, DIGITS),
        clipping_samples: samples.iter().filter(|value| value.abs() >= CLIPPING).count(),
        lead_silence: compat::round_to(lead, DIGITS),
        loudness: loudness(samples, clip.sample_rate),
        spectrum: spectrum(samples, clip.sample_rate),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wave_survives_the_round_trip() {
        let near = (31.0 - 2f64.powi(-17)) / 32768.0;
        let data: Vec<u8> = interleave(&[0.0, 0.5, -1.0, 1.0, -0.4 / 32768.0, -1e-10, near], 2)
            .flat_map(|sample| to_pcm16(sample).to_le_bytes())
            .collect();
        let wave = parse_wave(&wave_bytes(PCM, 2, 2, 8000, &data)).expect("a wave");
        assert_eq!((wave.channels, wave.sample_rate), (2, 8000));
        let expected = [0.0, 0.5, -1.0, 32767.0 / 32768.0, -1.0 / 32768.0, 0.0, 31.0 / 32768.0];
        assert_eq!(mono(wave).samples, expected);
        let floats: Vec<u8> = interleave(&[0.25, -0.75], 1).flat_map(f32::to_le_bytes).collect();
        let wave = parse_wave(&wave_bytes(FLOAT, 4, 1, 44100, &floats)).expect("a wave");
        assert_eq!(wave.samples, [0.25, -0.75]);
        assert!(parse_wave(b"OggS").is_none());
    }

    #[test]
    fn inspect_measures_peak_lead_and_clipping() {
        let clip = Clip {
            samples: vec![0.0, 0.0, 1.0, -0.5],
            sample_rate: 4,
        };
        let report = inspect(&clip);
        assert_eq!(report.duration, 1.0);
        assert_eq!(report.lead_silence, 0.5);
        assert_eq!(report.clipping_samples, 1);
        assert_eq!(report.rms, 0.559);
    }
}
