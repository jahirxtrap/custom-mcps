use std::fs;
use std::path::{Component, Path, PathBuf};

pub fn stem(path: &Path) -> String {
    let name = compat::file_name(path);
    let suffix = compat::suffix(&name).len();
    name[..name.len() - suffix].to_string()
}

pub fn suffix(path: &Path) -> String {
    compat::suffix(&compat::file_name(path)).to_string()
}

pub fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter(|part| !matches!(part, Component::CurDir))
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect()
}

pub fn path_key(path: &Path) -> Vec<String> {
    parts(path).iter().map(|part| compat::order_key(part)).collect()
}

pub fn rglob_files(base: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if base.is_dir() {
        walk(base, &mut found);
    }
    found
}

fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(listing) = fs::read_dir(folder) else { return };
    let children: Vec<fs::DirEntry> = listing.filter_map(Result::ok).collect();
    for entry in &children {
        if entry.path().is_file() {
            found.push(entry.path());
        }
    }
    for entry in &children {
        let linked = entry.file_type().is_ok_and(|kind| kind.is_symlink());
        if !linked && entry.path().is_dir() {
            walk(&entry.path(), found);
        }
    }
}
