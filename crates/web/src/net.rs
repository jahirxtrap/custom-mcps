use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::sync::LazyLock;
use std::time::Duration;

use ureq::config::Config;
use ureq::http::{Response, StatusCode, Uri};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, Body};

use crate::url::{quote, unsplit, urljoin, urlsplit};

pub const USER_AGENT: &str = "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const SAFE: &str = ":/?#[]@!$&'()*+,;=%~";
const PUNCTUATION: &str = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";
const MAX_REDIRECTIONS: usize = 10;
const MAX_REPEATS: usize = 4;
const REDIRECTS: [u16; 5] = [301, 302, 303, 307, 308];
const PRIVATE_V4: &[(Ipv4Addr, u8)] = &[
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 0, 0, 0), 29),
    (Ipv4Addr::new(192, 0, 0, 170), 31),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::new(240, 0, 0, 0), 4),
    (Ipv4Addr::new(255, 255, 255, 255), 32),
];
const EMBEDS_V4: &[(Ipv6Addr, u8)] = &[
    (Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0, 0), 96),
    (Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0), 96),
    (Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0), 96),
];
const PRIVATE_V6: &[(Ipv6Addr, u8)] = &[
    (Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1), 128),
    (Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0), 128),
    (Ipv6Addr::new(0x64, 0xff9b, 1, 0, 0, 0, 0, 0), 48),
    (Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0), 64),
    (Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
    (Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0), 20),
    (Ipv6Addr::new(0xfec0, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8),
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 23),
    (Ipv6Addr::new(0x2001, 2, 0, 0, 0, 0, 0, 0), 48),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 0x10, 0, 0, 0, 0, 0, 0), 28),
    (Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
    (Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),
];

static VETTED: LazyLock<Agent> = LazyLock::new(|| {
    let config = Config::builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .user_agent(USER_AGENT)
        .build();
    Agent::with_parts(config, DefaultConnector::default(), Vetted::default())
});

fn within_v4(address: Ipv4Addr, (network, bits): (Ipv4Addr, u8)) -> bool {
    let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
    u32::from(address) & mask == u32::from(network) & mask
}

fn within_v6(address: Ipv6Addr, (network, bits): (Ipv6Addr, u8)) -> bool {
    let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
    u128::from(address) & mask == u128::from(network) & mask
}

fn global_v4(address: Ipv4Addr) -> bool {
    !PRIVATE_V4.iter().any(|network| within_v4(address, *network))
}

pub fn is_global(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => global_v4(v4),
        IpAddr::V6(v6) => {
            if PRIVATE_V6.iter().any(|network| within_v6(v6, *network)) {
                return false;
            }
            let embedded = EMBEDS_V4.iter().any(|network| within_v6(v6, *network));
            !embedded || global_v4(Ipv4Addr::from(u128::from(v6) as u32))
        }
    }
}

fn public(host: &str) -> bool {
    match (host, 0).to_socket_addrs() {
        Ok(addresses) => addresses.map(|address| address.ip()).all(is_global),
        Err(_) => true,
    }
}

fn valid_host(host: &str) -> bool {
    let named = host
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-');
    let numeric = host.chars().all(|ch| ch.is_ascii_hexdigit() || ch == ':' || ch == '.');
    !host.is_empty() && (named || numeric)
}

pub fn blocked(url: &str) -> Result<Option<&'static str>, String> {
    let parsed = urlsplit(url, "")?;
    if parsed.scheme != "http" && parsed.scheme != "https" {
        return Ok(Some("not an http(s) URL"));
    }
    if parsed.has_credentials() {
        return Ok(Some("carries credentials"));
    }
    let host = parsed.hostname();
    if !valid_host(&host) {
        return Ok(Some("no valid host"));
    }
    Ok((!public(&host)).then_some("not a public host"))
}

#[derive(Debug, Default)]
struct Vetted {
    inner: DefaultResolver,
}

impl Resolver for Vetted {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = self
            .inner
            .resolve(uri, config, timeout)
            .map_err(|_| ureq::Error::Io(std::io::Error::other("dns")))?;
        if addresses.is_empty() {
            return Err(ureq::Error::Io(std::io::Error::other("dns")));
        }
        if !addresses.iter().all(|address| is_global(address.ip())) {
            return Err(ureq::Error::Io(std::io::Error::other("not a public host")));
        }
        Ok(addresses)
    }
}

pub fn reason(error: &ureq::Error) -> String {
    let text = error.to_string();
    let kind = match error {
        ureq::Error::Io(io) => Some(io.kind()),
        _ => None,
    };
    if matches!(error, ureq::Error::Timeout(_)) || kind == Some(ErrorKind::TimedOut) || text.contains("timed out") {
        return "timeout".into();
    }
    if matches!(error, ureq::Error::HostNotFound) {
        return "dns".into();
    }
    if kind == Some(ErrorKind::ConnectionRefused) {
        return "connection refused".into();
    }
    if let ureq::Error::Io(io) = error {
        return compat::clip(&io.to_string(), 80);
    }
    compat::clip(&text, 80)
}

pub fn status_error(code: u16) -> String {
    let phrase = StatusCode::from_u16(code)
        .ok()
        .and_then(|status| status.canonical_reason())
        .unwrap_or_default();
    format!("HTTP Error {code}: {phrase}")
}

pub fn http_error(error: &ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(code) => status_error(*code),
        other => other.to_string(),
    }
}

fn latin1_quote(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || "_.-~".contains(ch) || PUNCTUATION.contains(ch) {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", ch as u32 & 0xff));
        }
    }
    out
}

enum Redirect {
    To(String),
    Refused,
    Elsewhere(String),
}

fn redirect_target(current: &str, location: &str) -> Result<Redirect, String> {
    let mut parsed = urlsplit(location, "")?;
    if !["http", "https", "ftp", ""].contains(&parsed.scheme.as_str()) {
        return Ok(Redirect::Elsewhere(location.to_string()));
    }
    if parsed.path.is_empty() && !parsed.netloc.is_empty() {
        parsed.path = "/".into();
    }
    let joined = urljoin(current, &latin1_quote(&unsplit(&parsed)))?;
    let refused = blocked(&joined).ok().flatten().is_some();
    Ok(if refused {
        Redirect::Refused
    } else {
        Redirect::To(joined)
    })
}

fn header(response: &Response<Body>, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .map(|value| value.as_bytes().iter().map(|byte| *byte as char).collect())
}

pub struct Opened {
    pub url: String,
    pub content_type: String,
    pub response: Response<Body>,
}

pub enum Failure {
    Status {
        code: u16,
        url: String,
        content_type: String,
    },
    Reason(String),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Failure::Status { code, .. } => format!("HTTP {code}"),
            Failure::Reason(reason) => reason.clone(),
        }
    }
}

pub fn open(url: &str, timeout: Duration, accept: &str) -> Result<Opened, Failure> {
    open_as(USER_AGENT, url, timeout, accept)
}

pub fn open_as(agent: &str, url: &str, timeout: Duration, accept: &str) -> Result<Opened, Failure> {
    let mut current = quote(url, SAFE);
    let mut visited: HashMap<String, usize> = HashMap::new();
    loop {
        let response = VETTED
            .get(&current)
            .header("Accept", accept)
            .header("User-Agent", agent)
            .config()
            .timeout_connect(Some(timeout))
            .timeout_per_read(Some(timeout))
            .timeout_per_write(Some(timeout))
            .build()
            .call()
            .map_err(|error| Failure::Reason(reason(&error)))?;
        let code = response.status().as_u16();
        let content_type = header(&response, "content-type").unwrap_or_default();
        let status = |url: &str| Failure::Status {
            code,
            url: url.to_string(),
            content_type: content_type.clone(),
        };
        if REDIRECTS.contains(&code) {
            let Some(location) = header(&response, "location").or_else(|| header(&response, "uri")) else {
                return Err(status(&current));
            };
            let next = match redirect_target(&current, &location)
                .map_err(|error| Failure::Reason(compat::clip(&error, 80)))?
            {
                Redirect::To(next) => next,
                Redirect::Refused => return Err(status(&current)),
                Redirect::Elsewhere(target) => return Err(status(&target)),
            };
            if visited.get(&next).copied().unwrap_or(0) >= MAX_REPEATS || visited.len() >= MAX_REDIRECTIONS {
                return Err(status(&current));
            }
            *visited.entry(next.clone()).or_insert(0) += 1;
            current = next;
            continue;
        }
        if !(200..300).contains(&code) {
            return Err(status(&current));
        }
        return Ok(Opened {
            url: current,
            content_type,
            response,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_unicast_addresses_pass() {
        for private in [
            "10.0.0.5",
            "127.0.0.1",
            "100.64.1.1",
            "192.168.1.1",
            "169.254.0.1",
            "224.0.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "ff02::1",
            "::ffff:100.64.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
            "::a00:1",
            "2002:808:808::1",
            "3fff::1",
        ] {
            assert!(!is_global(private.parse().expect("address")), "{private}");
        }
        for public in [
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
        ] {
            assert!(is_global(public.parse().expect("address")), "{public}");
        }
    }

    #[test]
    fn blocks_schemes_credentials_and_private_hosts() {
        assert_eq!(blocked("http://127.0.0.1/x"), Ok(Some("not a public host")));
        assert_eq!(blocked("https://user:pw@example.org/"), Ok(Some("carries credentials")));
        assert_eq!(blocked("ftp://example.org/"), Ok(Some("not an http(s) URL")));
        assert_eq!(blocked("https://exa mple.org/"), Ok(Some("no valid host")));
        let refused = open("http://10.0.0.1/a.css", Duration::from_secs(5), "*/*")
            .err()
            .map(|failure| failure.text());
        assert_eq!(refused.as_deref(), Some("not a public host"));
    }

    #[test]
    fn refuses_a_redirect_to_a_private_host_or_one_with_credentials() {
        for location in ["http://127.0.0.1/admin", "https://user:pw@host.example/"] {
            assert!(matches!(
                redirect_target("https://host.example/", location),
                Ok(Redirect::Refused)
            ));
        }
        assert!(
            matches!(redirect_target("https://host.example/", "/next"), Ok(Redirect::To(next)) if next == "https://host.example/next")
        );
        assert!(matches!(
            redirect_target("https://host.example/", "mailto:x@y.z"),
            Ok(Redirect::Elsewhere(_))
        ));
    }
}
