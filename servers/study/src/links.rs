use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use fancy_regex::Regex;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use web::net::{Failure, Opened, blocked, open, reason};
use web::url::{quote_plus, unquote, unsplit, urlsplit};

use crate::re::{captures, pattern};

const TRAILING: &str = ".,;:!?)]}*>»";
const TEXT_EXT: &[&str] = &[".bib", ".md", ".txt", ".py", ".json", ".html", ".tex", ".rst"];
const SKIP_DIRS: &[&str] = &[".git", "node_modules", "__pycache__", ".venv", "venv", "build", "dist"];
const SECRET_WORDS: &[&str] = &[
    "token",
    "key",
    "sig",
    "auth",
    "pass",
    "pwd",
    "secret",
    "credential",
    "jwt",
    "session",
    "x-amz-",
];
const SECRET_NAMES: &[&str] = &["code", "sid"];
const DOI_HOSTS: &[&str] = &["doi.org", "dx.doi.org", "www.doi.org"];
const ARCHIVE_HOSTS: &[&str] = &["web.archive.org", "archive.org", "wayback.archive.org"];
const THROTTLED: u64 = 429;
const HANDLE: &str = "https://doi.org/api/handles/";
const HANDLE_FOUND: f64 = 1.0;
const TIMEOUT: Duration = Duration::from_secs(12);
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(25);
const WORKERS: usize = 8;
const LIMIT: usize = 150;
const WHERE: usize = 5;
const CDX: &str = "https://web.archive.org/cdx/search/cdx";
const ATTEMPTS: usize = 2;
const NOTE: &str = "Only a 2xx passes. A doi.org link is checked at the DOI registry, not at the publisher, so a \
registered DOI passes even where the publisher refuses robots. For the rest, a 403 or a timeout \
from here may still open for the reader, so the status is reported, not judged; a 404 or 410 is \
gone. throttled holds the 429s: the host is rate-limiting this machine, not answering about the \
page, so run them again later. archive is the latest copy the Internet Archive holds, the URL to \
cite when the original stays dead; archive null means no copy exists and the reference needs \
another source. One host is opened one URL at a time, and after a timeout its remaining URLs are \
not opened. Not opened at all: non-http(s) URLs, URLs carrying credentials and non-public hosts, \
including a redirect to one; a URL with a credential-like parameter is opened but never sent to \
the archive. Up to 150 URLs per call; the rest come back in skipped.";

static URL: LazyLock<Regex> = LazyLock::new(|| pattern(r#"https?://[^\s\x1c-\x1f<>"'`]+"#));
static DOI: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r#"(?i)\bdoi[\s\x1c-\x1f]*[=:][\s\x1c-\x1f]*\{?[\s\x1c-\x1f]*(10\.\d{4,9}/[^\s\x1c-\x1f}"']+)"#)
});

fn clean(raw: &str) -> String {
    let mut url = raw.to_string();
    while let Some(last) = url.chars().last()
        && TRAILING.contains(last)
    {
        if last == ')' && url.matches('(').count() >= url.matches(')').count() {
            break;
        }
        url.pop();
    }
    url
}

fn extract_urls(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for hit in URL.find_iter(text).filter_map(Result::ok) {
        let url = clean(hit.as_str());
        if !url.is_empty() && !found.contains(&url) {
            found.push(url);
        }
    }
    for groups in captures(&DOI, text) {
        let url = format!("https://doi.org/{}", clean(&groups[1]));
        if !found.contains(&url) {
            found.push(url);
        }
    }
    found
}

fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(listing) = fs::read_dir(folder) else { return };
    for entry in listing.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            walk(&path, found);
        } else if path.is_file() && TEXT_EXT.contains(&compat::suffix(&name).to_lowercase().as_str()) {
            found.push(path);
        }
    }
}

fn files(base: &Path) -> Vec<PathBuf> {
    if base.is_file() {
        return vec![base.to_path_buf()];
    }
    let mut found = Vec::new();
    walk(base, &mut found);
    found.sort_by_cached_key(|path| {
        path.strip_prefix(base)
            .unwrap_or(path)
            .components()
            .map(|part| compat::order_key(&part.as_os_str().to_string_lossy()))
            .collect::<Vec<_>>()
    });
    found
}

fn bare(url: &str) -> String {
    urlsplit(url, "").map_or_else(
        |_| url.to_string(),
        |mut split| {
            split.fragment.clear();
            unsplit(&split)
        },
    )
}

fn host(url: &str) -> String {
    urlsplit(url, "")
        .map(|split| split.hostname().to_lowercase())
        .unwrap_or_default()
}

fn secret(url: &str) -> bool {
    let query = urlsplit(url, "")
        .map(|split| split.query)
        .unwrap_or_default()
        .replace(';', "&");
    query.split('&').filter(|part| !part.is_empty()).any(|part| {
        let name = part.split_once('=').map_or(part, |(name, _)| name).replace('+', " ");
        let name = unquote(&name).to_lowercase();
        SECRET_NAMES.contains(&name.as_str()) || SECRET_WORDS.iter().any(|word| name.contains(word))
    })
}

fn shown(url: &str) -> Result<String, String> {
    let mut parsed = urlsplit(url, "")?;
    if !parsed.has_credentials() {
        return Ok(url.to_string());
    }
    let host = parsed.hostname();
    parsed.netloc = match parsed.port()? {
        Some(port) if port != 0 => format!("{host}:{port}"),
        _ => host,
    };
    Ok(unsplit(&parsed))
}

fn doi_of(url: &str) -> Option<String> {
    let parsed = urlsplit(url, "").ok()?;
    let path = parsed.path.trim_matches('/');
    (DOI_HOSTS.contains(&parsed.netloc.to_lowercase().as_str()) && !path.is_empty()).then(|| path.to_string())
}

fn retry<T>(mut fetch: impl FnMut() -> Result<T, Failure>) -> Result<T, Failure> {
    let mut attempt = 1;
    loop {
        match fetch() {
            Err(Failure::Reason(reason)) if attempt < ATTEMPTS && reason != "timeout" => attempt += 1,
            outcome => return outcome,
        }
    }
}

struct Page {
    status: u16,
    url: String,
    content_type: String,
}

trait Net: Sync {
    fn page(&self, url: &str, timeout: Duration) -> Result<Page, Failure>;
    fn json(&self, url: &str, timeout: Duration, accept: &str, empty: &str) -> Result<Value, Failure>;
}

struct Live;

impl Net for Live {
    fn page(&self, url: &str, timeout: Duration) -> Result<Page, Failure> {
        let opened = open(url, timeout, "*/*")?;
        Ok(Page {
            status: opened.response.status().as_u16(),
            url: opened.url,
            content_type: opened.content_type,
        })
    }

    fn json(&self, url: &str, timeout: Duration, accept: &str, empty: &str) -> Result<Value, Failure> {
        read_json(open(url, timeout, accept)?, empty)
    }
}

fn read_json(mut opened: Opened, empty: &str) -> Result<Value, Failure> {
    let body = opened
        .response
        .body_mut()
        .read_to_vec()
        .map_err(|error| Failure::Reason(reason(&error)))?;
    let text = String::from_utf8_lossy(&body);
    let text = if text.is_empty() { empty } else { &text };
    serde_json::from_str(text).map_err(|error| Failure::Reason(compat::clip(&error.to_string(), 80)))
}

fn handle(net: &dyn Net, doi: &str) -> Value {
    let fetch = || {
        let data = net.json(&format!("{HANDLE}{doi}"), TIMEOUT, "application/json", "{}")?;
        if data.get("responseCode").and_then(Value::as_f64) != Some(HANDLE_FOUND) {
            return Ok(json!({"status": 404, "type": "doi", "error": "DOI not registered"}));
        }
        let target = data
            .get("values")
            .and_then(Value::as_array)
            .and_then(|values| values.iter().find(|item| item.get("type") == Some(&json!("URL"))))
            .map_or(Value::Null, |item| item["data"]["value"].clone());
        Ok(json!({"status": 200, "type": "doi", "final": target}))
    };
    match retry(fetch) {
        Ok(found) => found,
        Err(Failure::Status { code, .. }) => json!({"status": code, "type": "doi", "error": "DOI not registered"}),
        Err(Failure::Reason(reason)) => json!({"status": null, "type": "doi", "error": reason}),
    }
}

fn media(content_type: &str) -> &str {
    content_type.split(';').next().unwrap_or_default()
}

fn status(net: &dyn Net, url: &str) -> Result<Value, String> {
    if let Some(doi) = doi_of(url) {
        return Ok(handle(net, &doi));
    }
    Ok(match retry(|| net.page(url, TIMEOUT)) {
        Ok(page) => json!({
            "status": page.status,
            "type": media(&page.content_type),
            "final": shown(&page.url)?,
        }),
        Err(Failure::Status {
            code,
            url,
            content_type,
        }) => {
            json!({"status": code, "type": media(&content_type), "final": shown(&url)?})
        }
        Err(Failure::Reason(reason)) => json!({"status": null, "error": reason}),
    })
}

fn check_host(net: &dyn Net, urls: &[String]) -> Result<Vec<Value>, String> {
    let mut results = Vec::new();
    let mut unreachable = false;
    for url in urls {
        if unreachable {
            results.push(json!({"status": null, "error": "timeout"}));
            continue;
        }
        let result = status(net, url)?;
        unreachable = result.get("error") == Some(&json!("timeout"));
        results.push(result);
    }
    Ok(results)
}

fn check_hosts(net: &dyn Net, groups: &[Vec<String>]) -> Result<Vec<Vec<Value>>, String> {
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, Result<Vec<Value>, String>)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS.min(groups.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(group) = groups.get(index) else { break mine };
                        mine.push((index, check_host(net, group)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("link worker"))
            .collect()
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, outcome)| outcome).collect()
}

fn cdx(net: &dyn Net, url: &str) -> Result<Vec<Value>, Failure> {
    let query = [
        ("url", url),
        ("output", "json"),
        ("fl", "timestamp,statuscode"),
        ("filter", "statuscode:200"),
        ("limit", "-1"),
    ]
    .iter()
    .map(|(name, value)| format!("{}={}", quote_plus(name), quote_plus(value)))
    .collect::<Vec<_>>()
    .join("&");
    let rows = net.json(&format!("{CDX}?{query}"), ARCHIVE_TIMEOUT, "*/*", "[]")?;
    Ok(match rows {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    })
}

fn capture(net: &dyn Net, url: &str) -> Value {
    if ARCHIVE_HOSTS.contains(&host(url).as_str()) {
        return json!({"archive": null, "archive_error": "already an archive URL"});
    }
    if secret(url) {
        return json!({"archive": null, "archive_error": "not sent to the archive: a credential-like parameter in the URL"});
    }
    let rows = match retry(|| cdx(net, url)) {
        Ok(rows) => rows,
        Err(failure) => return json!({"archive": null, "archive_error": failure.text()}),
    };
    let Some(last) = rows.last().filter(|_| rows.len() >= 2) else {
        return json!({"archive": null});
    };
    let timestamp = compat::py_str(last.get(0).unwrap_or(&Value::Null));
    let digits: Vec<char> = timestamp.chars().collect();
    let part =
        |from: usize, to: usize| -> String { digits[from.min(digits.len())..to.min(digits.len())].iter().collect() };
    json!({
        "archive": format!("https://web.archive.org/web/{timestamp}/{url}"),
        "captured": format!("{}-{}-{}", part(0, 4), part(4, 6), part(6, 8)),
    })
}

fn code(result: &Value) -> Option<u64> {
    result.get("status").and_then(Value::as_u64)
}

pub fn check_links(text: &str, path: &str) -> Result<Value, String> {
    check_with(&Live, text, path)
}

fn check_with(net: &dyn Net, text: &str, path: &str) -> Result<Value, String> {
    let mut places: IndexMap<String, Vec<String>> = IndexMap::new();
    let mut note = |label: &str, content: &str| {
        for (number, line) in compat::splitlines(content).into_iter().enumerate() {
            for url in extract_urls(line) {
                let seen = places.entry(url).or_default();
                if seen.len() < WHERE {
                    seen.push(format!("{label}:{}", number + 1));
                }
            }
        }
    };
    if !text.is_empty() {
        note("text", text);
    }
    if !path.is_empty() {
        let base = Path::new(path);
        for file in files(base) {
            let label = if base.is_dir() {
                compat::relative_native(&file, base)
            } else {
                compat::file_name(&file)
            };
            note(&label, &compat::read_text(&file)?);
        }
    }
    let mut skipped = Vec::new();
    let mut urls: Vec<String> = Vec::new();
    for url in places.keys() {
        let refused = if urls.len() >= LIMIT {
            Some("over the limit of 150 URLs per call")
        } else {
            blocked(url)?
        };
        match refused {
            Some(refused) => skipped.push(json!({"url": shown(url)?, "reason": refused})),
            None => urls.push(url.clone()),
        }
    }
    let mut hosts: IndexMap<String, Vec<String>> = IndexMap::new();
    for url in &urls {
        hosts.entry(host(url)).or_default().push(url.clone());
    }
    let groups: Vec<Vec<String>> = hosts
        .values()
        .map(|group| group.iter().map(|url| bare(url)).collect())
        .collect();
    let outcomes = check_hosts(net, &groups)?;
    let results: HashMap<&str, Value> = hosts
        .values()
        .zip(outcomes)
        .flat_map(|(group, batch)| group.iter().map(String::as_str).zip(batch))
        .collect();
    let (mut failing, mut throttled, mut redirected) = (Vec::new(), Vec::new(), Vec::new());
    for url in &urls {
        let result = &results[url.as_str()];
        if code(result).is_some_and(|status| (200..300).contains(&status)) {
            let target = result.get("final").filter(|target| compat::truthy(target));
            if result.get("type") != Some(&json!("doi"))
                && let Some(target) = target
                && *target != json!(bare(url))
            {
                redirected.push(json!({"url": url, "to": target}));
            }
            continue;
        }
        let mut entry = Map::new();
        entry.insert("url".into(), json!(url));
        entry.insert("where".into(), json!(places[url]));
        if let Some(detail) = result.as_object() {
            entry.extend(
                detail
                    .iter()
                    .filter(|(key, _)| *key != "final")
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
        }
        if code(result) == Some(THROTTLED) {
            throttled.push(Value::Object(entry));
            continue;
        }
        if let Value::Object(found) = capture(net, &bare(url)) {
            entry.extend(found);
        }
        failing.push(Value::Object(entry));
    }
    Ok(json!({
        "checked": urls.len(),
        "ok": urls.len() - failing.len() - throttled.len(),
        "failing": failing,
        "throttled": throttled,
        "redirected": redirected,
        "skipped": skipped,
        "note": NOTE,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct Fake {
        page: fn(&str, usize) -> Result<Page, Failure>,
        json: fn(&str) -> Result<Value, Failure>,
        opened: Mutex<Vec<String>>,
        asked: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(page: fn(&str, usize) -> Result<Page, Failure>, json: fn(&str) -> Result<Value, Failure>) -> Self {
            Self {
                page,
                json,
                opened: Mutex::default(),
                asked: Mutex::default(),
            }
        }

        fn opened(&self) -> Vec<String> {
            self.opened.lock().expect("opened").clone()
        }

        fn archived(&self) -> Vec<String> {
            self.asked
                .lock()
                .expect("asked")
                .iter()
                .filter_map(|url| url.strip_prefix(&format!("{CDX}?url=")))
                .map(|query| unquote(&query.split('&').next().unwrap_or_default().replace('+', " ")))
                .collect()
        }
    }

    impl Net for Fake {
        fn page(&self, url: &str, _: Duration) -> Result<Page, Failure> {
            let count = {
                let mut opened = self.opened.lock().expect("opened");
                opened.push(url.to_string());
                opened.iter().filter(|seen| *seen == url).count()
            };
            (self.page)(url, count)
        }

        fn json(&self, url: &str, _: Duration, _: &str, _: &str) -> Result<Value, Failure> {
            self.asked.lock().expect("asked").push(url.to_string());
            (self.json)(url)
        }
    }

    fn answer(status: u16, url: &str) -> Result<Page, Failure> {
        let content_type = "text/html; charset=utf-8".to_string();
        if (200..300).contains(&status) {
            return Ok(Page {
                status,
                url: url.to_string(),
                content_type,
            });
        }
        Err(Failure::Status {
            code: status,
            url: url.to_string(),
            content_type,
        })
    }

    fn reason(text: &str) -> Result<Page, Failure> {
        Err(Failure::Reason(text.to_string()))
    }

    fn no_copy(_: &str) -> Result<Value, Failure> {
        Ok(json!([]))
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("study-links-{name}-{}", &compat::uuid_hex()[..8]));
        fs::create_dir_all(&folder).expect("scratch folder");
        folder
    }

    #[test]
    fn extracts_urls_and_dois_like_the_python_version() {
        let text =
            "See (https://a.org/x_(y)) and https://b.org/p?q=1. doi = {10.1000/abc.def}, again https://a.org/x_(y)";
        assert_eq!(
            extract_urls(text),
            [
                "https://a.org/x_(y)",
                "https://b.org/p?q=1",
                "https://doi.org/10.1000/abc.def"
            ]
        );
        let text = "A (https://x.example/a). B https://x.example/b, C https://x.example/Foo_(bar); doi: 10.1234/z.9.";
        assert_eq!(
            extract_urls(text),
            [
                "https://x.example/a",
                "https://x.example/b",
                "https://x.example/Foo_(bar)",
                "https://doi.org/10.1234/z.9"
            ]
        );
    }

    #[test]
    fn reports_dead_urls_with_their_archive_and_where_they_appear() {
        let folder = scratch("archive");
        fs::write(
            folder.join("references.bib"),
            "@misc{a,\n  url = {https://example.org/alive.pdf}\n}\n@article{b,\n  doi = {10.1234/abc.5}\n}\n\
            @misc{c,\n  url = {https://gone.example/file.pdf}\n}\n",
        )
        .expect("bib");
        fs::write(
            folder.join("notes.md"),
            "See (https://gone.example/file.pdf). Also https://en.wikipedia.org/wiki/Foo_(bar).\nhttps://moved.example/old\n",
        )
        .expect("notes");
        let net = Fake::new(
            |url, _| match url {
                "https://example.org/alive.pdf" => answer(200, "https://example.org/alive-v2.pdf"),
                "https://gone.example/file.pdf" => answer(403, url),
                "https://moved.example/old" => reason("timeout"),
                _ => answer(200, url),
            },
            |url| {
                if url.starts_with(HANDLE) {
                    return Ok(
                        json!({"responseCode": 1, "values": [{"type": "URL", "data": {"value": "https://publisher.example/abc5"}}]}),
                    );
                }
                if url.contains("gone.example") {
                    return Ok(json!([["timestamp", "statuscode"], ["20251124235719", "200"]]));
                }
                Ok(json!([]))
            },
        );
        let report = check_with(&net, "", &folder.to_string_lossy()).expect("report");
        fs::remove_dir_all(&folder).ok();
        assert_eq!((report["checked"].as_u64(), report["ok"].as_u64()), (Some(5), Some(3)));
        assert_eq!(report["skipped"], json!([]));
        assert_eq!(
            report["failing"],
            json!([
                {"url": "https://gone.example/file.pdf", "where": ["notes.md:1", "references.bib:8"], "status": 403,
                 "type": "text/html", "archive": "https://web.archive.org/web/20251124235719/https://gone.example/file.pdf",
                 "captured": "2025-11-24"},
                {"url": "https://moved.example/old", "where": ["notes.md:2"], "status": null, "error": "timeout", "archive": null},
            ])
        );
        assert_eq!(
            report["redirected"],
            json!([{"url": "https://example.org/alive.pdf", "to": "https://example.org/alive-v2.pdf"}])
        );
    }

    #[test]
    fn asks_the_doi_registry_not_the_publisher() {
        let net = Fake::new(
            |_, _| panic!("the publisher must not be opened"),
            |_| Ok(json!({"responseCode": 1, "values": [{"type": "URL", "data": {"value": "https://pub.example/x"}}]})),
        );
        let report = check_with(&net, "https://doi.org/10.5555/abc.1 and doi = {10.5555/abc.1}", "").expect("report");
        assert_eq!((report["checked"].as_u64(), report["ok"].as_u64()), (Some(1), Some(1)));
        assert_eq!(report["redirected"], json!([]));
        assert_eq!(*net.asked.lock().expect("asked"), [format!("{HANDLE}10.5555/abc.1")]);
    }

    #[test]
    fn retries_a_refused_connection_once_but_not_a_timeout() {
        let net = Fake::new(
            |url, count| match (url, count) {
                ("https://refused.example/", 1) => reason("connection refused"),
                ("https://refused.example/", _) => answer(200, url),
                _ => reason("timeout"),
            },
            |_| Err(Failure::Reason("timeout".into())),
        );
        let report = check_with(&net, "https://refused.example/ https://slow.example/", "").expect("report");
        assert_eq!(report["ok"].as_u64(), Some(1));
        let opened = net.opened();
        assert_eq!(
            opened.iter().filter(|url| *url == "https://refused.example/").count(),
            2
        );
        assert_eq!(opened.iter().filter(|url| *url == "https://slow.example/").count(), 1);
        let slow = &report["failing"][0];
        assert_eq!(
            (slow["url"].as_str(), slow["error"].as_str()),
            (Some("https://slow.example/"), Some("timeout"))
        );
        assert_eq!(
            (slow["archive"].clone(), slow["archive_error"].as_str()),
            (Value::Null, Some("timeout"))
        );
    }

    #[test]
    fn never_opens_private_hosts_or_credentials_and_keeps_secrets_from_the_archive() {
        let net = Fake::new(|url, _| answer(404, url), no_copy);
        let text = "http://localhost:8080/x https://user:pw@host.example/y https://host.example/f?token=abc https://host.example/g";
        let report = check_with(&net, text, "").expect("report");
        assert_eq!(
            net.opened(),
            ["https://host.example/f?token=abc", "https://host.example/g"]
        );
        let reasons: Vec<&str> = report["skipped"]
            .as_array()
            .expect("skipped")
            .iter()
            .filter_map(|item| item["reason"].as_str())
            .collect();
        assert_eq!(reasons, ["not a public host", "carries credentials"]);
        assert_eq!(report["skipped"][1]["url"], "https://host.example/y");
        assert_eq!(net.archived(), ["https://host.example/g"]);
        let tokened = &report["failing"][0];
        assert!(
            tokened["archive"].is_null()
                && tokened["archive_error"]
                    .as_str()
                    .is_some_and(|text| text.contains("credential"))
        );
    }

    #[test]
    fn serializes_a_host_and_sets_429s_apart() {
        let net = Fake::new(
            |url, _| match url {
                "https://slow.example/a" => reason("timeout"),
                "https://busy.example/x" | "https://web.archive.org/web/2025/https://gone.example/f" => {
                    answer(429, url)
                }
                _ => answer(404, url),
            },
            no_copy,
        );
        let text = "https://slow.example/a https://slow.example/b https://busy.example/x \
            https://web.archive.org/web/2025/https://gone.example/f https://web.archive.org/web/2024/https://gone.example/g";
        let report = check_with(&net, text, "").expect("report");
        assert!(!net.opened().contains(&"https://slow.example/b".to_string()));
        let urls = |key: &str| -> Vec<String> {
            report[key]
                .as_array()
                .expect("list")
                .iter()
                .filter_map(|item| item["url"].as_str().map(String::from))
                .collect()
        };
        assert_eq!(
            urls("failing"),
            [
                "https://slow.example/a",
                "https://slow.example/b",
                "https://web.archive.org/web/2024/https://gone.example/g"
            ]
        );
        assert_eq!(report["failing"][1]["error"], "timeout");
        assert_eq!(report["failing"][2]["archive_error"], "already an archive URL");
        assert_eq!(
            urls("throttled"),
            [
                "https://busy.example/x",
                "https://web.archive.org/web/2025/https://gone.example/f"
            ]
        );
        assert_eq!(net.archived(), ["https://slow.example/a", "https://slow.example/b"]);
        assert_eq!((report["checked"].as_u64(), report["ok"].as_u64()), (Some(5), Some(0)));
    }

    #[test]
    fn hides_credentials_and_spots_secret_parameters() {
        assert_eq!(
            shown("https://u:p@Host.org:8080/a#f").as_deref(),
            Ok("https://host.org:8080/a#f")
        );
        assert_eq!(shown("https://u:p@host.org:0/a").as_deref(), Ok("https://host.org/a"));
        assert!(shown("https://u:p@host.org:x/a").is_err());
        assert!(secret("https://a.org/?X-Amz-Signature=1"));
        assert!(secret("https://a.org/?a=1;code"));
        assert!(!secret("https://a.org/?page=2"));
        assert!(secret("https://h.example/f?a=1;sid=9") && secret("https://h.example/f?jwt=x"));
        assert!(secret("https://h.example/f?access_key=x") && !secret("https://h.example/f?page=2&id=7"));
        assert_eq!(doi_of("https://DOI.org/10.1/x/").as_deref(), Some("10.1/x"));
        assert_eq!(bare("https://a.org/x?#frag"), "https://a.org/x");
        assert_eq!(bare("https://h.example/f?page=2#sec"), "https://h.example/f?page=2");
        assert_eq!(blocked("https://ho%73t.example/"), Ok(Some("no valid host")));
    }
}
