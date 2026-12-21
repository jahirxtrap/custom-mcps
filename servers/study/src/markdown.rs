use std::sync::LazyLock;

use fancy_regex::Regex;

use crate::re::{captures, pattern};

const WHOLE: usize = 0;

static MARKUP: LazyLock<Vec<(Regex, &'static [usize])>> = LazyLock::new(|| {
    [
        (r"(?s)\A---\n.*?\n(?:---|\.\.\.)[ \t]*\n", &[WHOLE][..]),
        (r"(?sm)^(?:```|~~~).*?^(?:```|~~~)[ \t]*$", &[WHOLE]),
        (r"(?s)<!--.*?-->", &[WHOLE]),
        (r"`[^`\n]+`", &[WHOLE]),
        (r"<[^<>\n]+>", &[WHOLE]),
        (r"!\[[^\]\n]*\]\([^)\n]*\)", &[WHOLE]),
        (r"(\[)([^\]\n]*)(\]\([^)\n]*\))", &[1, 3]),
        (r"\[[^\]\n]*@[^\]\n]*\]", &[WHOLE]),
        (r"\[\^[^\]\n]+\]:?", &[WHOLE]),
        (r"(?<![\w@])@[\w:.#$%&+?<>~/-]*\w", &[WHOLE]),
        (r"\{[^{}\n]*\}", &[WHOLE]),
        (r"https?://[^\s<>)\]]+", &[WHOLE]),
        (r"(?m)^[ \t]{0,3}#{1,6}[ \t]+", &[WHOLE]),
        (r"(?m)^[ \t]*(?:[-*+]|\d{1,3}[.)])[ \t]+", &[WHOLE]),
        (r"(?m)^[ \t]*>[ \t]?", &[WHOLE]),
        (r"(?m)^:[ \t]+", &[WHOLE]),
        (r"(?m)^:{3,}.*$", &[WHOLE]),
        (r"(?m)^[ \t]*[|:\- \t]*-{3,}[|:\- \t]*$", &[WHOLE]),
        (r"(?m)^[ \t]*(?:\*{3,}|_{3,})[ \t]*$", &[WHOLE]),
        (r"\|", &[WHOLE]),
        (r"(\*{1,3}|_{1,3})(?=\S)(.+?)(?<=\S)(\1)", &[1, 3]),
        (r"(\\)[\\`*_{}\[\]()#+\-.!>|~]", &[1]),
    ]
    .into_iter()
    .map(|(source, groups)| (pattern(source), groups))
    .collect()
});

fn tidy_gaps(chars: &[char], keep: &mut [bool]) {
    let mut index = 0;
    while index < chars.len() {
        if keep[index] {
            index += 1;
            continue;
        }
        let mut end = index;
        while end < chars.len() && !keep[end] {
            end += 1;
        }
        if index > 0 && keep[index - 1] && chars[index - 1] == ' ' && end < chars.len() && chars[end] == ' ' {
            keep[index - 1] = false;
        }
        index = end;
    }
}

pub struct Plain {
    pub chars: Vec<char>,
    pub origins: Vec<usize>,
}

pub fn plain_text(text: &str) -> Plain {
    let chars: Vec<char> = text.chars().collect();
    let mut position = vec![0usize; text.len() + 1];
    for (index, (offset, _)) in text.char_indices().enumerate() {
        position[offset] = index;
    }
    position[text.len()] = chars.len();
    let mut keep = vec![true; chars.len()];
    for (regex, groups) in MARKUP.iter() {
        for found in captures(regex, text) {
            for group in groups.iter() {
                if let Some(span) = found.get(*group) {
                    keep[position[span.start()]..position[span.end()]].fill(false);
                }
            }
        }
    }
    tidy_gaps(&chars, &mut keep);
    let origins: Vec<usize> = (0..chars.len()).filter(|index| keep[*index]).collect();
    Plain {
        chars: origins.iter().map(|index| chars[*index]).collect(),
        origins,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markup_and_keeps_origins() {
        let source = "---\ntitle: Deck\n---\n# Title\n\nA **bold** word with [link](https://x.y/z) and cite [@key2020, p. 3].\n\n\
            ![fig](img.png){width=50%}\n: Figure caption\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n\
            ::: {custom-style=\"Figure\"}\nIllustration 1 Source\n:::\n\n\
            See <span class=\"x\">note</span>, `code` and @other2021 at the end.\n";
        let plain = plain_text(source);
        let text: String = plain.chars.iter().collect();
        assert_eq!(
            text,
            "Title\n\nA bold word with link and cite .\n\n\nFigure caption\n\n a b \n\n 1 2 \n\n\n\
            Illustration 1 Source\n\n\nSee note, and at the end.\n"
        );
        let source_chars: Vec<char> = source.chars().collect();
        for word in ["bold", "link", "note"] {
            let start = plain.origins[text.find(word).expect("word")];
            assert_eq!(source_chars[start..start + word.len()].iter().collect::<String>(), word);
        }
        assert_eq!(plain.origins.len(), plain.chars.len());
    }
}
