use std::time::Duration;

use web::net::{Failure, blocked, open, reason};

const TIMEOUT: Duration = Duration::from_secs(20);

pub fn fetch(url: &str, max_bytes: i64) -> Result<(Vec<u8>, String, String), String> {
    let cap = format!("over the {} KB cap", max_bytes.div_euclid(1024));
    let limit = u64::try_from(max_bytes).map_or(u64::MAX, |bytes| bytes.saturating_add(1));
    if let Some(reason) = blocked(url)? {
        return Err(reason.into());
    }
    let mut opened = open(url, TIMEOUT, "*/*").map_err(|failure: Failure| failure.text())?;
    let data = opened
        .response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|error| match error {
            ureq::Error::BodyExceedsLimit(_) => cap.clone(),
            other => reason(&other),
        })?;
    if i64::try_from(data.len()).unwrap_or(i64::MAX) > max_bytes {
        return Err(cap);
    }
    Ok((data, opened.content_type, opened.url))
}
