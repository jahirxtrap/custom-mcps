use std::sync::LazyLock;

use fancy_regex::Regex;

#[derive(Clone, Copy, PartialEq)]
enum Dialect {
    Rust,
    Kotlin,
    Java,
    CSharp,
    Go,
    Dart,
    Swift,
    C,
    Cpp,
    Js,
    Css,
    Scss,
    Sql,
    Shell,
    GdScript,
    PowerShell,
}

#[derive(Clone)]
enum State {
    Code {
        interpolation: bool,
        braces: usize,
    },
    Quoted {
        quote: char,
        escape: Option<char>,
        multiline: bool,
    },
    Doubled(char),
    Closer {
        closer: String,
        escape: bool,
    },
    Template,
    Block {
        opener: &'static str,
        closer: &'static str,
        nested: bool,
        depth: usize,
    },
    LineComment,
    Heredoc {
        delimiter: String,
        strip_tabs: bool,
    },
}

impl State {
    fn literal(&self) -> bool {
        !matches!(self, State::Code { .. } | State::Block { .. } | State::LineComment)
    }
}

static CHAR_LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]{1,6}\}|u[0-9a-fA-F]{4}|.)|[^\\'\n])'").expect("pattern")
});
static C_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A'(?:\\.|[^\\'\n]){1,8}'").expect("pattern"));
static HEREDOC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\A<<(-?)[ \t]*(['"]?)([A-Za-z_][\w-]*)\2"#).expect("pattern"));
static SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script\b[^>]*>(.*?)</script\s*>").expect("pattern"));
static STYLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<style\b([^>]*)>(.*?)</style\s*>").expect("pattern"));
const REGEX_KEYWORDS: &[&str] = &[
    "return", "typeof", "case", "in", "of", "delete", "void", "throw", "new", "else", "do", "yield", "await",
];

fn dialect(suffix: &str) -> Option<Dialect> {
    Some(match suffix.to_lowercase().as_str() {
        ".rs" => Dialect::Rust,
        ".kt" | ".kts" => Dialect::Kotlin,
        ".java" => Dialect::Java,
        ".cs" => Dialect::CSharp,
        ".go" => Dialect::Go,
        ".dart" => Dialect::Dart,
        ".swift" => Dialect::Swift,
        ".c" | ".h" => Dialect::C,
        ".cpp" | ".hpp" => Dialect::Cpp,
        ".ts" | ".tsx" | ".js" | ".jsx" | ".mjs" | ".cjs" => Dialect::Js,
        ".css" => Dialect::Css,
        ".scss" | ".less" => Dialect::Scss,
        ".sql" => Dialect::Sql,
        ".sh" => Dialect::Shell,
        ".gd" => Dialect::GdScript,
        ".ps1" => Dialect::PowerShell,
        _ => return None,
    })
}

fn identifier(ch: Option<char>) -> bool {
    ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
}

fn block(opener: &'static str, closer: &'static str, nested: bool) -> State {
    State::Block {
        opener,
        closer,
        nested,
        depth: 1,
    }
}

fn quoted(quote: char, escape: Option<char>, multiline: bool) -> State {
    State::Quoted {
        quote,
        escape,
        multiline,
    }
}

fn closer(closer: impl Into<String>, escape: bool) -> State {
    State::Closer {
        closer: closer.into(),
        escape,
    }
}

fn regex_allowed(before: &str) -> bool {
    let trimmed = before.trim_end();
    let Some(last) = trimmed.chars().next_back() else {
        return true;
    };
    if "(,=:[!&|?{};+-*%<>~^".contains(last) {
        return true;
    }
    let word: String = trimmed
        .chars()
        .rev()
        .take_while(|ch| identifier(Some(*ch)))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    REGEX_KEYWORDS.contains(&word.as_str())
}

fn regex_length(rest: &str) -> Option<usize> {
    let mut class = false;
    let mut chars = rest.char_indices().skip(1);
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\n' => return None,
            '\\' => {
                chars.next();
            }
            '[' => class = true,
            ']' => class = false,
            '/' if !class => {
                let flags = rest[index + 1..].chars().take_while(char::is_ascii_alphabetic).count();
                return Some(index + 1 + flags);
            }
            _ => {}
        }
    }
    None
}

fn opening(dialect: Dialect, rest: &str, previous: Option<char>, before: &str) -> Option<(State, usize)> {
    let starts = |prefix: &str| rest.starts_with(prefix);
    let fresh = !identifier(previous);
    match dialect {
        Dialect::Sql => {
            return match () {
                _ if starts("--") => Some((State::LineComment, 2)),
                _ if starts("/*") => Some((block("/*", "*/", false), 2)),
                _ if starts("'") => Some((State::Doubled('\''), 1)),
                _ if starts("\"") => Some((State::Doubled('"'), 1)),
                _ => None,
            };
        }
        Dialect::Shell => {
            return match () {
                _ if starts("#")
                    && (previous.is_none() || previous.is_some_and(|ch| ch.is_whitespace() || ";|&(".contains(ch))) =>
                {
                    Some((State::LineComment, 1))
                }
                _ if starts("$'") => Some((quoted('\'', Some('\\'), true), 2)),
                _ if starts("'") => Some((closer("'", false), 1)),
                _ if starts("\"") => Some((quoted('"', Some('\\'), true), 1)),
                _ => None,
            };
        }
        Dialect::PowerShell => {
            return match () {
                _ if starts("<#") => Some((block("<#", "#>", false), 2)),
                _ if starts("#") => Some((State::LineComment, 1)),
                _ if starts("@\"\n") => Some((closer("\n\"@", false), 2)),
                _ if starts("@'\n") => Some((closer("\n'@", false), 2)),
                _ if starts("\"") => Some((quoted('"', Some('`'), true), 1)),
                _ if starts("'") => Some((State::Doubled('\''), 1)),
                _ => None,
            };
        }
        Dialect::GdScript => {
            return match () {
                _ if starts("#") => Some((State::LineComment, 1)),
                _ if starts("\"\"\"") => Some((closer("\"\"\"", true), 3)),
                _ if starts("'''") => Some((closer("'''", true), 3)),
                _ if starts("\"") => Some((quoted('"', Some('\\'), false), 1)),
                _ if starts("'") => Some((quoted('\'', Some('\\'), false), 1)),
                _ => None,
            };
        }
        _ => {}
    }
    let nested = matches!(
        dialect,
        Dialect::Rust | Dialect::Kotlin | Dialect::Swift | Dialect::Dart
    );
    if starts("/*") {
        return Some((block("/*", "*/", nested), 2));
    }
    if starts("//") && dialect != Dialect::Css {
        return Some((State::LineComment, 2));
    }
    match dialect {
        Dialect::Rust => {
            let prefix = if fresh {
                rest.strip_prefix("br")
                    .or_else(|| rest.strip_prefix("cr"))
                    .or_else(|| rest.strip_prefix('r'))
            } else {
                None
            };
            if let Some(after) = prefix {
                let hashes = after.len() - after.trim_start_matches('#').len();
                if after[hashes..].starts_with('"') {
                    let used = rest.len() - after.len() + hashes + 1;
                    return Some((closer(format!("\"{}", "#".repeat(hashes)), false), used));
                }
            }
            if fresh && (starts("b\"") || starts("c\"")) {
                return Some((quoted('"', Some('\\'), true), 2));
            }
            if starts("\"") {
                return Some((quoted('"', Some('\\'), true), 1));
            }
            let literal = rest.strip_prefix('b').filter(|_| fresh).unwrap_or(rest);
            if let Some(found) = CHAR_LITERAL.find(literal).ok().flatten() {
                return Some((
                    State::Code {
                        interpolation: false,
                        braces: 0,
                    },
                    rest.len() - literal.len() + found.end(),
                ));
            }
            None
        }
        Dialect::Kotlin | Dialect::Java => {
            if starts("\"\"\"") {
                return Some((closer("\"\"\"", dialect == Dialect::Java), 3));
            }
            if starts("\"") {
                return Some((quoted('"', Some('\\'), false), 1));
            }
            if dialect == Dialect::Kotlin && starts("`") {
                return Some((quoted('`', None, false), 1));
            }
            CHAR_LITERAL.find(rest).ok().flatten().map(|found| {
                (
                    State::Code {
                        interpolation: false,
                        braces: 0,
                    },
                    found.end(),
                )
            })
        }
        Dialect::CSharp => {
            for prefix in ["$@\"", "@$\"", "@\""] {
                if starts(prefix) {
                    return Some((State::Doubled('"'), prefix.len()));
                }
            }
            let dollars = rest.len() - rest.trim_start_matches('$').len();
            let after = &rest[dollars..];
            let quotes = after.len() - after.trim_start_matches('"').len();
            if quotes >= 3 {
                return Some((closer("\"".repeat(quotes), false), dollars + quotes));
            }
            if quotes > 0 {
                return Some((quoted('"', Some('\\'), false), dollars + 1));
            }
            CHAR_LITERAL.find(rest).ok().flatten().map(|found| {
                (
                    State::Code {
                        interpolation: false,
                        braces: 0,
                    },
                    found.end(),
                )
            })
        }
        Dialect::Go => {
            if starts("`") {
                return Some((closer("`", false), 1));
            }
            if starts("\"") {
                return Some((quoted('"', Some('\\'), false), 1));
            }
            CHAR_LITERAL.find(rest).ok().flatten().map(|found| {
                (
                    State::Code {
                        interpolation: false,
                        braces: 0,
                    },
                    found.end(),
                )
            })
        }
        Dialect::Dart => {
            let raw = fresh && rest.starts_with('r');
            let body = if raw { &rest[1..] } else { rest };
            let lead = usize::from(raw);
            for triple in ["'''", "\"\"\""] {
                if body.starts_with(triple) {
                    return Some((closer(triple, !raw), lead + 3));
                }
            }
            for quote in ['\'', '"'] {
                if body.starts_with(quote) {
                    return Some((quoted(quote, (!raw).then_some('\\'), false), lead + 1));
                }
            }
            None
        }
        Dialect::Swift => {
            let hashes = rest.len() - rest.trim_start_matches('#').len();
            let after = &rest[hashes..];
            let tail = "#".repeat(hashes);
            if after.starts_with("\"\"\"") {
                return Some((closer(format!("\"\"\"{tail}"), hashes == 0), hashes + 3));
            }
            if after.starts_with('"') {
                return Some(if hashes == 0 {
                    (quoted('"', Some('\\'), false), 1)
                } else {
                    (closer(format!("\"{tail}"), false), hashes + 1)
                });
            }
            None
        }
        Dialect::C | Dialect::Cpp => {
            if dialect == Dialect::Cpp && fresh {
                let body = ["u8R\"", "LR\"", "uR\"", "UR\"", "R\""]
                    .iter()
                    .find_map(|prefix| rest.strip_prefix(prefix));
                if let Some(body) = body
                    && let Some(open) = body.find('(').filter(|open| *open <= 16)
                {
                    let used = rest.len() - body.len() + open + 1;
                    return Some((closer(format!("){}\"", &body[..open]), false), used));
                }
            }
            if starts("\"") {
                return Some((quoted('"', Some('\\'), false), 1));
            }
            C_CHAR.find(rest).ok().flatten().map(|found| {
                (
                    State::Code {
                        interpolation: false,
                        braces: 0,
                    },
                    found.end(),
                )
            })
        }
        Dialect::Js => match () {
            _ if starts("/") && regex_allowed(before) => regex_length(rest).map(|length| {
                (
                    State::Code {
                        interpolation: false,
                        braces: 0,
                    },
                    length,
                )
            }),
            _ if starts("`") => Some((State::Template, 1)),
            _ if starts("\"") => Some((quoted('"', Some('\\'), false), 1)),
            _ if starts("'") => Some((quoted('\'', Some('\\'), false), 1)),
            _ => None,
        },
        Dialect::Css | Dialect::Scss => match () {
            _ if starts("\"") => Some((quoted('"', Some('\\'), false), 1)),
            _ if starts("'") => Some((quoted('\'', Some('\\'), false), 1)),
            _ => None,
        },
        _ => None,
    }
}

fn line_end(text: &str, start: usize) -> usize {
    text[start..].find('\n').map_or(text.len(), |offset| start + offset)
}

fn lex(text: &str, dialect: Dialect, starts: &[usize], mask: &mut [bool], base: usize) {
    let mut stack = vec![State::Code {
        interpolation: false,
        braces: 0,
    }];
    let mut pending: Vec<(String, bool)> = Vec::new();
    let mut line = starts.partition_point(|start| *start < base);
    let mut index = 0;
    let mut previous: Option<char> = None;
    while index < text.len() {
        while line < starts.len() && starts[line] <= base + index {
            if starts[line] == base + index {
                mask[line] = stack.last().is_some_and(State::literal);
            }
            line += 1;
        }
        let rest = &text[index..];
        let ch = rest.chars().next().unwrap_or_default();
        let top = stack.last().cloned().unwrap_or(State::Code {
            interpolation: false,
            braces: 0,
        });
        let mut step = ch.len_utf8();
        match top {
            State::Code { interpolation, braces } => {
                if dialect == Dialect::Shell && ch == '\n' && !pending.is_empty() {
                    let (delimiter, strip_tabs) = pending.remove(0);
                    stack.push(State::Heredoc { delimiter, strip_tabs });
                } else if dialect == Dialect::Shell
                    && rest.starts_with("<<")
                    && !rest.starts_with("<<<")
                    && let Some(found) = HEREDOC.captures(rest).ok().flatten()
                {
                    let strip = found.get(1).is_some_and(|dash| !dash.as_str().is_empty());
                    pending.push((found.get(3).map_or("", |word| word.as_str()).to_string(), strip));
                    step = found.get(0).map_or(2, |whole| whole.end());
                } else if interpolation && ch == '{' {
                    stack.pop();
                    stack.push(State::Code {
                        interpolation,
                        braces: braces + 1,
                    });
                } else if interpolation && ch == '}' {
                    stack.pop();
                    if braces > 0 {
                        stack.push(State::Code {
                            interpolation,
                            braces: braces - 1,
                        });
                    }
                } else if let Some((state, used)) = opening(dialect, rest, previous, &text[..index]) {
                    if !matches!(state, State::Code { .. }) {
                        stack.push(state);
                    }
                    step = used;
                }
            }
            State::Quoted {
                quote,
                escape,
                multiline,
            } => {
                if Some(ch) == escape {
                    step += rest[step..].chars().next().map_or(0, char::len_utf8);
                } else if ch == quote || (ch == '\n' && !multiline) {
                    stack.pop();
                }
            }
            State::Doubled(quote) => {
                if ch == quote && rest[1..].starts_with(quote) {
                    step = 2;
                } else if ch == quote {
                    stack.pop();
                }
            }
            State::Closer { closer, escape } => {
                if escape && ch == '\\' {
                    step += rest[step..].chars().next().map_or(0, char::len_utf8);
                } else if rest.starts_with(&closer) {
                    stack.pop();
                    step = closer.len();
                }
            }
            State::Template => {
                if ch == '\\' {
                    step += rest[step..].chars().next().map_or(0, char::len_utf8);
                } else if ch == '`' {
                    stack.pop();
                } else if rest.starts_with("${") {
                    stack.push(State::Code {
                        interpolation: true,
                        braces: 0,
                    });
                    step = 2;
                }
            }
            State::Block {
                opener,
                closer,
                nested,
                depth,
            } => {
                if nested && rest.starts_with(opener) {
                    stack.pop();
                    stack.push(State::Block {
                        opener,
                        closer,
                        nested,
                        depth: depth + 1,
                    });
                    step = opener.len();
                } else if rest.starts_with(closer) {
                    stack.pop();
                    if depth > 1 {
                        stack.push(State::Block {
                            opener,
                            closer,
                            nested,
                            depth: depth - 1,
                        });
                    }
                    step = closer.len();
                }
            }
            State::LineComment => {
                if ch == '\n' {
                    stack.pop();
                    continue;
                }
            }
            State::Heredoc { delimiter, strip_tabs } => {
                let end = line_end(text, index);
                let content = if strip_tabs {
                    text[index..end].trim_start_matches('\t')
                } else {
                    &text[index..end]
                };
                if content == delimiter {
                    stack.pop();
                }
                step = end - index;
            }
        }
        previous = text[..index + step.min(text.len() - index)].chars().next_back();
        index += step.max(1).min(text.len() - index);
    }
    while line < starts.len() && starts[line] < base + text.len() {
        if starts[line] >= base + index {
            mask[line] = stack.last().is_some_and(State::literal);
        }
        line += 1;
    }
}

pub fn literal_lines(text: &str, lines: &[&str], suffix: &str) -> Vec<bool> {
    let starts: Vec<usize> = lines
        .iter()
        .map(|line| line.as_ptr() as usize - text.as_ptr() as usize)
        .collect();
    let mut mask = vec![false; lines.len()];
    if let Some(found) = dialect(suffix) {
        lex(text, found, &starts, &mut mask, 0);
        return mask;
    }
    if [".html", ".svelte", ".vue"].contains(&suffix.to_lowercase().as_str()) {
        for found in SCRIPT.captures_iter(text).filter_map(Result::ok) {
            if let Some(body) = found.get(1) {
                lex(body.as_str(), Dialect::Js, &starts, &mut mask, body.start());
            }
        }
        for found in STYLE.captures_iter(text).filter_map(Result::ok) {
            let scss = found.get(1).is_some_and(|attributes| {
                let lowered = attributes.as_str().to_lowercase();
                lowered.contains("scss") || lowered.contains("less")
            });
            if let Some(body) = found.get(2) {
                lex(
                    body.as_str(),
                    if scss { Dialect::Scss } else { Dialect::Css },
                    &starts,
                    &mut mask,
                    body.start(),
                );
            }
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(text: &str, suffix: &str) -> Vec<usize> {
        let lines = compat::splitlines(text);
        literal_lines(text, &lines, suffix)
            .iter()
            .enumerate()
            .filter(|(_, inside)| **inside)
            .map(|(index, _)| index + 1)
            .collect()
    }

    #[test]
    fn marks_the_lines_a_string_literal_carries() {
        let rust = "const A: &str = \"one \\\n/* two */\";\nconst B: &str = r#\"\n// three\n\"#;\nlet c = 'x'; let d: &'a str = \"\";\n// real\n";
        assert_eq!(literal(rust, ".rs"), [2, 4, 5]);
        let js = "const a = `\n// one\n${b + `\n// two`}\n`;\nconst c = 'it\\'s'; // don't\n// real\n";
        assert_eq!(literal(js, ".ts"), [2, 3, 4, 5]);
        let kotlin = "val a = \"\"\"\n// one\n\"\"\"\nval b = 'c' /* /* nested */ */\n// real\n";
        assert_eq!(literal(kotlin, ".kt"), [2, 3]);
        let sql = "SELECT 'a\n-- one\nb'' c';\n-- real\nCREATE FUNCTION f() AS $$\n-- inside the body\n$$;\n";
        assert_eq!(literal(sql, ".sql"), [2, 3]);
        let shell = "echo \"$#\" # real\ncat <<-EOF\n# one\n\tEOF\necho 'a\n# two'\n# real\n";
        assert_eq!(literal(shell, ".sh"), [3, 4, 6]);
        let go = "var a = `\n// one\n`\n// real\n";
        assert_eq!(literal(go, ".go"), [2, 3]);
        let regex = "a = s.replace(/`([^`]+)`/g, `<code>$1</code>`);\n// real\nb = x / y / z; c = `\n// one\n`;\n";
        assert_eq!(literal(regex, ".js"), [4, 5]);
        let markup = "<p>don't</p>\n<script>\nconst a = `\n// one\n`;\n// real\n</script>\n<!-- real -->\n";
        assert_eq!(literal(markup, ".svelte"), [4, 5]);
    }
}
