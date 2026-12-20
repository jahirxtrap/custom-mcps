use std::path::{Path, PathBuf};

use crate::py;
use crate::url::unquote;

const WINDOWS: bool = cfg!(windows);

fn is_sep(ch: char) -> bool {
    ch == '/' || (WINDOWS && ch == '\\')
}

pub fn splitdrive(path: &str) -> (&str, &str) {
    if !WINDOWS || path.chars().count() < 2 {
        return ("", path);
    }
    let normal = path.replace('/', "\\");
    if normal.starts_with("\\\\") {
        let start = if normal
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("\\\\?\\UNC\\"))
        {
            8
        } else {
            2
        };
        let Some(first) = normal[start..].find('\\').map(|index| start + index) else {
            return (path, "");
        };
        let Some(second) = normal[first + 1..].find('\\').map(|index| first + 1 + index) else {
            return (path, "");
        };
        return (&path[..second], &path[second..]);
    }
    let mut chars = path.char_indices();
    chars.next();
    match chars.next() {
        Some((index, ':')) => (&path[..index + 1], &path[index + 1..]),
        _ => ("", path),
    }
}

pub fn normpath(path: &str) -> String {
    if !WINDOWS {
        return posix_normpath(path);
    }
    let replaced = path.replace('/', "\\");
    let (drive, rest) = splitdrive(&replaced);
    let mut prefix = drive.to_string();
    let mut rest = rest;
    if rest.starts_with('\\') {
        prefix.push('\\');
        rest = rest.trim_start_matches('\\');
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            ".." if parts.is_empty() && prefix.ends_with('\\') => {}
            _ => parts.push(part),
        }
    }
    if prefix.is_empty() && parts.is_empty() {
        return ".".into();
    }
    format!("{prefix}{}", parts.join("\\"))
}

fn posix_normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let slashes = if path.starts_with("//") && !path.starts_with("///") {
        2
    } else {
        usize::from(path.starts_with('/'))
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part != ".." || (slashes == 0 && parts.is_empty()) || parts.last() == Some(&"..") {
            parts.push(part);
        } else if !parts.is_empty() {
            parts.pop();
        }
    }
    let joined = format!("{}{}", "/".repeat(slashes), parts.join("/"));
    if joined.is_empty() { ".".into() } else { joined }
}

pub fn join(base: &str, other: &str) -> String {
    if !WINDOWS {
        if other.starts_with('/') {
            return other.to_string();
        }
        return if base.is_empty() || base.ends_with('/') {
            format!("{base}{other}")
        } else {
            format!("{base}/{other}")
        };
    }
    let (mut drive, mut path) = {
        let (drive, path) = splitdrive(base);
        (drive.to_string(), path.to_string())
    };
    let (other_drive, other_path) = splitdrive(other);
    if other_path.starts_with(is_sep) {
        if !other_drive.is_empty() || drive.is_empty() {
            drive = other_drive.to_string();
        }
        path = other_path.to_string();
    } else {
        if !other_drive.is_empty() && other_drive != drive {
            if other_drive.to_lowercase() != drive.to_lowercase() {
                return finish(other_drive.to_string(), other_path.to_string());
            }
            drive = other_drive.to_string();
        }
        if !path.is_empty() && !path.ends_with(is_sep) {
            path.push('\\');
        }
        path.push_str(other_path);
    }
    finish(drive, path)
}

fn finish(drive: String, path: String) -> String {
    if !path.is_empty() && !path.starts_with(is_sep) && !drive.is_empty() && !drive.ends_with(':') {
        return format!("{drive}\\{path}");
    }
    format!("{drive}{path}")
}

pub fn dirname(path: &str) -> String {
    if !WINDOWS {
        let head = &path[..path.rfind('/').map_or(0, |index| index + 1)];
        let trimmed = head.trim_end_matches('/');
        return if head.is_empty() || trimmed.is_empty() {
            head.to_string()
        } else {
            trimmed.to_string()
        };
    }
    let (drive, rest) = splitdrive(path);
    let cut = rest.rfind(is_sep).map_or(0, |index| index + 1);
    let head = &rest[..cut];
    let trimmed = head.trim_end_matches(is_sep);
    format!("{drive}{}", if trimmed.is_empty() { head } else { trimmed })
}

pub fn url2pathname(url: &str) -> Result<String, String> {
    if !WINDOWS {
        return Ok(unquote(url));
    }
    let url = url.replace(':', "|");
    if !url.contains('|') {
        let url = if url.starts_with("////") {
            &url[2..]
        } else {
            url.as_str()
        };
        return Ok(unquote(&url.split('/').collect::<Vec<_>>().join("\\")));
    }
    let pieces: Vec<&str> = url.split('|').collect();
    let letter = pieces[0]
        .chars()
        .last()
        .ok_or_else(|| format!("string index out of range: {url}"))?;
    if pieces.len() != 2 || !letter.is_ascii_alphabetic() {
        return Err(format!("Bad URL: {url}"));
    }
    let mut path = format!("{}:", letter.to_ascii_uppercase());
    for piece in pieces[1].split('/').filter(|piece| !piece.is_empty()) {
        path.push('\\');
        path.push_str(&unquote(piece));
    }
    if path.ends_with(':') && url.ends_with('/') {
        path.push('\\');
    }
    Ok(path)
}

fn plain(path: PathBuf) -> String {
    let text = path.to_string_lossy().into_owned();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        return format!("\\\\{rest}");
    }
    text.strip_prefix("\\\\?\\").map_or(text.clone(), str::to_string)
}

pub fn realpath(path: &str) -> String {
    let absolute = if Path::new(path).is_absolute() {
        normpath(path)
    } else {
        let cwd = std::env::current_dir()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default();
        normpath(&join(&cwd, path))
    };
    let mut head = absolute.clone();
    let mut tail: Vec<String> = Vec::new();
    loop {
        if let Ok(found) = std::fs::canonicalize(&head) {
            let mut resolved = plain(found);
            for name in tail.iter().rev() {
                resolved = join(&resolved, name);
            }
            return if WINDOWS { resolved } else { posix_normpath(&resolved) };
        }
        let parent = dirname(&head);
        let name = head[parent.len()..].trim_start_matches(is_sep).to_string();
        if name.is_empty() || parent == head {
            return absolute;
        }
        tail.push(name);
        head = parent;
    }
}

pub fn relative_to(path: &Path, base: &Path) -> Option<Vec<String>> {
    let (parts, prefix) = (py::parts(path), py::parts(base));
    let folded = |items: &[String]| items.iter().map(|item| compat::order_key(item)).collect::<Vec<_>>();
    if parts.len() < prefix.len() || folded(&parts[..prefix.len()]) != folded(&prefix) {
        return None;
    }
    Some(parts[prefix.len()..].to_vec())
}

pub fn is_relative_to(path: &Path, base: &Path) -> bool {
    relative_to(path, base).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_joins_like_os_path() {
        if WINDOWS {
            assert_eq!(normpath("C:/a/./b/../c//d/"), "C:\\a\\c\\d");
            assert_eq!(normpath("..\\a"), "..\\a");
            assert_eq!(normpath("\\\\srv\\share\\x\\..\\y"), "\\\\srv\\share\\y");
            assert_eq!(normpath("/.."), "\\");
            assert_eq!(join("C:\\a", "b"), "C:\\a\\b");
            assert_eq!(join("C:\\a", "D:x"), "D:x");
            assert_eq!(dirname("C:\\a\\b.html"), "C:\\a");
            assert_eq!(url2pathname("/C:/x/y%20z").as_deref(), Ok("C:\\x\\y z"));
            assert!(url2pathname("/a|b|c").is_err());
            assert!(is_relative_to(Path::new("C:\\Dev\\X\\y"), Path::new("c:\\dev\\x")));
        } else {
            assert_eq!(normpath("//a/../b"), "//b");
            assert_eq!(normpath("///a"), "/a");
            assert_eq!(normpath("a/../../b"), "../b");
            assert_eq!(join("/a", "/b"), "/b");
            assert_eq!(dirname("/a/b.html"), "/a");
        }
    }
}
