use std::f64::consts::PI;
use std::sync::LazyLock;

use crate::re::{Regex, pattern};

pub type Color = [f64; 4];

pub const WHITE: Color = [255.0, 255.0, 255.0, 1.0];

static FUNCTION: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\A(rgba?|hsla?|oklch|oklab)\(([^)]*)\)\z"));

pub fn py_min(first: f64, second: f64) -> f64 {
    if second < first { second } else { first }
}

pub fn py_max(first: f64, second: f64) -> f64 {
    if second > first { second } else { first }
}

fn py_mod(value: f64, divisor: f64) -> f64 {
    let remainder = value % divisor;
    if remainder == 0.0 {
        0.0_f64.copysign(divisor)
    } else if (remainder < 0.0) != (divisor < 0.0) {
        remainder + divisor
    } else {
        remainder
    }
}

pub fn py_float(text: &str) -> Option<f64> {
    let chars: Vec<char> = text.chars().collect();
    let joined = chars.iter().enumerate().all(|(index, ch)| {
        *ch != '_'
            || (index > 0
                && chars[index - 1].is_ascii_digit()
                && chars.get(index + 1).is_some_and(char::is_ascii_digit))
    });
    if !joined {
        return None;
    }
    text.replace('_', "").parse().ok()
}

fn is_separator(ch: char) -> bool {
    ch == ',' || ch == '/' || ch.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&ch)
}

fn numbers(body: &str) -> Vec<(f64, bool)> {
    compat::py_strip(body)
        .split(is_separator)
        .filter(|raw| !raw.is_empty())
        .filter_map(|raw| py_float(raw.trim_end_matches('%')).map(|value| (value, raw.ends_with('%'))))
        .collect()
}

fn from_hex(digits: &str) -> Option<Color> {
    let mut digits: String = if digits.len() <= 4 {
        digits.chars().flat_map(|ch| [ch, ch]).collect()
    } else {
        digits.to_string()
    };
    if digits.len() == 6 {
        digits.push_str("ff");
    }
    if digits.len() != 8 {
        return None;
    }
    let channel = |index: usize| u8::from_str_radix(&digits[index..index + 2], 16).map(f64::from).ok();
    Some([channel(0)?, channel(2)?, channel(4)?, channel(6)? / 255.0])
}

fn alpha(parts: &[(f64, bool)], index: usize) -> f64 {
    match parts.get(index) {
        None => 1.0,
        Some((value, percent)) => py_max(0.0, py_min(1.0, if *percent { value / 100.0 } else { *value })),
    }
}

fn from_hsl(parts: &[(f64, bool)]) -> Color {
    let hue = py_mod(parts[0].0, 360.0) / 360.0;
    let saturation = parts[1].0 / 100.0;
    let lightness = parts[2].0 / 100.0;
    let opacity = alpha(parts, 3);
    if saturation == 0.0 {
        let channel = lightness * 255.0;
        return [channel, channel, channel, opacity];
    }
    let second = if lightness < 0.5 {
        lightness * (1.0 + saturation)
    } else {
        lightness + saturation - lightness * saturation
    };
    let first = 2.0 * lightness - second;
    let channel = |shift: f64| {
        let value = py_mod(hue + shift, 1.0);
        let result = if value < 1.0 / 6.0 {
            first + (second - first) * 6.0 * value
        } else if value < 1.0 / 2.0 {
            second
        } else if value < 2.0 / 3.0 {
            first + (second - first) * (2.0 / 3.0 - value) * 6.0
        } else {
            first
        };
        result * 255.0
    };
    [channel(1.0 / 3.0), channel(0.0), channel(-1.0 / 3.0), opacity]
}

fn linear_to_srgb(value: f64) -> f64 {
    let value = if value <= 0.0031308 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    py_max(0.0, py_min(1.0, value)) * 255.0
}

fn from_oklab(lightness: f64, a: f64, b: f64, opacity: f64) -> Color {
    let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powf(3.0);
    let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powf(3.0);
    let s = (lightness - 0.0894841775 * a - 1.2914855480 * b).powf(3.0);
    let red = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let green = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let blue = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
    [
        linear_to_srgb(red),
        linear_to_srgb(green),
        linear_to_srgb(blue),
        opacity,
    ]
}

pub fn parse(value: &str) -> Option<Color> {
    let text = compat::py_strip(value);
    match text.to_lowercase().as_str() {
        "black" => return Some([0.0, 0.0, 0.0, 1.0]),
        "white" => return Some(WHITE),
        "transparent" => return Some([0.0, 0.0, 0.0, 0.0]),
        _ => {}
    }
    let digits = text.strip_prefix('#').unwrap_or(text);
    if (3..=8).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return from_hex(digits);
    }
    let call = FUNCTION.captures(text).ok()??;
    let name = call.get(1)?.as_str().to_lowercase();
    let parts = numbers(call.get(2)?.as_str());
    if parts.len() < 3 {
        return None;
    }
    if name.starts_with("rgb") {
        let channel = |index: usize| {
            let (value, percent) = parts[index];
            if percent { value * 255.0 / 100.0 } else { value }
        };
        return Some([channel(0), channel(1), channel(2), alpha(&parts, 3)]);
    }
    if name.starts_with("hsl") {
        return Some(from_hsl(&parts));
    }
    let lightness = if parts[0].1 { parts[0].0 / 100.0 } else { parts[0].0 };
    if name == "oklab" {
        return Some(from_oklab(lightness, parts[1].0, parts[2].0, alpha(&parts, 3)));
    }
    let chroma = if parts[1].1 {
        parts[1].0 * 0.4 / 100.0
    } else {
        parts[1].0
    };
    let hue = parts[2].0 * (PI / 180.0);
    Some(from_oklab(
        lightness,
        chroma * hue.cos(),
        chroma * hue.sin(),
        alpha(&parts, 3),
    ))
}

pub fn over(front: Color, back: Color) -> Color {
    let opacity = front[3];
    if opacity >= 1.0 {
        return [front[0], front[1], front[2], 1.0];
    }
    let mix = |index: usize| front[index] * opacity + back[index] * (1.0 - opacity);
    [mix(0), mix(1), mix(2), 1.0]
}

pub fn luminance(color: Color) -> f64 {
    let linear = |raw: f64| {
        let value = py_max(0.0, py_min(255.0, raw)) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2])
}

pub fn contrast(front: Color, back: Color) -> f64 {
    let solid = over(front, back);
    let (first, second) = (luminance(solid), luminance(back));
    (py_max(first, second) + 0.05) / (py_min(first, second) + 0.05)
}

pub fn to_hex(color: Color) -> String {
    let byte = |value: f64| format!("{:02x}", value.round_ties_even() as i64);
    let mut text: String = std::iter::once("#".to_string())
        .chain(
            color[..3]
                .iter()
                .map(|channel| byte(py_max(0.0, py_min(255.0, *channel)))),
        )
        .collect();
    if color[3] < 1.0 {
        text.push_str(&byte(color[3] * 255.0));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: Color = [0.0, 0.0, 0.0, 1.0];

    #[test]
    fn parses_hex_and_functional_notations() {
        assert_eq!(parse("#fff"), Some(WHITE));
        assert_eq!(parse("000000"), Some(BLACK));
        assert_eq!(parse("rgb(255, 255, 255)"), Some(WHITE));
        assert_eq!(parse("rgba(0,0,0,0.5)").map(|color| color[3]), Some(0.5));
        assert_eq!(
            parse("hsl(210 40% 50%)"),
            Some([76.50000000000001, 127.49999999999996, 178.5, 1.0])
        );
        assert_eq!(parse("oklch(100% 0 0)").map(to_hex).as_deref(), Some("#ffffff"));
        assert_eq!(parse("rgb(1_0 2_0 30)"), Some([10.0, 20.0, 30.0, 1.0]));
        assert!(parse("#12345").is_none() && parse("not-a-color").is_none() && parse("").is_none());
    }

    #[test]
    fn measures_the_way_wcag_defines_it() {
        assert_eq!(luminance(WHITE), 1.0);
        assert_eq!(contrast(BLACK, WHITE), 21.0);
        assert_eq!(
            compat::round_to(contrast(parse("#767676").unwrap_or(BLACK), WHITE), 2),
            4.54
        );
        assert_eq!(over(parse("#123456").unwrap_or(BLACK), WHITE), [18.0, 52.0, 86.0, 1.0]);
        assert_eq!(to_hex([255.0, 0.0, 0.0, 0.5]), "#ff000080");
        assert_eq!(to_hex([0.5, 1.5, 2.5, 1.0]), "#000202");
    }
}
