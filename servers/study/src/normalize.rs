use std::collections::HashSet;
use std::sync::LazyLock;

use fancy_regex::Regex;
use indexmap::IndexMap;

use crate::re::{Captures, captures, hit, pattern};

pub const PAGE_BREAK: &str = "\u{c}";
const EDGE_LINES: usize = 2;
const MIN_REPEATS: usize = 3;
const REPEAT_SHARE: f64 = 0.4;
const SEQUENCE_SHARE: f64 = 0.5;
const LIGATURES: &[(char, &str)] = &[
    ('\u{fb00}', "ff"),
    ('\u{fb01}', "fi"),
    ('\u{fb02}', "fl"),
    ('\u{fb03}', "ffi"),
    ('\u{fb04}', "ffl"),
    ('\u{fb05}', "st"),
    ('\u{fb06}', "st"),
];

static DIGIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\d$"));
static SPACE_SEPARATOR: LazyLock<Regex> = LazyLock::new(|| pattern(r"\p{Zs}"));
static FORMAT_CHARACTER: LazyLock<Regex> = LazyLock::new(|| pattern(r"\p{Cf}"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| pattern(r"[ \t]+"));
static TRAILING_SPACES: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m) +$"));
static BLANK_RUN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\n{3,}"));
static PAGE_NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\d{1,4}$"));
static TRAILING_NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r" (\d{1,4})$"));
static HYPHEN_BREAK: LazyLock<Regex> = LazyLock::new(|| pattern(r"([^\W\d_])-\n([^\W\d_])"));
static SOFT_BREAK: LazyLock<Regex> = LazyLock::new(|| pattern(r"([^\W\d_],?)\n([^\W\d_])"));

struct Candidate {
    position: usize,
    number: i64,
    whole: bool,
}

fn digit_value(ch: char) -> i64 {
    let mut start = ch as u32;
    while let Some(previous) = start.checked_sub(1).and_then(char::from_u32)
        && hit(&DIGIT, &previous.to_string())
    {
        start -= 1;
    }
    i64::from((ch as u32 - start) % 10)
}

fn number(digits: &str) -> i64 {
    digits.chars().fold(0, |total, ch| total * 10 + digit_value(ch))
}

fn round_half_even(value: f64) -> usize {
    value.round_ties_even() as usize
}

fn lines(page: &str) -> Vec<String> {
    compat::splitlines(page)
        .into_iter()
        .map(|line| compat::py_strip(line).to_string())
        .collect()
}

fn edges(lines: &[String]) -> Vec<&str> {
    let filled: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| !line.is_empty())
        .collect();
    let head = &filled[..EDGE_LINES.min(filled.len())];
    let tail = &filled[filled.len().saturating_sub(EDGE_LINES)..];
    head.iter().chain(tail).copied().collect()
}

fn furniture(pages: &[Vec<String>]) -> HashSet<String> {
    let mut counts: IndexMap<&str, usize> = IndexMap::new();
    for page in pages {
        let distinct: HashSet<&str> = edges(page).into_iter().collect();
        for line in distinct {
            *counts.entry(line).or_default() += 1;
        }
    }
    let threshold = MIN_REPEATS.max(round_half_even(pages.len() as f64 * REPEAT_SHARE));
    counts
        .into_iter()
        .filter(|(line, seen)| *seen >= threshold && !hit(&PAGE_NUMBER, line))
        .map(|(line, _)| line.to_string())
        .collect()
}

fn number_candidate(lines: &[String]) -> Option<Candidate> {
    let filled: Vec<usize> = (0..lines.len()).filter(|index| !lines[*index].is_empty()).collect();
    let (first, last) = (*filled.first()?, *filled.last()?);
    for position in [last, first] {
        if hit(&PAGE_NUMBER, &lines[position]) {
            return Some(Candidate {
                position,
                number: number(&lines[position]),
                whole: true,
            });
        }
    }
    let found = captures(&TRAILING_NUMBER, &lines[last]).into_iter().next()?;
    Some(Candidate {
        position: last,
        number: number(&found[1]),
        whole: false,
    })
}

fn without_page_numbers(pages: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let candidates: Vec<Option<Candidate>> = pages.iter().map(|lines| number_candidate(lines)).collect();
    let mut offsets: IndexMap<i64, usize> = IndexMap::new();
    for (index, found) in candidates.iter().enumerate() {
        if let Some(found) = found {
            *offsets.entry(found.number - index as i64).or_default() += 1;
        }
    }
    let Some((offset, agreeing)) =
        offsets
            .iter()
            .fold(None, |best: Option<(i64, usize)>, (offset, count)| match best {
                Some((_, top)) if top >= *count => best,
                _ => Some((*offset, *count)),
            })
    else {
        return pages;
    };
    if agreeing < 2.max(round_half_even(pages.len() as f64 * SEQUENCE_SHARE)) {
        return pages;
    }
    pages
        .into_iter()
        .zip(candidates)
        .enumerate()
        .map(|(index, (mut lines, found))| {
            if let Some(found) = found
                && found.number - index as i64 == offset
            {
                lines[found.position] = if found.whole {
                    String::new()
                } else {
                    TRAILING_NUMBER.replace_all(&lines[found.position], "").into_owned()
                };
            }
            lines
        })
        .collect()
}

fn join_if_lower(found: &Captures, joined: String) -> String {
    let after = &found[2];
    if after.chars().all(char::is_lowercase) {
        joined
    } else {
        found[0].to_string()
    }
}

fn reflow(text: &str) -> String {
    let text = SPACE_SEPARATOR.replace_all(text, " ");
    let text = FORMAT_CHARACTER.replace_all(&text, "");
    let text: String = text
        .chars()
        .map(|ch| {
            LIGATURES
                .iter()
                .find(|(ligature, _)| *ligature == ch)
                .map_or_else(|| ch.to_string(), |(_, plain)| plain.to_string())
        })
        .collect();
    let text = SPACES.replace_all(&text, " ");
    let text = TRAILING_SPACES.replace_all(&text, "");
    let text = HYPHEN_BREAK.replace_all(&text, |found: &Captures| {
        join_if_lower(found, format!("{}{}", &found[1], &found[2]))
    });
    let text = SOFT_BREAK.replace_all(&text, |found: &Captures| {
        join_if_lower(found, format!("{} {}", &found[1], &found[2]))
    });
    format!("{}\n", compat::py_strip(&BLANK_RUN.replace_all(&text, "\n\n")))
}

pub fn normalize_extracted(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let pages: Vec<Vec<String>> = text.split(PAGE_BREAK).map(lines).collect();
    let furniture = furniture(&pages);
    let pages: Vec<Vec<String>> = pages
        .into_iter()
        .map(|lines| lines.into_iter().filter(|line| !furniture.contains(line)).collect())
        .collect();
    let body = without_page_numbers(pages)
        .iter()
        .filter(|lines| lines.iter().any(|line| !line.is_empty()))
        .map(|lines| lines.join("\n").trim_matches('\n').to_string())
        .collect::<Vec<_>>()
        .join("\n\n");
    reflow(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_page_furniture_and_reflows() {
        let pages = [
            "Journal of Tests 12 (2024)\nFirst para that continues on the\nnext line and finishes here.\n\n\
            Second para about hyphen-\nation and \u{fb01}ne ligatures.\n1",
            "Figure 1. Caption\nSee the figure.\nJournal of Tests 12 (2024)\nA.  Author Name\nTable 1. Caption text. 2",
            "Journal of Tests 12 (2024)\n3. Heading\nBody starts here.\n3",
            "Journal of Tests 12 (2024)\nLast page text.\n4",
        ];
        let text = normalize_extracted(&pages.join(PAGE_BREAK));
        assert!(!text.contains("Journal of Tests") && !text.contains(PAGE_BREAK));
        assert!(text.contains("First para that continues on the next line and finishes here.\n\nSecond para"));
        assert!(text.contains("hyphenation and fine ligatures."));
        assert!(
            text.contains("See the figure.\nA. Author Name\nTable 1. Caption text.\n\n3. Heading\nBody starts here.")
        );
        assert!(text.ends_with("Last page text.\n"));
    }

    #[test]
    fn keeps_short_documents_and_uppercase_breaks() {
        let text = "Title\nBody of the note.\n12\nCOVID-\n19 figures\n";
        assert_eq!(normalize_extracted(text), text);
        assert_eq!(digit_value('\u{663}'), 3);
        assert_eq!(normalize_extracted("\u{fb01}ne\u{a0}\u{200b}text"), "fine text\n");
    }
}
