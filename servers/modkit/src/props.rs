use std::path::Path;

use compat::{PyText, read_text, splitlines};
use indexmap::IndexMap;

pub type Properties = IndexMap<String, String>;

pub fn parse_properties(path: &Path) -> Result<Properties, String> {
    let mut result = Properties::new();
    for line in splitlines(&read_text(path)?) {
        let stripped = line.py_strip();
        if stripped.is_empty() || stripped.starts_with(['#', '!']) {
            continue;
        }
        if let Some((key, value)) = stripped.split_once('=') {
            result.insert(key.py_strip().to_string(), value.py_strip().to_string());
        }
    }
    Ok(result)
}

pub fn properties_of(base: &Path) -> Result<Properties, String> {
    let file = base.join("gradle.properties");
    if file.is_file() {
        parse_properties(&file)
    } else {
        Ok(Properties::new())
    }
}

pub fn parse_mc_version(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|piece| {
            let digits: String = piece.chars().filter(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        })
        .collect()
}

pub fn at_least(version: &str, floor: &[u64]) -> bool {
    parse_mc_version(version).as_slice() >= floor
}

pub fn java_for_mc(version: &str) -> u32 {
    if at_least(version, &[26, 1]) {
        25
    } else if at_least(version, &[1, 20, 5]) {
        21
    } else if at_least(version, &[1, 18]) {
        17
    } else if at_least(version, &[1, 17]) {
        16
    } else {
        21
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_follows_the_minecraft_version() {
        let cases = [
            ("26.1", 25),
            ("26.1.2", 25),
            ("1.21.11", 21),
            ("1.20.5", 21),
            ("1.20.4", 17),
            ("1.17.1", 16),
        ];
        for (version, java) in cases {
            assert_eq!(java_for_mc(version), java, "{version}");
        }
        assert_eq!(parse_mc_version("1.21-pre1"), [1, 211]);
    }
}
