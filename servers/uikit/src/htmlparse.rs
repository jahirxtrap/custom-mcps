use std::collections::HashMap;
use std::sync::LazyLock;

use crate::re::{Captures, Regex, pattern};

static TAGFIND: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\A([a-zA-Z][^\t\n\r\f />\x00]*)(?:[\s\x{1c}-\x{1f}]|/(?!>))*"));
static ATTRFIND: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r#"\A(?s:.)((?<=['"\s\x{1c}-\x{1f}/])[^\s\x{1c}-\x{1f}/>][^\s\x{1c}-\x{1f}/=>]*)"#,
        r#"([\s\x{1c}-\x{1f}]*=+[\s\x{1c}-\x{1f}]*('[^']*'|"[^"]*"|(?!['"])[^>\s\x{1c}-\x{1f}]*))?"#,
        r"(?:[\s\x{1c}-\x{1f}]|/(?!>))*",
    ))
});
static LOCATE_END: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"\A<[a-zA-Z][^\t\n\r\f />\x00]*(?:[\s\x{1c}-\x{1f}/]*",
        r#"(?:(?<=['"\s\x{1c}-\x{1f}/])[^\s\x{1c}-\x{1f}/>][^\s\x{1c}-\x{1f}/=>]*"#,
        r#"(?:[\s\x{1c}-\x{1f}]*=+[\s\x{1c}-\x{1f}]*(?:'[^']*'|"[^"]*"|(?!['"])[^>\s\x{1c}-\x{1f}]*)"#,
        r"[\s\x{1c}-\x{1f}]*)?(?:[\s\x{1c}-\x{1f}]|/(?!>))*)*)?[\s\x{1c}-\x{1f}]*",
    ))
});
static ENDTAGFIND: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\A</[\s\x{1c}-\x{1f}]*([a-zA-Z][-.a-zA-Z0-9:_]*)[\s\x{1c}-\x{1f}]*>"));
static CHARREF: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A&#(?:[0-9]+|[xX][0-9a-fA-F]+)[^0-9a-fA-F]"));
static ENTITYREF: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A&([a-zA-Z][-.a-zA-Z0-9]*)[^a-zA-Z0-9]"));
static INCOMPLETE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A&[a-zA-Z#]"));
static STARTTAGOPEN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A<[a-zA-Z]"));
static COMMENTCLOSE: LazyLock<Regex> = LazyLock::new(|| pattern(r"--[\s\x{1c}-\x{1f}]*>"));
static DECLNAME: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A[a-zA-Z][-_.a-zA-Z0-9]*[\s\x{1c}-\x{1f}]*"));
static MARKED_CLOSE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\][\s\x{1c}-\x{1f}]*\][\s\x{1c}-\x{1f}]*>"));
static MS_MARKED_CLOSE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\][\s\x{1c}-\x{1f}]*>"));
static CDATA_SCRIPT: LazyLock<Regex> = LazyLock::new(|| cdata_close("script"));
static CDATA_STYLE: LazyLock<Regex> = LazyLock::new(|| cdata_close("style"));
static CHARREF_ANY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\f <&#;]{1,32};?)"));
static ENTITIES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    entities::ENTITIES
        .iter()
        .map(|entity| (&entity.entity[1..], entity.characters))
        .collect()
});
const STANDARD_SECTIONS: [&str; 5] = ["temp", "cdata", "ignore", "include", "rcdata"];
const OFFICE_SECTIONS: [&str; 3] = ["if", "else", "endif"];
const CP1252: [(u32, char); 34] = [
    (0x00, '\u{fffd}'),
    (0x0d, '\r'),
    (0x80, '\u{20ac}'),
    (0x81, '\u{81}'),
    (0x82, '\u{201a}'),
    (0x83, '\u{192}'),
    (0x84, '\u{201e}'),
    (0x85, '\u{2026}'),
    (0x86, '\u{2020}'),
    (0x87, '\u{2021}'),
    (0x88, '\u{2c6}'),
    (0x89, '\u{2030}'),
    (0x8a, '\u{160}'),
    (0x8b, '\u{2039}'),
    (0x8c, '\u{152}'),
    (0x8d, '\u{8d}'),
    (0x8e, '\u{17d}'),
    (0x8f, '\u{8f}'),
    (0x90, '\u{90}'),
    (0x91, '\u{2018}'),
    (0x92, '\u{2019}'),
    (0x93, '\u{201c}'),
    (0x94, '\u{201d}'),
    (0x95, '\u{2022}'),
    (0x96, '\u{2013}'),
    (0x97, '\u{2014}'),
    (0x98, '\u{2dc}'),
    (0x99, '\u{2122}'),
    (0x9a, '\u{161}'),
    (0x9b, '\u{203a}'),
    (0x9c, '\u{153}'),
    (0x9d, '\u{9d}'),
    (0x9e, '\u{17e}'),
    (0x9f, '\u{178}'),
];

fn cdata_close(element: &str) -> Regex {
    pattern(&format!(
        r"(?i)</[\s\x{{1c}}-\x{{1f}}]*{element}[\s\x{{1c}}-\x{{1f}}]*>"
    ))
}

fn invalid_codepoint(number: u32) -> bool {
    matches!(number, 0x1..=0x8 | 0xb | 0xe..=0x1f | 0x7f..=0x9f | 0xfdd0..=0xfdef) || number & 0xfffe == 0xfffe
}

fn numeric_reference(digits: &str, radix: u32) -> String {
    let number = u32::from_str_radix(digits, radix)
        .ok()
        .filter(|value| *value <= 0x10ffff);
    let Some(number) = number else { return "\u{fffd}".into() };
    if let Some((_, replacement)) = CP1252.iter().find(|(code, _)| *code == number) {
        return replacement.to_string();
    }
    if (0xd800..=0xdfff).contains(&number) {
        return "\u{fffd}".into();
    }
    if invalid_codepoint(number) {
        return String::new();
    }
    char::from_u32(number).map(String::from).unwrap_or_default()
}

fn reference(body: &str) -> String {
    if let Some(number) = body.strip_prefix('#') {
        let digits = number.trim_end_matches(';');
        return match digits.strip_prefix(['x', 'X']) {
            Some(hex) => numeric_reference(hex, 16),
            None => numeric_reference(digits, 10),
        };
    }
    if let Some(found) = ENTITIES.get(body) {
        return found.to_string();
    }
    let chars: Vec<char> = body.chars().collect();
    for length in (2..chars.len()).rev() {
        let head: String = chars[..length].iter().collect();
        if let Some(found) = ENTITIES.get(head.as_str()) {
            return format!("{found}{}", chars[length..].iter().collect::<String>());
        }
    }
    format!("&{body}")
}

pub fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    CHARREF_ANY
        .replace_all(text, |found: &Captures| {
            reference(found.get(1).map_or("", |m| m.as_str()))
        })
        .into_owned()
}

pub struct Tag {
    pub name: String,
    pub pairs: Vec<(String, Option<String>)>,
    pub start: usize,
    pub end: usize,
    pub raw: String,
    pub svg_root: Option<usize>,
    pub inner: Option<(usize, usize)>,
    pub close: Option<usize>,
}

impl Tag {
    pub fn has(&self, key: &str) -> bool {
        self.pairs.iter().any(|(name, _)| name == key)
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.pairs
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .and_then(|(_, value)| value.as_deref())
    }
}

pub struct Scan {
    pub tags: Vec<Tag>,
    pub lines: Vec<usize>,
    pub body_open: Option<usize>,
    pub body_close: Option<usize>,
}

impl Scan {
    pub fn line(&self, index: usize) -> usize {
        self.lines.partition_point(|start| *start <= index)
    }
}

struct Parser<'a> {
    text: &'a str,
    offset: usize,
    cdata: Option<&'static str>,
    starttag: String,
    scan: Scan,
    pending: HashMap<String, usize>,
    svg: Vec<usize>,
}

fn at<'t>(regex: &Regex, text: &'t str, position: usize) -> Option<Captures<'t>> {
    regex.captures(text.get(position..)?).ok().flatten()
}

fn search(regex: &Regex, text: &str, position: usize) -> Option<(usize, usize)> {
    let found = regex.find(text.get(position..)?).ok().flatten()?;
    Some((position + found.start(), position + found.end()))
}

fn find(text: &str, needle: char, position: usize) -> isize {
    text.get(position..)
        .and_then(|rest| rest.find(needle))
        .map_or(-1, |index| (position + index) as isize)
}

fn end_of(found: &Captures, index: usize) -> usize {
    found.get(index).map_or(0, |matched| matched.end())
}

fn prior(text: &str, position: usize) -> usize {
    text[..position]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn reference_end(text: &str, end: usize) -> usize {
    if text[..end].ends_with(';') {
        end
    } else {
        prior(text, end)
    }
}

impl<'a> Parser<'a> {
    fn raw(&self) -> &'a str {
        &self.text[self.offset..]
    }

    fn start_tag(&mut self, name: String, pairs: Vec<(String, Option<String>)>, void: bool, start: usize) {
        let raw = self.starttag.clone();
        let index = self.scan.tags.len();
        let end = start + raw.len();
        self.scan.tags.push(Tag {
            svg_root: self.svg.first().copied(),
            name: name.clone(),
            pairs,
            start,
            end,
            raw,
            inner: None,
            close: None,
        });
        if (name == "script" || name == "style") && !void {
            self.pending.insert(name.clone(), index);
        }
        if name == "svg" && !void {
            self.svg.push(start);
        }
        if name == "body" && self.scan.body_open.is_none() {
            self.scan.body_open = Some(end);
        }
    }

    fn end_tag(&mut self, name: &str, start: usize) {
        if let Some(index) = self.pending.remove(name) {
            let tag = &mut self.scan.tags[index];
            tag.inner = Some((tag.end, start));
            let close = find(self.text, '>', start) + 1;
            tag.close = Some(if close > 0 { close as usize } else { self.text.len() });
        } else if name == "svg" && !self.svg.is_empty() {
            self.svg.pop();
        } else if name == "body" {
            self.scan.body_close = Some(start);
        }
    }

    fn goahead(&mut self, end: bool) -> Result<(), String> {
        let raw = self.raw();
        let n = raw.len();
        let mut i = 0;
        while i < n {
            let next = match self.cdata {
                Some(element) => {
                    let close = if element == "script" {
                        &*CDATA_SCRIPT
                    } else {
                        &*CDATA_STYLE
                    };
                    search(close, raw, i).map(|(start, _)| start)
                }
                None => raw[i..].find(['&', '<']).map(|index| i + index),
            };
            let j = match next {
                Some(j) => j,
                None if self.cdata.is_some() => break,
                None => n,
            };
            i = j;
            if i == n {
                break;
            }
            let rest = &raw[i..];
            if rest.starts_with('<') {
                let mut k = if at(&STARTTAGOPEN, raw, i).is_some() {
                    self.parse_starttag(i)
                } else if rest.starts_with("</") {
                    self.parse_endtag(i)
                } else if rest.starts_with("<!--") {
                    self.parse_comment(i)
                } else if rest.starts_with("<?") {
                    let close = find(raw, '>', i + 2);
                    if close < 0 { -1 } else { close + 1 }
                } else if rest.starts_with("<!") {
                    self.parse_html_declaration(i)?
                } else if i + 1 < n {
                    (i + 1) as isize
                } else {
                    break;
                };
                if k < 0 {
                    if !end {
                        break;
                    }
                    k = find(raw, '>', i + 1);
                    if k < 0 {
                        k = find(raw, '<', i + 1);
                        if k < 0 {
                            k = (i + 1) as isize;
                        }
                    } else {
                        k += 1;
                    }
                }
                i = k as usize;
            } else if rest.starts_with("&#") {
                if let Some(found) = at(&CHARREF, raw, i) {
                    i = reference_end(raw, i + end_of(&found, 0));
                    continue;
                }
                if rest.contains(';') {
                    i += 2;
                }
                break;
            } else if rest.starts_with('&') {
                if let Some(found) = at(&ENTITYREF, raw, i) {
                    i = reference_end(raw, i + end_of(&found, 0));
                    continue;
                }
                if let Some(found) = at(&INCOMPLETE, raw, i) {
                    if end && end_of(&found, 0) == rest.len() {
                        i += 1;
                    }
                    break;
                } else if i + 1 < n {
                    i += 1;
                } else {
                    break;
                }
            }
        }
        if end && i < n && self.cdata.is_none() {
            i = n;
        }
        self.offset += i;
        Ok(())
    }

    fn parse_starttag(&mut self, i: usize) -> isize {
        self.starttag.clear();
        let endpos = self.check_for_whole_start_tag(i);
        if endpos < 0 {
            return endpos;
        }
        let raw = self.raw();
        let endpos = endpos as usize;
        self.starttag = raw[i..endpos].to_string();
        let Some(name) = at(&TAGFIND, raw, i + 1) else {
            return endpos as isize;
        };
        let mut k = i + 1 + end_of(&name, 0);
        let tag = name.get(1).map_or("", |m| m.as_str()).to_lowercase();
        let mut pairs = Vec::new();
        while k < endpos {
            let before = prior(raw, k);
            let Some(found) = at(&ATTRFIND, raw, before) else { break };
            let attribute = found.get(1).map_or("", |m| m.as_str());
            let rest = found.get(2).map_or("", |m| m.as_str());
            let mut value = found.get(3).map(|m| m.as_str().to_string());
            if rest.is_empty() {
                value = None;
            } else if let Some(text) = value.as_mut() {
                let quoted = |quote: char| text.starts_with(quote) && text.ends_with(quote);
                if quoted('\'') || quoted('"') {
                    let inner: Vec<char> = text.chars().collect();
                    *text = inner[1..inner.len().saturating_sub(1).max(1)].iter().collect();
                }
            }
            if let Some(text) = value.as_mut().filter(|text| !text.is_empty()) {
                *text = unescape(text);
            }
            pairs.push((attribute.to_lowercase(), value));
            k = before + end_of(&found, 0);
        }
        let closing = compat::py_strip(&raw[k.min(endpos)..endpos]);
        if closing != ">" && closing != "/>" {
            return endpos as isize;
        }
        let start = self.offset + i;
        if closing.ends_with("/>") {
            self.start_tag(tag, pairs, true, start);
        } else {
            self.start_tag(tag.clone(), pairs, false, start);
            self.cdata = match tag.as_str() {
                "script" => Some("script"),
                "style" => Some("style"),
                _ => self.cdata,
            };
        }
        endpos as isize
    }

    fn check_for_whole_start_tag(&self, i: usize) -> isize {
        let raw = self.raw();
        let Some(found) = at(&LOCATE_END, raw, i) else {
            return (i + 1) as isize;
        };
        let j = i + end_of(&found, 0);
        match raw[j..].chars().next() {
            Some('>') => (j + 1) as isize,
            Some('/') if raw[j..].starts_with("/>") => (j + 2) as isize,
            Some('/') | None => -1,
            Some(next) if next.is_ascii_alphabetic() || next == '=' => -1,
            _ if j > i => j as isize,
            _ => (i + 1) as isize,
        }
    }

    fn parse_endtag(&mut self, i: usize) -> isize {
        let raw = self.raw();
        let gtpos = find(raw, '>', i + 1);
        if gtpos < 0 {
            return -1;
        }
        let gtpos = gtpos + 1;
        let Some(found) = at(&ENDTAGFIND, raw, i) else {
            if self.cdata.is_some() {
                return gtpos;
            }
            let Some(name) = at(&TAGFIND, raw, i + 2) else {
                return if raw[i..].starts_with("</>") {
                    (i + 3) as isize
                } else {
                    self.parse_bogus_comment(i)
                };
            };
            let tag = name.get(1).map_or("", |m| m.as_str()).to_lowercase();
            let close = find(raw, '>', i + 2 + end_of(&name, 0));
            self.end_tag(&tag, self.offset + i);
            return close + 1;
        };
        let element = found.get(1).map_or("", |m| m.as_str()).to_lowercase();
        if self.cdata.is_some_and(|current| current != element) {
            return gtpos;
        }
        self.end_tag(&element, self.offset + i);
        self.cdata = None;
        gtpos
    }

    fn parse_comment(&self, i: usize) -> isize {
        search(&COMMENTCLOSE, self.raw(), i + 4).map_or(-1, |(_, end)| end as isize)
    }

    fn parse_bogus_comment(&self, i: usize) -> isize {
        let position = find(self.raw(), '>', i + 2);
        if position < 0 { -1 } else { position + 1 }
    }

    fn parse_html_declaration(&self, i: usize) -> Result<isize, String> {
        let raw = self.raw();
        let rest = &raw[i..];
        if rest.starts_with("<!--") {
            return Ok(self.parse_comment(i));
        }
        if rest.starts_with("<![") {
            return self.parse_marked_section(i);
        }
        if rest.chars().take(9).collect::<String>().to_lowercase() == "<!doctype" {
            let gtpos = find(raw, '>', i + 9);
            return Ok(if gtpos < 0 { -1 } else { gtpos + 1 });
        }
        Ok(self.parse_bogus_comment(i))
    }

    fn parse_marked_section(&self, i: usize) -> Result<isize, String> {
        let raw = self.raw();
        let start = i + 3;
        if start == raw.len() {
            return Ok(-1);
        }
        let Some(found) = at(&DECLNAME, raw, start) else {
            return Err(format!(
                "expected name token at {:?}",
                raw[i..].chars().take(20).collect::<String>()
            ));
        };
        let span = end_of(&found, 0);
        if start + span == raw.len() {
            return Ok(-1);
        }
        let name = compat::py_strip(found.get(0).map_or("", |m| m.as_str())).to_lowercase();
        let close = if STANDARD_SECTIONS.contains(&name.as_str()) {
            &*MARKED_CLOSE
        } else if OFFICE_SECTIONS.contains(&name.as_str()) {
            &*MS_MARKED_CLOSE
        } else {
            return Err(format!(
                "unknown status keyword {:?} in marked section",
                &raw[start..start + span]
            ));
        };
        Ok(search(close, raw, start).map_or(-1, |(_, end)| end as isize))
    }
}

pub fn scan(text: &str) -> Result<Scan, String> {
    let lines = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let mut parser = Parser {
        text,
        offset: 0,
        cdata: None,
        starttag: String::new(),
        scan: Scan {
            tags: Vec::new(),
            lines,
            body_open: None,
            body_close: None,
        },
        pending: HashMap::new(),
        svg: Vec::new(),
    };
    parser.goahead(false)?;
    parser.goahead(true)?;
    Ok(parser.scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescapes_like_html_unescape() {
        let text = "&amp;&lt;&notit;&copy&#128;&#0;&#x110000;&#xD800;&#1;&amp";
        assert_eq!(unescape(text), "&<\u{ac}it;\u{a9}\u{20ac}\u{fffd}\u{fffd}\u{fffd}&");
    }

    #[test]
    fn scans_tags_with_their_source_positions() {
        let text = "<p a=1 b='&amp;' c>x</p>\n<script>if (a < b) { '</div>'; }</script><STYLE>a{}</style><br/>";
        let found = scan(text).expect("parses");
        let names: Vec<&str> = found.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, ["p", "script", "style", "br"]);
        let p = &found.tags[0];
        assert_eq!(p.attr("b"), Some("&"));
        assert!(p.has("c") && p.attr("c").is_none());
        assert_eq!((p.start, p.end, p.raw.as_str()), (0, 19, "<p a=1 b='&amp;' c>"));
        let script = &found.tags[1];
        assert_eq!(
            script.inner.map(|(start, end)| &text[start..end]),
            Some("if (a < b) { '</div>'; }")
        );
        assert_eq!(found.line(script.start), 2);
    }

    #[test]
    fn keeps_the_quirks_of_the_python_parser() {
        let stray = scan("<p>&#xyz; b</p><img src=a.png><p>&#; c</p><img src=b.png>").expect("parses");
        let names: Vec<&str> = stray.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, ["p", "img", "p"]);
        assert!(scan("<![foo[ x ]]>").is_err());
        let open = scan("<img src=a><!-- open <img src=b>").expect("parses");
        assert_eq!(open.tags.len(), 1);
    }
}
