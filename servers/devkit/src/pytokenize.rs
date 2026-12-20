use std::sync::LazyLock;

use fancy_regex::Regex;

const PSEUDO_TOKEN: &str = r#"[ \f\t]*((\\\r?\n|\z|#[^\r\n]*|((|F|B|rB|fR|Rf|R|RB|rF|b|r|RF|Rb|u|BR|Fr|rf|U|br|fr|f|Br|bR|rb|FR)'''|(|F|B|rB|fR|Rf|R|RB|rF|b|r|RF|Rb|u|BR|Fr|rf|U|br|fr|f|Br|bR|rb|FR)"""))|(([0-9](?:_?[0-9])*[jJ]|(([0-9](?:_?[0-9])*\.(?:[0-9](?:_?[0-9])*)?|\.[0-9](?:_?[0-9])*)([eE][-+]?[0-9](?:_?[0-9])*)?|[0-9](?:_?[0-9])*[eE][-+]?[0-9](?:_?[0-9])*)[jJ])|(([0-9](?:_?[0-9])*\.(?:[0-9](?:_?[0-9])*)?|\.[0-9](?:_?[0-9])*)([eE][-+]?[0-9](?:_?[0-9])*)?|[0-9](?:_?[0-9])*[eE][-+]?[0-9](?:_?[0-9])*)|(0[xX](?:_?[0-9a-fA-F])+|0[bB](?:_?[01])+|0[oO](?:_?[0-7])+|(?:0(?:_?0)*|[1-9](?:_?[0-9])*)))|(\r?\n|(\~|\}|\|=|\||\{|\^=|\^|\]|\[|@=|@|>>=|>>|>=|>|==|=|<=|<<=|<<|<|;|:=|:|/=|//=|//|/|\.\.\.|\.|\->|\-=|\-|,|\+=|\+|\*=|\*\*=|\*\*|\*|\)|\(|\&=|\&|%=|%|!=))|((|F|B|rB|fR|Rf|R|RB|rF|b|r|RF|Rb|u|BR|Fr|rf|U|br|fr|f|Br|bR|rb|FR)'[^\n'\\]*(?:\\.[^\n'\\]*)*('|\\\r?\n)|(|F|B|rB|fR|Rf|R|RB|rF|b|r|RF|Rb|u|BR|Fr|rf|U|br|fr|f|Br|bR|rb|FR)"[^\n"\\]*(?:\\.[^\n"\\]*)*("|\\\r?\n))|\w+)"#;
const SINGLE: &str = r#"[^'\\]*(?:\\.[^'\\]*)*'"#;
const DOUBLE: &str = r#"[^"\\]*(?:\\.[^"\\]*)*""#;
const SINGLE3: &str = r#"[^'\\]*(?:(?:\\.|'(?!''))[^'\\]*)*'''"#;
const DOUBLE3: &str = r#"[^"\\]*(?:(?:\\.|"(?!""))[^"\\]*)*""""#;
const SINGLE_QUOTED: [&str; 50] = [
    "\"", "'", "B\"", "B'", "BR\"", "BR'", "Br\"", "Br'", "F\"", "F'", "FR\"", "FR'", "Fr\"", "Fr'", "R\"", "R'",
    "RB\"", "RB'", "RF\"", "RF'", "Rb\"", "Rb'", "Rf\"", "Rf'", "U\"", "U'", "b\"", "b'", "bR\"", "bR'", "br\"", "br'",
    "f\"", "f'", "fR\"", "fR'", "fr\"", "fr'", "r\"", "r'", "rB\"", "rB'", "rF\"", "rF'", "rb\"", "rb'", "rf\"", "rf'",
    "u\"", "u'",
];
const TRIPLE_QUOTED: [&str; 50] = [
    "\"\"\"", "'''", "B\"\"\"", "B'''", "BR\"\"\"", "BR'''", "Br\"\"\"", "Br'''", "F\"\"\"", "F'''", "FR\"\"\"",
    "FR'''", "Fr\"\"\"", "Fr'''", "R\"\"\"", "R'''", "RB\"\"\"", "RB'''", "RF\"\"\"", "RF'''", "Rb\"\"\"", "Rb'''",
    "Rf\"\"\"", "Rf'''", "U\"\"\"", "U'''", "b\"\"\"", "b'''", "bR\"\"\"", "bR'''", "br\"\"\"", "br'''", "f\"\"\"",
    "f'''", "fR\"\"\"", "fR'''", "fr\"\"\"", "fr'''", "r\"\"\"", "r'''", "rB\"\"\"", "rB'''", "rF\"\"\"", "rF'''",
    "rb\"\"\"", "rb'''", "rf\"\"\"", "rf'''", "u\"\"\"", "u'''",
];
const TAB_SIZE: usize = 8;

fn anchored(source: &str) -> Regex {
    Regex::new(&format!(r"\A(?:{source})")).expect("tokenize pattern")
}

static PSEUDO: LazyLock<Regex> = LazyLock::new(|| anchored(PSEUDO_TOKEN));
static ENDS: LazyLock<[Regex; 4]> =
    LazyLock::new(|| [anchored(SINGLE), anchored(DOUBLE), anchored(SINGLE3), anchored(DOUBLE3)]);

pub struct Comment {
    pub line: usize,
    pub text: String,
}

fn end_pattern(quote: char, triple: bool) -> &'static Regex {
    let index = match (quote, triple) {
        ('\'', false) => 0,
        ('"', false) => 1,
        ('\'', true) => 2,
        _ => 3,
    };
    &ENDS[index]
}

fn matched_end(regex: &Regex, text: &str) -> Option<usize> {
    regex.find(text).ok().flatten().map(|found| found.end())
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn prefix_chars(token: &str, count: usize) -> &str {
    let end = token
        .char_indices()
        .nth(count)
        .map(|(index, _)| index)
        .unwrap_or(token.len());
    &token[..end]
}

struct Continued {
    end: &'static Regex,
    needs_backslash: bool,
}

pub fn comments(text: &str) -> Result<Vec<Comment>, ()> {
    let source = lines(text);
    let mut found = Vec::new();
    let (mut number, mut depth, mut continued) = (0usize, 0i64, false);
    let mut indents = vec![0usize];
    let mut string: Option<Continued> = None;
    let mut next = source.into_iter();
    loop {
        let line = next.next().unwrap_or("");
        number += 1;
        let (mut pos, max) = (0usize, line.len());
        if let Some(open) = &string {
            if line.is_empty() {
                return Err(());
            }
            if let Some(end) = matched_end(open.end, line) {
                pos = end;
                string = None;
            } else if open.needs_backslash && !line.ends_with("\\\n") && !line.ends_with("\\\r\n") {
                string = None;
                continue;
            } else {
                continue;
            }
        } else if depth == 0 && !continued {
            if line.is_empty() {
                break;
            }
            let mut column = 0;
            let bytes = line.as_bytes();
            while pos < max {
                match bytes[pos] {
                    b' ' => column += 1,
                    b'\t' => column = (column / TAB_SIZE + 1) * TAB_SIZE,
                    b'\x0c' => column = 0,
                    _ => break,
                }
                pos += 1;
            }
            if pos == max {
                break;
            }
            match bytes[pos] {
                b'#' => {
                    found.push(Comment {
                        line: number,
                        text: line[pos..].trim_end_matches(['\r', '\n']).to_string(),
                    });
                    continue;
                }
                b'\r' | b'\n' => continue,
                _ => {}
            }
            if column > *indents.last().unwrap_or(&0) {
                indents.push(column);
            }
            while column < *indents.last().unwrap_or(&0) {
                if !indents.contains(&column) {
                    return Err(());
                }
                indents.pop();
            }
        } else {
            if line.is_empty() {
                return Err(());
            }
            continued = false;
        }
        while pos < max {
            let Some(captures) = PSEUDO.captures(&line[pos..]).ok().flatten() else {
                pos += line[pos..].chars().next().map(char::len_utf8).unwrap_or(1);
                continue;
            };
            let token_span = captures.get(1).map(|token| (pos + token.start(), pos + token.end()));
            let Some((start, end)) = token_span else {
                pos += line[pos..].chars().next().map(char::len_utf8).unwrap_or(1);
                continue;
            };
            pos = end;
            if start == end {
                continue;
            }
            let token = &line[start..end];
            let initial = token.chars().next().unwrap_or_default();
            if initial.is_ascii_digit() || (initial == '.' && token != "." && token != "...") {
                continue;
            }
            if initial == '\r' || initial == '\n' {
                continue;
            }
            if initial == '#' {
                found.push(Comment {
                    line: number,
                    text: token.to_string(),
                });
                continue;
            }
            if TRIPLE_QUOTED.contains(&token) {
                let quote = token.chars().last().unwrap_or('"');
                let end_regex = end_pattern(quote, true);
                match matched_end(end_regex, &line[pos..]) {
                    Some(close) => pos += close,
                    None => {
                        string = Some(Continued {
                            end: end_regex,
                            needs_backslash: false,
                        });
                        break;
                    }
                }
                continue;
            }
            let quoted = (1..=3).any(|count| SINGLE_QUOTED.contains(&prefix_chars(token, count)));
            if quoted {
                if token.ends_with('\n') {
                    let quote = token
                        .chars()
                        .take(3)
                        .find(|ch| *ch == '\'' || *ch == '"')
                        .unwrap_or('"');
                    string = Some(Continued {
                        end: end_pattern(quote, false),
                        needs_backslash: true,
                    });
                    break;
                }
                continue;
            }
            match initial {
                '\\' => continued = true,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(text: &str) -> Result<Vec<usize>, ()> {
        comments(text).map(|found| found.into_iter().map(|comment| comment.line).collect())
    }

    #[test]
    fn comments_outside_strings_only() {
        let text =
            "x = 1  # one\ns = '# not'\nt = \"\"\"\n# inside\n\"\"\"\n# two\ndef f(a,\n      b):  # three\n    pass\n";
        assert_eq!(lines_of(text), Ok(vec![1, 6, 8]));
    }

    #[test]
    fn unterminated_blocks_fail_like_python() {
        assert!(lines_of("x = \"\"\"never closed\n# a\n").is_err());
        assert!(lines_of("f(1,\n# a\n").is_err());
        assert!(lines_of("if x:\n        a = 1\n    b = 2\n").is_err());
        assert_eq!(lines_of("x = 'open\n# fine\n"), Ok(vec![2]));
    }
}
