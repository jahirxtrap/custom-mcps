use compat::{as_dict, no_attribute, py_float, py_int, py_items, py_str, truthy};
use serde_json::{Map, Value, json};

use crate::synth::{self, Envelope};

const DEFAULT_DURATION: f64 = 0.3;
const DEFAULT_RATE: i64 = 44100;
const DEFAULT_TARGET: f64 = 0.9;
const DEFAULT_QUALITY: i64 = 5;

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

fn layer(layer: &Value, duration: f64, rate: i64) -> Result<Vec<f64>, String> {
    let layer = as_dict(layer)?;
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

pub fn build(spec: &Map<String, Value>) -> Result<Built, String> {
    let duration = number(spec, "duration", DEFAULT_DURATION)?;
    let sample_rate = spec.get("sample_rate").map_or(Ok(DEFAULT_RATE), py_int)?;
    let layers = spec.get("layers").map_or(Ok(Vec::new()), py_items)?;
    let built = layers
        .iter()
        .map(|item| layer(item, duration, sample_rate))
        .collect::<Result<Vec<_>, _>>()?;
    let mut samples = if built.is_empty() {
        vec![0.0]
    } else {
        synth::mix(&built)
    };
    let target = spec.get("normalize").cloned().unwrap_or(json!(DEFAULT_TARGET));
    if truthy(&target) {
        samples = synth::peak_normalize(samples, py_float(&target)?);
    }
    Ok(Built {
        samples,
        sample_rate,
        channels: spec.get("channels").map_or(Ok(1), py_int)?,
        format: format(spec)?,
        quality: spec.get("quality").map_or(Ok(DEFAULT_QUALITY), py_int)?,
    })
}
