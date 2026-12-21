use std::f64::consts::PI;

use crate::random::Pcg64;

const TWO_PI: f64 = 2.0 * PI;
const PAIRWISE_BLOCK: usize = 128;
const UNROLL: usize = 8;

pub fn linspace(start: f64, stop: f64, num: usize, endpoint: bool) -> Vec<f64> {
    let div = if endpoint { num as f64 - 1.0 } else { num as f64 };
    let delta = stop - start;
    let step = delta / div;
    let mut values: Vec<f64> = (0..num)
        .map(|index| {
            let index = index as f64;
            let scaled = if div <= 0.0 {
                index * delta
            } else if step == 0.0 {
                index / div * delta
            } else {
                index * step
            };
            scaled + start
        })
        .collect();
    if endpoint && num > 1 {
        values[num - 1] = stop;
    }
    values
}

pub fn sample_count(duration: f64, sample_rate: i64) -> Result<usize, String> {
    let rounded = (duration * sample_rate as f64).round_ties_even();
    if rounded.is_nan() {
        return Err("cannot convert float NaN to integer".into());
    }
    if rounded.is_infinite() {
        return Err("cannot convert float infinity to integer".into());
    }
    Ok((rounded as i64).max(1) as usize)
}

fn time(duration: f64, sample_rate: i64) -> Result<Vec<f64>, String> {
    Ok(linspace(0.0, duration, sample_count(duration, sample_rate)?, false))
}

fn wave(shape: &str, phase: &[f64]) -> Result<Vec<f64>, String> {
    let fold = |value: f64| value / TWO_PI;
    Ok(match shape {
        "sine" => phase.iter().map(|value| value.sin()).collect(),
        "square" => phase
            .iter()
            .map(|value| {
                let sine = value.sin();
                if sine > 0.0 {
                    1.0
                } else if sine < 0.0 {
                    -1.0
                } else if sine == 0.0 {
                    0.0
                } else {
                    sine
                }
            })
            .collect(),
        "saw" => phase
            .iter()
            .map(|value| 2.0 * (fold(*value) - (fold(*value) + 0.5).floor()))
            .collect(),
        "triangle" => phase
            .iter()
            .map(|value| 2.0 * (2.0 * (fold(*value) - (fold(*value) + 0.5).floor())).abs() - 1.0)
            .collect(),
        other => return Err(format!("unknown wave: {other}")),
    })
}

pub fn osc(shape: &str, freq: f64, duration: f64, sample_rate: i64) -> Result<Vec<f64>, String> {
    let scale = TWO_PI * freq;
    wave(
        shape,
        &time(duration, sample_rate)?
            .iter()
            .map(|t| scale * t)
            .collect::<Vec<_>>(),
    )
}

pub fn sweep(
    shape: &str,
    f0: f64,
    f1: f64,
    duration: f64,
    sample_rate: i64,
    exponential: bool,
) -> Result<Vec<f64>, String> {
    let span = duration.max(1e-9);
    let ratio = f1 / f0;
    let mut total = 0.0;
    let phase: Vec<f64> = time(duration, sample_rate)?
        .iter()
        .map(|t| {
            let freq = if exponential && f0 > 0.0 && f1 > 0.0 {
                f0 * ratio.powf(t / span)
            } else {
                f0 + (f1 - f0) * (t / span)
            };
            total += freq;
            TWO_PI * total / sample_rate as f64
        })
        .collect();
    wave(shape, &phase)
}

pub fn fm(
    carrier: f64,
    modulator: f64,
    index: f64,
    duration: f64,
    sample_rate: i64,
    shape: &str,
) -> Result<Vec<f64>, String> {
    let (carrier_scale, modulator_scale) = (TWO_PI * carrier, TWO_PI * modulator);
    let phase: Vec<f64> = time(duration, sample_rate)?
        .iter()
        .map(|t| carrier_scale * t + index * (modulator_scale * t).sin())
        .collect();
    wave(shape, &phase)
}

pub fn ring(first: f64, second: f64, duration: f64, sample_rate: i64, shape: &str) -> Result<Vec<f64>, String> {
    let a = osc(shape, first, duration, sample_rate)?;
    let b = osc(shape, second, duration, sample_rate)?;
    Ok(a.iter().zip(b).map(|(x, y)| x * y).collect())
}

pub fn pluck(freq: f64, duration: f64, sample_rate: i64, decay: f64, seed: u64) -> Result<Vec<f64>, String> {
    let count = sample_count(duration, sample_rate)?;
    let period = ((sample_rate as f64 / freq.max(1.0)).trunc() as i64).max(2) as usize;
    let mut buffer = Pcg64::new(seed).uniform(-1.0, 1.0, period);
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let slot = index % period;
        out.push(buffer[slot]);
        buffer[slot] = decay * 0.5 * (buffer[slot] + buffer[(index + 1) % period]);
    }
    Ok(out)
}

pub fn noise(duration: f64, sample_rate: i64, coefficient: f64, seed: u64) -> Result<Vec<f64>, String> {
    let raw = Pcg64::new(seed).uniform(-1.0, 1.0, sample_count(duration, sample_rate)?);
    Ok(smooth(&raw, coefficient))
}

fn smooth(samples: &[f64], coefficient: f64) -> Vec<f64> {
    if coefficient <= 0.0 {
        return samples.to_vec();
    }
    let mut previous = 0.0;
    samples
        .iter()
        .map(|value| {
            previous = previous * coefficient + value * (1.0 - coefficient);
            previous
        })
        .collect()
}

pub struct Envelope {
    pub power: f64,
    pub attack: f64,
    pub decay: f64,
    pub sustain: f64,
    pub release: f64,
}

fn samples_of(seconds: f64, sample_rate: i64) -> usize {
    ((seconds * sample_rate as f64).trunc() as i64).max(0) as usize
}

pub fn envelope(shape: &str, duration: f64, sample_rate: i64, settings: &Envelope) -> Result<Vec<f64>, String> {
    let count = sample_count(duration, sample_rate)?;
    if shape == "decay" {
        return Ok(linspace(0.0, 1.0, count, false)
            .iter()
            .map(|t| (1.0 - t).clamp(0.0, 1.0).powf(settings.power))
            .collect());
    }
    if shape == "hump" {
        return Ok(linspace(0.0, 1.0, count, false)
            .iter()
            .map(|t| (PI * t).sin().powf(settings.power))
            .collect());
    }
    let mut env = vec![0.0; count];
    let attack = count.min(samples_of(settings.attack, sample_rate));
    if shape == "ar" {
        env[..attack].copy_from_slice(&linspace(0.0, 1.0, attack, true));
        env[attack..].copy_from_slice(&linspace(1.0, 0.0, count - attack, true));
        return Ok(env);
    }
    let decay = (count - attack).min(samples_of(settings.decay, sample_rate));
    let release = (count - attack - decay).min(samples_of(settings.release, sample_rate));
    let hold = count - attack - decay - release;
    let mut at = 0;
    env[at..at + attack].copy_from_slice(&linspace(0.0, 1.0, attack, true));
    at += attack;
    env[at..at + decay].copy_from_slice(&linspace(1.0, settings.sustain, decay, true));
    at += decay;
    env[at..at + hold].fill(settings.sustain);
    at += hold;
    env[at..at + release].copy_from_slice(&linspace(settings.sustain, 0.0, release, true));
    Ok(env)
}

pub fn low_pass(samples: &[f64], coefficient: f64) -> Vec<f64> {
    smooth(samples, coefficient)
}

pub fn high_pass(samples: &[f64], coefficient: f64) -> Vec<f64> {
    samples
        .iter()
        .zip(low_pass(samples, coefficient))
        .map(|(value, low)| value - low)
        .collect()
}

pub fn bitcrush(samples: &[f64], bits: i64) -> Vec<f64> {
    if bits <= 0 || bits >= 16 {
        return samples.to_vec();
    }
    let half = 2f64.powi(bits as i32) / 2.0;
    samples
        .iter()
        .map(|value| (value * half).round_ties_even() / half)
        .collect()
}

pub fn drive(samples: &[f64], amount: f64) -> Vec<f64> {
    if amount <= 0.0 {
        return samples.to_vec();
    }
    samples.iter().map(|value| (value * (1.0 + amount)).tanh()).collect()
}

pub fn mix(layers: &[Vec<f64>]) -> Vec<f64> {
    let length = layers.iter().map(Vec::len).max().unwrap_or(1);
    let mut out = vec![0.0; length];
    for layer in layers {
        for (slot, value) in out.iter_mut().zip(layer) {
            *slot += value;
        }
    }
    out
}

pub fn peak(samples: &[f64]) -> f64 {
    samples.iter().fold(0.0_f64, |top, value| top.max(value.abs()))
}

pub fn peak_normalize(samples: Vec<f64>, target: f64) -> Vec<f64> {
    let top = peak(&samples);
    if target <= 0.0 || top == 0.0 {
        return samples;
    }
    let scale = target / top;
    samples.into_iter().map(|value| value * scale).collect()
}

pub fn pairwise_sum(values: &[f64]) -> f64 {
    let count = values.len();
    if count < UNROLL {
        return values.iter().fold(0.0, |total, value| total + value);
    }
    if count <= PAIRWISE_BLOCK {
        let mut partial = [0.0; UNROLL];
        partial.copy_from_slice(&values[..UNROLL]);
        let whole = count - count % UNROLL;
        let (chunks, _) = values[UNROLL..whole].as_chunks::<UNROLL>();
        for chunk in chunks {
            for (slot, value) in partial.iter_mut().zip(chunk) {
                *slot += value;
            }
        }
        let mut total = ((partial[0] + partial[1]) + (partial[2] + partial[3]))
            + ((partial[4] + partial[5]) + (partial[6] + partial[7]));
        for value in &values[whole..] {
            total += value;
        }
        return total;
    }
    let mut half = count / 2;
    half -= half % UNROLL;
    pairwise_sum(&values[..half]) + pairwise_sum(&values[half..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linspace_follows_numpy() {
        assert_eq!(linspace(0.0, 1.0, 4, false), [0.0, 0.25, 0.5, 0.75]);
        assert_eq!(linspace(1.0, 0.6, 3, true), [1.0, 0.8, 0.6]);
        assert_eq!(linspace(0.0, 1.0, 1, true), [0.0]);
        assert!(linspace(0.0, 1.0, 0, true).is_empty());
    }

    #[test]
    fn filters_and_envelopes_keep_their_shape() {
        assert_eq!(high_pass(&[1.0, 2.0], 0.0), [0.0, 0.0]);
        assert_eq!(bitcrush(&[0.3, -0.26], 2), [0.5, -0.5]);
        let settings = Envelope {
            power: 2.0,
            attack: 0.0,
            decay: 0.0,
            sustain: 0.5,
            release: 0.0,
        };
        assert_eq!(envelope("adsr", 0.004, 1000, &settings), Ok(vec![0.5; 4]));
        assert_eq!(mix(&[vec![1.0, 1.0], vec![2.0]]), [3.0, 1.0]);
    }
}
