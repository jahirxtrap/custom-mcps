use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use crate::py;
use crate::re::{Regex, findall, pattern};

const SKIP_DIRS: &[&str] = &[
    ".expo",
    ".git",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".venv",
    "__pycache__",
    "build",
    "coverage",
    "dist",
    "generated",
    "node_modules",
    "out",
    "target",
    "venv",
];
const SOURCE_EXT: &[&str] = &[".ts", ".tsx", ".js", ".jsx", ".svelte", ".vue", ".html", ".kt"];
const TAILWIND_WORDS: &[&str] = &[
    "center",
    "left",
    "right",
    "start",
    "end",
    "justify",
    "wrap",
    "nowrap",
    "balance",
    "pretty",
    "ellipsis",
    "clip",
    "transparent",
    "current",
    "inherit",
    "auto",
    "xs",
    "sm",
    "base",
    "lg",
    "xl",
    "2xl",
    "3xl",
    "4xl",
    "5xl",
    "6xl",
];

static CLASS_ATTR: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?:class|className)\s*=\s*(?:\{`|\{"|\{'|"|'|`)([^"'`]{0,400})"#));
static STRING: LazyLock<Regex> = LazyLock::new(|| pattern(r#"["'`]([^"'`\n]{0,200})["'`]"#));
static FOREGROUND: LazyLock<Regex> = LazyLock::new(|| pattern(r"\btext-([\w-]+)\b"));
static BACKGROUND: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bbg-([\w-]+)\b"));
static ON_PREFIX: LazyLock<Regex> = LazyLock::new(|| pattern(r"\Aon-(.+)(?=\n?\z)"));
static VARIANT: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\A\s*([\w-]+)\s*:\s*['"`]([^'"`]+)['"`]"#));
static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[-_\s]"));

pub fn source_files(base: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    if base.is_file() {
        found.push(base.to_path_buf());
    } else {
        collect(base, &mut found)?;
    }
    Ok(found)
}

fn collect(folder: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let listing = std::fs::read_dir(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    for entry in listing.filter_map(Result::ok) {
        let path = entry.path();
        if SKIP_DIRS.contains(&compat::file_name(&path).as_str()) {
            continue;
        }
        if path.is_dir() {
            collect(&path, found)?;
        } else if SOURCE_EXT.contains(&py::suffix(&path).as_str()) {
            found.push(path);
        }
    }
    Ok(())
}

pub fn is_digit(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| ch.is_numeric() && !ch.is_alphabetic())
}

fn token(name: &str, prefix: &str) -> Option<String> {
    if TAILWIND_WORDS.contains(&name) || is_digit(name) {
        return None;
    }
    if !prefix.is_empty() {
        return name.strip_prefix(&format!("{prefix}-")).map(str::to_string);
    }
    Some(name.to_string())
}

fn tokens_in(regex: &Regex, text: &str, prefix: &str) -> IndexSet<String> {
    findall(regex, text)
        .iter()
        .filter_map(|raw| token(raw, prefix))
        .collect()
}

pub fn canon(name: &str) -> String {
    SEPARATORS.replace_all(name, "").to_lowercase()
}

#[derive(Clone)]
pub enum Origin {
    Named,
    Variant(String),
    Used,
}

#[derive(Clone)]
pub struct Pair {
    pub front: String,
    pub back: String,
    pub uses: usize,
    pub places: Vec<String>,
    pub origin: Origin,
}

impl Pair {
    pub fn source(&self) -> &'static str {
        match self.origin {
            Origin::Named => "named on-*",
            Origin::Variant(_) => "variant map",
            Origin::Used => "used together",
        }
    }

    pub fn to_json(&self) -> Value {
        let mut entry = json!({"front": self.front, "back": self.back, "uses": self.uses});
        let map = entry.as_object_mut().expect("object");
        if let Origin::Named = self.origin {
            map.insert("source".into(), json!(self.source()));
        }
        if let Origin::Variant(variant) = &self.origin {
            map.insert("variant".into(), json!(variant));
        }
        map.insert("where".into(), json!(self.places));
        if !matches!(self.origin, Origin::Named) {
            map.insert("source".into(), json!(self.source()));
        }
        entry
    }
}

pub fn declared_pairs<'a>(names: impl Iterator<Item = &'a String> + Clone) -> Vec<(String, String)> {
    let index: IndexMap<String, &String> = names.clone().map(|name| (canon(name), name)).collect();
    names
        .filter_map(|name| {
            let found = ON_PREFIX.captures(name).ok().flatten()?;
            let back = index
                .get(&canon(found.get(1)?.as_str()))
                .filter(|back| !back.is_empty())?;
            Some((name.clone(), (*back).clone()))
        })
        .collect()
}

fn lines_of(file: &Path) -> Result<Vec<String>, String> {
    let text = compat::read_text(file)?;
    Ok(compat::splitlines(&text).into_iter().map(str::to_string).collect())
}

pub fn used_pairs(src: &Path, prefix: &str) -> Result<Vec<Pair>, String> {
    let mut found: IndexMap<(String, String), Pair> = IndexMap::new();
    for file in source_files(src)? {
        let name = compat::file_name(&file);
        for (number, line) in lines_of(&file)?.iter().enumerate() {
            let attributes = findall(&CLASS_ATTR, line);
            let chunks = if attributes.is_empty() {
                findall(&STRING, line)
            } else {
                attributes
            };
            for chunk in chunks {
                let fronts = tokens_in(&FOREGROUND, &chunk, prefix);
                for back in tokens_in(&BACKGROUND, &chunk, prefix) {
                    for front in &fronts {
                        let entry = found.entry((front.clone(), back.clone())).or_insert_with(|| Pair {
                            front: front.clone(),
                            back: back.clone(),
                            uses: 0,
                            places: Vec::new(),
                            origin: Origin::Used,
                        });
                        entry.uses += 1;
                        if entry.places.len() < 3 {
                            entry.places.push(format!("{name}:{}", number + 1));
                        }
                    }
                }
            }
        }
    }
    let mut pairs: Vec<Pair> = found.into_values().collect();
    pairs.sort_by_key(|pair| std::cmp::Reverse(pair.uses));
    Ok(pairs)
}

type Variants = IndexMap<String, IndexMap<String, String>>;

pub fn variant_pairs(src: &Path, prefix: &str) -> Result<Vec<Pair>, String> {
    let mut surfaces = Variants::new();
    let mut inks = Variants::new();
    for file in source_files(src)? {
        let (name, stem) = (compat::file_name(&file), py::stem(&file));
        for (number, line) in lines_of(&file)?.iter().enumerate() {
            let Some(entry) = VARIANT.captures(line).ok().flatten() else {
                continue;
            };
            let (variant, classes) = (
                entry.get(1).map_or("", |m| m.as_str()),
                entry.get(2).map_or("", |m| m.as_str()),
            );
            let back = tokens_in(&BACKGROUND, classes, prefix).into_iter().next();
            let front = tokens_in(&FOREGROUND, classes, prefix).into_iter().next();
            let place = format!("{name}:{}", number + 1);
            let target = match (&back, &front) {
                (Some(back), None) => Some((&mut surfaces, back.clone())),
                (None, Some(front)) => Some((&mut inks, front.clone())),
                _ => None,
            };
            if let Some((map, value)) = target {
                let variants = map.entry(stem.clone()).or_default();
                variants.entry(variant.to_string()).or_insert(value);
                variants.insert(format!("{variant}@"), place);
            }
        }
    }
    let mut out = Vec::new();
    for (stem, variants) in &surfaces {
        for (variant, back) in variants {
            let front = inks.get(stem).and_then(|found| found.get(variant));
            let Some(front) = front.filter(|_| !variant.ends_with('@')) else {
                continue;
            };
            out.push(Pair {
                front: front.clone(),
                back: back.clone(),
                uses: 1,
                places: vec![variants.get(&format!("{variant}@")).unwrap_or(stem).clone()],
                origin: Origin::Variant(format!("{stem}.{variant}")),
            });
        }
    }
    Ok(out)
}

pub fn find_pairs<V>(tokens: &IndexMap<String, V>, src: Option<&str>, prefix: &str) -> Result<Vec<Pair>, String> {
    let index: IndexMap<String, &String> = tokens.keys().map(|name| (canon(name), name)).collect();
    let named = |raw: &str| {
        index
            .get(&canon(raw))
            .filter(|name| !name.is_empty())
            .map(|name| (*name).clone())
    };
    let mut out: Vec<Pair> = declared_pairs(tokens.keys())
        .into_iter()
        .map(|(front, back)| Pair {
            front,
            back,
            uses: 0,
            places: Vec::new(),
            origin: Origin::Named,
        })
        .collect();
    let mut seen: IndexSet<(String, String)> = out.iter().map(|pair| (pair.front.clone(), pair.back.clone())).collect();
    if let Some(src) = src.filter(|folder| !folder.is_empty()) {
        let folder = Path::new(src);
        let mut found = variant_pairs(folder, prefix)?;
        found.extend(used_pairs(folder, prefix)?);
        for mut entry in found {
            let (Some(front), Some(back)) = (named(&entry.front), named(&entry.back)) else {
                continue;
            };
            if !seen.insert((front.clone(), back.clone())) {
                continue;
            }
            entry.front = front;
            entry.back = back;
            out.push(entry);
        }
    }
    Ok(out
        .into_iter()
        .filter(|pair| tokens.contains_key(&pair.front) && tokens.contains_key(&pair.back))
        .collect())
}
