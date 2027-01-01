use std::path::{Component, Path};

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
