use std::f64::consts::FRAC_PI_2;

use compat::{as_dict, no_attribute, py_float, py_int, py_items, py_str, truthy};
use serde_json::{Map, Value, json};

use crate::analysis;
use crate::random::Pcg64;
use crate::synth::{self, Envelope};

const DEFAULT_DURATION: f64 = 0.3;
const DEFAULT_RATE: i64 = 44100;
const DEFAULT_TARGET: f64 = 0.9;
const DEFAULT_QUALITY: i64 = 5;
const LOOP_FADE: f64 = 0.5;
const LOOP_SHARE: f64 = 0.25;
const EVENT_LENGTH: f64 = 0.2;
const EVENT_JITTER: f64 = 0.5;
const SHORTEST_GAP: f64 = 0.05;
const LOUDNESS_CEILING: f64 = 0.99;
const FREQUENCY_KEYS: [&str; 7] = ["freq", "f0", "f1", "carrier", "mod", "a", "b"];

pub struct Built {
    pub samples: Vec<f64>,
    pub sample_rate: i64,
    pub channels: i64,
    pub format: Option<String>,
    pub quality: i64,
}

fn number(map: &Map<String, Value>, key: &str, default: f64) -> Result<f64, String> {
    map.get(key).map_or(Ok(default), py_float)
}

fn required(map: &Map<String, Value>, key: &str) -> Result<f64, String> {
    map.get(key).ok_or_else(|| format!("'{key}'")).and_then(py_float)
}

fn seed(map: &Map<String, Value>) -> Result<u64, String> {
    let Some(value) = map.get("seed") else { return Ok(0) };
    if let Some(whole) = value.as_u64() {
        return Ok(whole);
    }
    u64::try_from(py_int(value)?).map_err(|_| "expected non-negative integer".to_string())
}

fn text(map: &Map<String, Value>, key: &str, default: &str) -> String {
    map.get(key).map_or_else(|| default.to_string(), py_str)
}

fn source(layer: &Map<String, Value>, duration: f64, rate: i64) -> Result<Vec<f64>, String> {
    let wave = text(layer, "wave", "sine");
    match text(layer, "type", "osc").as_str() {
        "osc" => synth::osc(&wave, required(layer, "freq")?, duration, rate),
        "sweep" => synth::sweep(
            &wave,
            required(layer, "f0")?,
            required(layer, "f1")?,
            duration,
            rate,
            layer.get("exponential").is_none_or(truthy),
        ),
        "noise" => synth::noise(duration, rate, number(layer, "filter", 0.0)?, seed(layer)?),
        "fm" => synth::fm(
            required(layer, "carrier")?,
            required(layer, "mod")?,
            number(layer, "index", 2.0)?,
            duration,
            rate,
            &wave,
        ),
        "ring" => synth::ring(required(layer, "a")?, required(layer, "b")?, duration, rate, &wave),
        "pluck" => synth::pluck(
            required(layer, "freq")?,
            duration,
            rate,
            number(layer, "pluck_decay", 0.996)?,
            seed(layer)?,
        ),
        other => Err(format!("unknown layer type: {other}")),
    }
}

fn envelope(spec: &Value, duration: f64, rate: i64) -> Result<Vec<f64>, String> {
    let spec = as_dict(spec)?;
    let settings = Envelope {
        power: number(spec, "power", 2.0)?,
        attack: number(spec, "attack", 0.01)?,
        decay: number(spec, "decay", 0.1)?,
        sustain: number(spec, "sustain", 0.6)?,
        release: number(spec, "release", 0.1)?,
    };
    synth::envelope(&text(spec, "shape", "decay"), duration, rate, &settings)
}

fn draw(random: &mut Pcg64) -> f64 {
    random.uniform(0.0, 1.0, 1)[0]
}

fn retuned(layer: &Map<String, Value>, factor: f64, seed: Option<u64>) -> Result<Map<String, Value>, String> {
    let mut copy = layer.clone();
    for key in FREQUENCY_KEYS {
        if let Some(value) = layer.get(key) {
            copy.insert(key.into(), json!(py_float(value)? * factor));
        }
    }
    if let Some(seed) = seed {
        copy.insert("seed".into(), json!(seed));
    }
    Ok(copy)
}

fn scattered(layer: &Map<String, Value>, scatter: &Value, duration: f64, rate: i64) -> Result<Vec<f64>, String> {
    let scatter = as_dict(scatter)?;
    let length = number(scatter, "length", EVENT_LENGTH)?;
    let every = required(scatter, "every")?;
    let jitter = number(scatter, "jitter", EVENT_JITTER)?;
    let pitch = number(scatter, "pitch", 0.0)?;
    let (low, high) = match scatter.get("gain") {
        Some(Value::Array(range)) if range.len() == 2 => (py_float(&range[0])?, py_float(&range[1])?),
        Some(other) => (py_float(other)?, py_float(other)?),
        None => (1.0, 1.0),
    };
    if every <= 0.0 {
        return Err("scatter.every must be above 0".into());
    }
    let base_seed = seed(scatter)?;
    let mut random = Pcg64::new(base_seed);
    let mut event = layer.clone();
    event.remove("scatter");
    let mut out = vec![0.0; synth::sample_count(duration, rate)?];
    let mut at = every * draw(&mut random);
    let mut count: u64 = 0;
    while at < duration {
        let factor = 1.0 + pitch * (draw(&mut random) * 2.0 - 1.0);
        let gain = low + (high - low) * draw(&mut random);
        count += 1;
        let take = Value::Object(retuned(&event, factor, Some(base_seed + count))?);
        let sound = self::layer(&take, length, rate)?;
        let start = (at * rate as f64) as usize;
        for (slot, value) in out.iter_mut().skip(start).zip(sound) {
            *slot += value * gain;
        }
        at += every * (1.0 + jitter * (draw(&mut random) * 2.0 - 1.0)).max(SHORTEST_GAP);
    }
    Ok(out)
}

fn layer(layer: &Value, duration: f64, rate: i64) -> Result<Vec<f64>, String> {
    let layer = as_dict(layer)?;
    if let Some(scatter) = layer.get("scatter") {
        return scattered(layer, scatter, duration, rate);
    }
    let mut signal = source(layer, duration, rate)?;
    if let Some(spec) = layer.get("env") {
        let env = envelope(spec, duration, rate)?;
        signal = signal.iter().zip(env).map(|(value, gain)| value * gain).collect();
    }
    if layer.contains_key("lowpass") {
        signal = synth::low_pass(&signal, required(layer, "lowpass")?);
    }
    if layer.contains_key("highpass") {
        signal = synth::high_pass(&signal, required(layer, "highpass")?);
    }
    if let Some(bits) = layer.get("bitcrush") {
        signal = synth::bitcrush(&signal, py_int(bits)?);
    }
    if layer.contains_key("drive") {
        signal = synth::drive(&signal, required(layer, "drive")?);
    }
    let gain = number(layer, "gain", 1.0)?;
    Ok(signal.into_iter().map(|value| value * gain).collect())
}

fn format(spec: &Map<String, Value>) -> Result<Option<String>, String> {
    match spec.get("format").filter(|value| truthy(value)) {
        None => Ok(None),
        Some(Value::String(name)) => Ok(Some(name.clone())),
        Some(other) => Err(no_attribute(other, "lower")),
    }
}

fn loop_fade(spec: &Map<String, Value>, duration: f64) -> Result<Option<f64>, String> {
    match spec.get("loop") {
        None => Ok(None),
        Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(LOOP_FADE.min(duration * LOOP_SHARE))),
        Some(other) => py_float(other).map(|fade| (fade > 0.0).then(|| fade.min(duration / 2.0))),
    }
}

fn looped(samples: &[f64], length: usize, fade: usize) -> Vec<f64> {
    let mut out = samples[..length].to_vec();
    for (index, slot) in out.iter_mut().take(fade).enumerate() {
        let angle = FRAC_PI_2 * index as f64 / fade as f64;
        let tail = samples.get(length + index).copied().unwrap_or(0.0);
        *slot = *slot * angle.sin() + tail * angle.cos();
    }
    out
}

fn loudness_normalize(samples: Vec<f64>, rate: i64, target: f64) -> Vec<f64> {
    let Some(measured) = analysis::loudness(&samples, rate).integrated else {
        return samples;
    };
    let wanted = 10f64.powf((target - measured) / 20.0);
    let ceiling = LOUDNESS_CEILING / synth::peak(&samples).max(f64::MIN_POSITIVE);
    let gain = wanted.min(ceiling);
    samples.into_iter().map(|value| value * gain).collect()
}

fn normalized(samples: Vec<f64>, rate: i64, target: &Value) -> Result<Vec<f64>, String> {
    if let Value::Object(choice) = target {
        if let Some(lufs) = choice.get("lufs") {
            return Ok(loudness_normalize(samples, rate, py_float(lufs)?));
        }
        let peak = choice.get("peak").map_or(Ok(DEFAULT_TARGET), py_float)?;
        return Ok(synth::peak_normalize(samples, peak));
    }
    if truthy(target) {
        return Ok(synth::peak_normalize(samples, py_float(target)?));
    }
    Ok(samples)
}

pub fn variants(spec: &Map<String, Value>, count: usize, pitch: f64) -> Result<Vec<Map<String, Value>>, String> {
    let mut random = Pcg64::new(seed(spec)?);
    (0..count)
        .map(|index| {
            let factor = if index == 0 {
                1.0
            } else {
                1.0 + pitch * (draw(&mut random) * 2.0 - 1.0)
            };
            let mut copy = spec.clone();
            if let Some(layers) = spec.get("layers") {
                let tuned = py_items(layers)?
                    .iter()
                    .map(|item| {
                        let layer = as_dict(item)?;
                        let seed = layer.get("seed").map(|_| seed(layer)).transpose()?;
                        retuned(layer, factor, seed.map(|value| value + index as u64)).map(Value::Object)
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                copy.insert("layers".into(), Value::Array(tuned));
            }
            Ok(copy)
        })
        .collect()
}

pub fn build(spec: &Map<String, Value>) -> Result<Built, String> {
    let duration = number(spec, "duration", DEFAULT_DURATION)?;
    let sample_rate = spec.get("sample_rate").map_or(Ok(DEFAULT_RATE), py_int)?;
    let fade = loop_fade(spec, duration)?;
    let rendered = duration + fade.unwrap_or(0.0);
    let layers = spec.get("layers").map_or(Ok(Vec::new()), py_items)?;
    let built = layers
        .iter()
        .map(|item| layer(item, rendered, sample_rate))
        .collect::<Result<Vec<_>, _>>()?;
    let mut samples = if built.is_empty() {
        vec![0.0]
    } else {
        synth::mix(&built)
    };
    if let (Some(fade), false) = (fade, built.is_empty()) {
        let length = synth::sample_count(duration, sample_rate)?;
        samples = looped(&samples, length, synth::sample_count(fade, sample_rate)?);
    }
    let target = spec.get("normalize").cloned().unwrap_or(json!(DEFAULT_TARGET));
    samples = normalized(samples, sample_rate, &target)?;
    Ok(Built {
        samples,
        sample_rate,
        channels: spec.get("channels").map_or(Ok(1), py_int)?,
        format: format(spec)?,
        quality: spec.get("quality").map_or(Ok(DEFAULT_QUALITY), py_int)?,
    })
}
