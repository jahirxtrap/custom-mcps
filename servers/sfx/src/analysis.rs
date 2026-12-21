use std::f64::consts::{FRAC_1_SQRT_2, PI};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

const BLOCK_SECONDS: f64 = 0.4;
const OVERLAP_STEPS: usize = 4;
const ABSOLUTE_GATE: f64 = -70.0;
const RELATIVE_GATE: f64 = -10.0;
const LOUDNESS_OFFSET: f64 = -0.691;
const SHELF_GAIN_DB: f64 = 4.0;
const SHELF_FREQ: f64 = 1500.0;
const PASS_Q: f64 = 0.5;
const PASS_FREQ: f64 = 38.0;
const FRAME: usize = 2048;
const HOP: usize = 1024;
const BRIGHT_FROM: f64 = 4000.0;
const BRIGHT_SHARE: f64 = 0.4;
const NOISY: f64 = 0.2;
const TONAL: f64 = 0.7;
const DRONE_FRAMES: f64 = 0.7;
const DRONE_SHARE: f64 = 0.25;
const DRONE_MIN_SECONDS: f64 = 1.0;
const NEIGHBORHOOD: usize = 8;
const PROMINENCE: f64 = 100.0;
const TINY: f64 = 1e-20;

struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

fn shelf(rate: f64) -> Biquad {
    let gain = 10f64.powf(SHELF_GAIN_DB / 40.0);
    let omega = 2.0 * PI * SHELF_FREQ / rate;
    let alpha = omega.sin() / (2.0 * FRAC_1_SQRT_2);
    let (cos, root) = (omega.cos(), gain.sqrt());
    let a0 = (gain + 1.0) - (gain - 1.0) * cos + 2.0 * root * alpha;
    Biquad {
        b: [
            gain * ((gain + 1.0) + (gain - 1.0) * cos + 2.0 * root * alpha) / a0,
            -2.0 * gain * ((gain - 1.0) + (gain + 1.0) * cos) / a0,
            gain * ((gain + 1.0) + (gain - 1.0) * cos - 2.0 * root * alpha) / a0,
        ],
        a: [
            2.0 * ((gain - 1.0) - (gain + 1.0) * cos) / a0,
            ((gain + 1.0) - (gain - 1.0) * cos - 2.0 * root * alpha) / a0,
        ],
    }
}

fn pass(rate: f64) -> Biquad {
    let omega = 2.0 * PI * PASS_FREQ / rate;
    let alpha = omega.sin() / (2.0 * PASS_Q);
    let cos = omega.cos();
    let a0 = 1.0 + alpha;
    Biquad {
        b: [(1.0 + cos) / 2.0 / a0, -(1.0 + cos) / a0, (1.0 + cos) / 2.0 / a0],
        a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
    }
}

fn filtered(samples: &[f64], biquad: &Biquad) -> Vec<f64> {
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    samples
        .iter()
        .map(|&x| {
            let y = biquad.b[0] * x + biquad.b[1] * x1 + biquad.b[2] * x2 - biquad.a[0] * y1 - biquad.a[1] * y2;
            (x2, x1, y2, y1) = (x1, x, y1, y);
            y
        })
        .collect()
}

fn mean_square(samples: &[f64]) -> f64 {
    samples.iter().map(|value| value * value).sum::<f64>() / samples.len().max(1) as f64
}

fn level(power: f64) -> f64 {
    LOUDNESS_OFFSET + 10.0 * power.log10()
}

fn rounded(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub struct Loudness {
    pub integrated: Option<f64>,
    pub momentary_max: Option<f64>,
}

pub fn loudness(samples: &[f64], rate: i64) -> Loudness {
    let rate_hz = rate as f64;
    let weighted = filtered(&filtered(samples, &shelf(rate_hz)), &pass(rate_hz));
    let block = ((BLOCK_SECONDS * rate_hz) as usize).max(1);
    let step = (block / OVERLAP_STEPS).max(1);
    let powers: Vec<f64> = if weighted.len() <= block {
        vec![mean_square(&weighted)]
    } else {
        (0..=(weighted.len() - block) / step)
            .map(|index| mean_square(&weighted[index * step..index * step + block]))
            .collect()
    };
    let audible: Vec<f64> = powers
        .iter()
        .copied()
        .filter(|power| *power > TINY && level(*power) > ABSOLUTE_GATE)
        .collect();
    let momentary_max = audible.iter().copied().fold(None, |best: Option<f64>, power| {
        Some(best.map_or(power, |known| known.max(power)))
    });
    let integrated = (!audible.is_empty()).then(|| {
        let threshold = level(audible.iter().sum::<f64>() / audible.len() as f64) + RELATIVE_GATE;
        let gated: Vec<f64> = audible
            .iter()
            .copied()
            .filter(|power| level(*power) > threshold)
            .collect();
        rounded(level(gated.iter().sum::<f64>() / gated.len().max(1) as f64))
    });
    Loudness {
        integrated,
        momentary_max: momentary_max.map(|power| rounded(level(power))),
    }
}

pub struct Spectrum {
    pub centroid_hz: f64,
    pub tonal_share: f64,
    pub bright_share: f64,
    pub drone_hz: Option<f64>,
}

fn hann(index: usize) -> f64 {
    0.5 - 0.5 * (2.0 * PI * index as f64 / FRAME as f64).cos()
}

fn frames(samples: &[f64]) -> Vec<Vec<f64>> {
    if samples.len() <= FRAME {
        let mut padded = samples.to_vec();
        padded.resize(FRAME, 0.0);
        return vec![padded];
    }
    (0..=(samples.len() - FRAME) / HOP)
        .map(|index| samples[index * HOP..index * HOP + FRAME].to_vec())
        .collect()
}

fn loudest<T: PartialOrd>(values: &[T]) -> usize {
    (0..values.len()).fold(0, |best, index| if values[index] > values[best] { index } else { best })
}

fn prominent(power: &[f64], peak: usize) -> bool {
    let mut around = power[peak.saturating_sub(NEIGHBORHOOD)..(peak + NEIGHBORHOOD + 1).min(power.len())].to_vec();
    around.sort_by(f64::total_cmp);
    power[peak] >= PROMINENCE * around[around.len() / 2].max(TINY)
}

pub fn spectrum(samples: &[f64], rate: i64) -> Option<Spectrum> {
    let fft = FftPlanner::<f64>::new().plan_fft_forward(FRAME);
    let bin_hz = rate as f64 / FRAME as f64;
    let bins = FRAME / 2;
    let (mut weighted, mut total, mut bright) = (0.0, 0.0, 0.0);
    let mut tonal = 0;
    let mut peaks: Vec<(usize, f64)> = Vec::new();
    for frame in frames(samples) {
        let mut buffer: Vec<Complex<f64>> = frame
            .iter()
            .enumerate()
            .map(|(index, value)| Complex::new(value * hann(index), 0.0))
            .collect();
        fft.process(&mut buffer);
        let power: Vec<f64> = buffer[1..bins].iter().map(|value| value.norm_sqr()).collect();
        let energy: f64 = power.iter().sum();
        if energy < TINY {
            continue;
        }
        for (index, value) in power.iter().enumerate() {
            let hz = (index + 1) as f64 * bin_hz;
            weighted += hz * value;
            if hz >= BRIGHT_FROM {
                bright += value;
            }
        }
        total += energy;
        let peak = loudest(&power);
        if prominent(&power, peak) {
            tonal += 1;
        }
        let around: f64 = power[peak.saturating_sub(1)..(peak + 2).min(power.len())].iter().sum();
        peaks.push((peak, around / energy));
    }
    if peaks.is_empty() {
        return None;
    }
    let count = peaks.len();
    let mut votes: Vec<usize> = vec![0; bins];
    for (peak, _) in &peaks {
        votes[*peak] += 1;
    }
    let mode = loudest(&votes);
    let steady: Vec<f64> = peaks
        .iter()
        .filter(|(peak, _)| peak.abs_diff(mode) <= 1)
        .map(|(_, share)| *share)
        .collect();
    let drone = (steady.len() * HOP) as f64 >= DRONE_MIN_SECONDS * rate as f64
        && steady.len() as f64 >= DRONE_FRAMES * count as f64
        && steady.iter().sum::<f64>() / steady.len() as f64 >= DRONE_SHARE;
    Some(Spectrum {
        centroid_hz: (weighted / total).round(),
        tonal_share: (f64::from(tonal) / count as f64 * 1000.0).round() / 1000.0,
        bright_share: (bright / total * 1000.0).round() / 1000.0,
        drone_hz: drone.then(|| ((mode + 1) as f64 * bin_hz).round()),
    })
}

pub fn notes(spectrum: &Spectrum) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(hz) = spectrum.drone_hz {
        notes.push(format!(
            "a steady tone near {hz} Hz runs through most of the clip: it reads as a drone"
        ));
    }
    if spectrum.bright_share >= BRIGHT_SHARE {
        notes.push("most of the energy sits above 4 kHz: bright, it can sound harsh when loud".into());
    }
    if spectrum.tonal_share <= NOISY {
        notes.push("noise-like: no clear pitch".into());
    } else if spectrum.tonal_share >= TONAL && spectrum.drone_hz.is_none() {
        notes.push("tonal: a clear pitch".into());
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, seconds: f64, rate: i64, amplitude: f64) -> Vec<f64> {
        (0..(seconds * rate as f64) as usize)
            .map(|index| amplitude * (2.0 * PI * freq * index as f64 / rate as f64).sin())
            .collect()
    }

    #[test]
    fn a_full_scale_sine_measures_minus_three_lufs() {
        for rate in [44100, 48000] {
            let measured = loudness(&sine(997.0, 3.0, rate, 1.0), rate);
            assert!(
                (measured.integrated.expect("loud") + 3.01).abs() <= 0.15,
                "{rate}: {:?}",
                measured.integrated
            );
        }
        let quieter = loudness(&sine(997.0, 3.0, 48000, 0.1), 48000).integrated.expect("loud");
        assert!((quieter + 23.01).abs() <= 0.15);
        assert!(loudness(&[0.0; 48000], 48000).integrated.is_none());
    }

    #[test]
    fn a_steady_sine_is_a_drone_and_noise_is_flat() {
        let drone = spectrum(&sine(220.0, 2.0, 44100, 0.5), 44100).expect("audible");
        assert!(drone.drone_hz.is_some_and(|hz| (hz - 220.0).abs() < 22.0));
        let hum = spectrum(&sine(110.0, 2.0, 44100, 0.5), 44100).expect("audible");
        assert!(hum.drone_hz.is_some_and(|hz| (hz - 110.0).abs() < 11.0));
        let mut state: u64 = 7;
        let noise: Vec<f64> = (0..88200)
            .map(|_| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
            })
            .collect();
        let hiss = spectrum(&noise, 44100).expect("audible");
        assert!(hiss.drone_hz.is_none() && hiss.tonal_share <= NOISY && hiss.bright_share > BRIGHT_SHARE);
        let mut low = 0.0;
        let rumble: Vec<f64> = noise
            .iter()
            .map(|value| {
                low += 0.05 * (value - low);
                low
            })
            .collect();
        let air = spectrum(&rumble, 44100).expect("audible");
        assert!(air.drone_hz.is_none() && air.tonal_share <= NOISY);
        assert!(drone.tonal_share >= TONAL);
    }
}
