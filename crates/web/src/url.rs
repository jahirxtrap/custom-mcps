const USES_RELATIVE: &[&str] = &[
    "", "ftp", "http", "gopher", "nntp", "imap", "wais", "file", "https", "shttp", "mms", "prospero", "rtsp", "rtspu",
    "sftp", "svn", "svn+ssh", "ws", "wss",
];
const USES_NETLOC: &[&str] = &[
    "",
    "ftp",
    "http",
    "gopher",
    "nntp",
    "telnet",
    "imap",
    "wais",
    "file",
    "mms",
    "https",
    "shttp",
    "snews",
    "prospero",
    "rtsp",
    "rtspu",
    "rsync",
    "svn",
    "svn+ssh",
    "sftp",
    "nfs",
    "git",
    "git+ssh",
    "ws",
    "wss",
    "itms-services",
];
const USES_PARAMS: &[&str] = &[
    "", "ftp", "hdl", "prospero", "http", "imap", "https", "shttp", "rtsp", "rtspu", "sip", "sips", "mms", "sftp",
    "tel",
];

#[derive(Clone, Default)]
pub struct Split {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

fn is_scheme_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.')
}

fn split_netloc(url: &str) -> (String, String) {
    let delim = ['/', '?', '#']
        .iter()
        .filter_map(|ch| url[2..].find(*ch).map(|index| index + 2))
        .min();
    let delim = delim.unwrap_or(url.len());
    (url[2..delim].to_string(), url[delim..].to_string())
}

fn check_bracketed(host: &str) -> Result<(), String> {
    if let Some(future) = host.strip_prefix('v') {
        let valid = future.split_once('.').is_some_and(|(version, rest)| {
            !version.is_empty()
                && version.chars().all(|ch| ch.is_ascii_hexdigit())
                && !rest.is_empty()
                && !rest.contains('\n')
        });
        return if valid {
            Ok(())
        } else {
            Err("IPvFuture address is invalid".into())
        };
    }
    let (address, zone) = host
        .split_once('%')
        .map_or((host, None), |(address, zone)| (address, Some(zone)));
    if zone.is_some_and(|zone| zone.is_empty() || zone.contains('%')) {
        return Err(format!("'{host}' does not appear to be an IPv4 or IPv6 address"));
    }
    if address.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok(());
    }
    if zone.is_none() && address.parse::<std::net::Ipv4Addr>().is_ok() {
        return Err("An IPv4 address cannot be in brackets".into());
    }
    Err(format!("'{host}' does not appear to be an IPv4 or IPv6 address"))
}

pub fn urlsplit(url: &str, default_scheme: &str) -> Result<Split, String> {
    let url: String = url
        .trim_start_matches(|ch: char| ch <= ' ')
        .replace(['\t', '\r', '\n'], "");
    let mut split = Split {
        scheme: default_scheme.to_string(),
        ..Split::default()
    };
    let mut rest = url.as_str();
    if let Some(colon) = rest.find(':')
        && colon > 0
        && rest.starts_with(|ch: char| ch.is_ascii_alphabetic())
        && rest[..colon].chars().all(is_scheme_char)
    {
        split.scheme = rest[..colon].to_lowercase();
        rest = &rest[colon + 1..];
    }
    let mut rest = rest.to_string();
    if rest.starts_with("//") {
        let (netloc, after) = split_netloc(&rest);
        if netloc.contains('[') != netloc.contains(']') {
            return Err("Invalid IPv6 URL".into());
        }
        if let Some((_, rest)) = netloc.split_once('[') {
            check_bracketed(rest.split_once(']').map_or(rest, |(host, _)| host))?;
        }
        split.netloc = netloc;
        rest = after;
    }
    if let Some((before, fragment)) = rest.split_once('#') {
        split.fragment = fragment.to_string();
        rest = before.to_string();
    }
    if let Some((before, query)) = rest.split_once('?') {
        split.query = query.to_string();
        rest = before.to_string();
    }
    split.path = rest;
    Ok(split)
}

impl Split {
    fn userinfo(&self) -> Option<&str> {
        self.netloc.rsplit_once('@').map(|(info, _)| info)
    }

    pub fn has_credentials(&self) -> bool {
        self.userinfo().is_some_and(|info| {
            let (user, password) = info
                .split_once(':')
                .map_or((info, None), |(user, pass)| (user, Some(pass)));
            !user.is_empty() || password.is_some_and(|pass| !pass.is_empty())
        })
    }

    pub fn hostname(&self) -> String {
        let info = self
            .netloc
            .rsplit_once('@')
            .map_or(self.netloc.as_str(), |(_, host)| host);
        let host = match info.split_once('[') {
            Some((_, bracketed)) => bracketed.split_once(']').map_or(bracketed, |(host, _)| host),
            None => info.split_once(':').map_or(info, |(host, _)| host),
        };
        match host.split_once('%') {
            Some((name, zone)) => format!("{}%{zone}", name.to_lowercase()),
            None => host.to_lowercase(),
        }
    }

    pub fn port(&self) -> Result<Option<u16>, String> {
        let info = self
            .netloc
            .rsplit_once('@')
            .map_or(self.netloc.as_str(), |(_, host)| host);
        let port = match info.split_once('[') {
            Some((_, bracketed)) => bracketed
                .split_once(']')
                .and_then(|(_, after)| after.split_once(':'))
                .map_or("", |(_, port)| port),
            None => info.split_once(':').map_or("", |(_, port)| port),
        };
        if port.is_empty() {
            return Ok(None);
        }
        if !port.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(format!("Port could not be cast to integer value as '{port}'"));
        }
        port.parse::<u16>()
            .map(Some)
            .map_err(|_| "Port out of range 0-65535".to_string())
    }
}

fn split_params(path: &str) -> (String, String) {
    let index = if path.contains('/') {
        let after = path.rfind('/').unwrap_or(0);
        match path[after..].find(';') {
            Some(index) => after + index,
            None => return (path.to_string(), String::new()),
        }
    } else {
        match path.find(';') {
            Some(index) => index,
            None => return (path.to_string(), String::new()),
        }
    };
    (path[..index].to_string(), path[index + 1..].to_string())
}

struct Parsed {
    split: Split,
    params: String,
}

fn urlparse(url: &str, scheme: &str) -> Result<Parsed, String> {
    let mut split = urlsplit(url, scheme)?;
    let mut params = String::new();
    if USES_PARAMS.contains(&split.scheme.as_str()) && split.path.contains(';') {
        (split.path, params) = split_params(&split.path);
    }
    Ok(Parsed { split, params })
}

fn urlunsplit(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut url = path.to_string();
    if !netloc.is_empty() || (!scheme.is_empty() && USES_NETLOC.contains(&scheme) && !url.starts_with("//")) {
        if !url.is_empty() && !url.starts_with('/') {
            url.insert(0, '/');
        }
        url = format!("//{netloc}{url}");
    }
    if !scheme.is_empty() {
        url = format!("{scheme}:{url}");
    }
    if !query.is_empty() {
        url = format!("{url}?{query}");
    }
    if !fragment.is_empty() {
        url = format!("{url}#{fragment}");
    }
    url
}

pub fn unsplit(split: &Split) -> String {
    urlunsplit(&split.scheme, &split.netloc, &split.path, &split.query, &split.fragment)
}

fn urlunparse(scheme: &str, netloc: &str, path: &str, params: &str, query: &str, fragment: &str) -> String {
    let path = if params.is_empty() {
        path.to_string()
    } else {
        format!("{path};{params}")
    };
    urlunsplit(scheme, netloc, &path, query, fragment)
}

pub fn urljoin(base: &str, url: &str) -> Result<String, String> {
    if base.is_empty() {
        return Ok(url.to_string());
    }
    if url.is_empty() {
        return Ok(base.to_string());
    }
    let parsed_base = urlparse(base, "")?;
    let base_split = &parsed_base.split;
    let parsed = urlparse(url, &base_split.scheme)?;
    let Parsed { split, mut params } = parsed;
    let scheme = split.scheme.clone();
    let mut netloc = split.netloc.clone();
    let mut path = split.path.clone();
    let mut query = split.query.clone();
    if scheme != base_split.scheme || !USES_RELATIVE.contains(&scheme.as_str()) {
        return Ok(url.to_string());
    }
    if USES_NETLOC.contains(&scheme.as_str()) {
        if !netloc.is_empty() {
            return Ok(urlunparse(&scheme, &netloc, &path, &params, &query, &split.fragment));
        }
        netloc = base_split.netloc.clone();
    }
    if path.is_empty() && params.is_empty() {
        path = base_split.path.clone();
        params = parsed_base.params.clone();
        if query.is_empty() {
            query = base_split.query.clone();
        }
        return Ok(urlunparse(&scheme, &netloc, &path, &params, &query, &split.fragment));
    }
    let mut base_parts: Vec<&str> = base_split.path.split('/').collect();
    if base_parts.last() != Some(&"") {
        base_parts.pop();
    }
    let segments: Vec<&str> = if path.starts_with('/') {
        path.split('/').collect()
    } else {
        let mut joined: Vec<&str> = base_parts;
        joined.extend(path.split('/'));
        let last = joined.len().saturating_sub(1);
        joined
            .iter()
            .enumerate()
            .filter(|(index, segment)| *index == 0 || *index >= last || !segment.is_empty())
            .map(|(_, segment)| *segment)
            .collect()
    };
    let mut resolved: Vec<&str> = Vec::new();
    for segment in &segments {
        match *segment {
            ".." => {
                resolved.pop();
            }
            "." => {}
            other => resolved.push(other),
        }
    }
    if segments.last().is_some_and(|last| *last == "." || *last == "..") {
        resolved.push("");
    }
    let joined = resolved.join("/");
    let joined = if joined.is_empty() { "/".to_string() } else { joined };
    Ok(urlunparse(&scheme, &netloc, &joined, &params, &query, &split.fragment))
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}

fn unquote_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(index + 1).and_then(|b| hex(*b)),
                bytes.get(index + 2).and_then(|b| hex(*b)),
            )
        {
            out.push(high * 16 + low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

pub fn unquote(text: &str) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    let mut out = String::new();
    let mut run = String::new();
    for ch in text.chars() {
        if ch.is_ascii() {
            run.push(ch);
            continue;
        }
        out.push_str(&String::from_utf8_lossy(&unquote_bytes(&run)));
        run.clear();
        out.push(ch);
    }
    out.push_str(&String::from_utf8_lossy(&unquote_bytes(&run)));
    out
}

pub fn quote(text: &str, safe: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        let ch = *byte as char;
        if byte.is_ascii_alphanumeric() || "_.-~".contains(ch) || (byte.is_ascii() && safe.contains(ch)) {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn quote_plus(text: &str) -> String {
    quote(text, " ").replace(' ', "+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_like_urllib() {
        let base = "https://a.com/b/c/d;p?q";
        let cases = [
            ("g", "https://a.com/b/c/g"),
            ("g/", "https://a.com/b/c/g/"),
            ("/g", "https://a.com/g"),
            ("//g", "https://g"),
            ("?y", "https://a.com/b/c/d;p?y"),
            ("#s", "https://a.com/b/c/d;p?q#s"),
            ("..", "https://a.com/b/"),
            ("../..", "https://a.com/"),
            ("../../../g", "https://a.com/g"),
            (".", "https://a.com/b/c/"),
            ("g;x", "https://a.com/b/c/g;x"),
            ("", base),
        ];
        for (reference, expected) in cases {
            assert_eq!(urljoin(base, reference).as_deref(), Ok(expected), "{reference}");
        }
    }

    #[test]
    fn splits_quotes_and_unquotes_like_urllib() {
        let split = urlsplit(" HTTPS://User:pw@Example.COM:8080/a?b#c", "").expect("valid");
        assert_eq!((split.scheme.as_str(), split.path.as_str()), ("https", "/a"));
        assert_eq!(split.hostname(), "example.com");
        assert!(split.has_credentials());
        assert!(urlsplit("http://[::1", "").is_err() && urlsplit("http://[1.2.3.4]/", "").is_err());
        assert_eq!(unquote("a%20b%E2%82%ACc%FF%zz"), "a b\u{20ac}c\u{fffd}%zz");
        assert_eq!(quote("a b/\u{e9}?%41", ":/?#[]@!$&'()*+,;=%~"), "a%20b/%C3%A9?%41");
    }
}
