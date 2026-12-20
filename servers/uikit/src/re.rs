pub use fancy_regex::Regex;

pub type Captures<'t> = fancy_regex::Captures<'t, str>;

pub fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

pub fn hit(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

pub fn captures<'t>(regex: &Regex, text: &'t str) -> Vec<Captures<'t>> {
    regex.captures_iter(text).filter_map(Result::ok).collect()
}

pub fn group<'t>(found: &Captures<'t>, index: usize) -> &'t str {
    found.get(index).map_or("", |matched| matched.as_str())
}

pub fn findall(regex: &Regex, text: &str) -> Vec<String> {
    captures(regex, text)
        .iter()
        .map(|found| group(found, if found.len() > 1 { 1 } else { 0 }).to_string())
        .collect()
}
