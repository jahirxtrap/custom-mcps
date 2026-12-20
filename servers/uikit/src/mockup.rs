use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::bundle::collect_css;
use crate::color::{parse, to_hex};
use crate::pairs::source_files;
use crate::py;
use crate::re::{Regex, captures, findall, group, pattern};
use crate::tokens::read_theme;

const STYLE_EXT: &[&str] = &[".css", ".scss", ".sass", ".less"];
const DESIGN_EXT: &[&str] = &[
    ".css", ".scss", ".sass", ".less", ".ts", ".tsx", ".js", ".jsx", ".svelte", ".vue", ".html", ".kt", ".kts",
];
const DEPENDENCY_FILES: &[&str] = &["package.json", "build.gradle", "build.gradle.kts", "libs.versions.toml"];
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "build",
    "dist",
    ".venv",
    "venv",
    "target",
    ".svelte-kit",
    ".next",
    "coverage",
];
const THEME_JSON_MAX: u64 = 512 * 1024;
const FONT_VARIABLE_WORDS: &[&str] = &["font", "sans", "serif", "mono", "family"];
const GENERIC_FAMILIES: &[&str] = &[
    "sans serif",
    "serif",
    "monospace",
    "system ui",
    "ui sans serif",
    "ui serif",
    "ui monospace",
    "ui rounded",
    "cursive",
    "fantasy",
    "inherit",
    "initial",
    "unset",
    "default",
    "sansserif",
    "emoji",
    "math",
    "apple system",
    "blinkmacsystemfont",
];
const TAILWIND_RADIUS_PX: &[(&str, f64)] = &[
    ("", 4.0),
    ("none", 0.0),
    ("sm", 2.0),
    ("md", 6.0),
    ("lg", 8.0),
    ("xl", 12.0),
    ("2xl", 16.0),
    ("3xl", 24.0),
    ("4xl", 32.0),
    ("full", 9999.0),
];
const TAILWIND_TEXT_PX: &[(&str, f64)] = &[
    ("xs", 12.0),
    ("sm", 14.0),
    ("base", 16.0),
    ("lg", 18.0),
    ("xl", 20.0),
    ("2xl", 24.0),
    ("3xl", 30.0),
    ("4xl", 36.0),
    ("5xl", 48.0),
    ("6xl", 60.0),
    ("7xl", 72.0),
    ("8xl", 96.0),
    ("9xl", 128.0),
];
const TAILWIND_UNIT: f64 = 4.0;
const REM: f64 = 16.0;
const ICON_WORDS: &[&str] = &[
    "lucide",
    "iconify",
    "heroicons",
    "phosphor",
    "tabler",
    "fontawesome",
    "font-awesome",
    "remixicon",
    "feather",
    "material-symbols",
    "material-icons",
    "octicons",
    "ionicons",
    "boxicons",
];
const SPACING_WORDS: &[&str] = &[
    "padding", "margin", "gap", "inset", "top", "left", "right", "bottom", "spacing", "space",
];
const SIZE_WORDS: &[&str] = &["width", "height", "size", "basis"];
const TYPE_WORDS: &[&str] = &[
    "font-size",
    "line-height",
    "letter-spacing",
    "text",
    "leading",
    "tracking",
];
const RADIUS_WORDS: &[&str] = &["radius", "rounded"];
const FAMILIES: &[&str] = &["spacing", "size", "type", "radius"];
const ANY: &str = "any";
const UNIVERSAL_INKS: &[&str] = &["#000000", "#ffffff"];
const COMPONENT_MAX: f64 = 200.0;
const PILL_RADIUS: f64 = 999.0;
const INLINE_LIMIT: usize = 400;
const NOTE: &str = "Values the mockup uses that never appear in the app's code, by category, with the closest value \
the app does use. Lengths are px (rem x16, dp and sp as px, Tailwind's default scale). Not reported: spacings and \
sizes above 200 px (layout), pill radii of 999 px and up, black and white at any opacity, and the fallbacks of a font \
stack (only its first family counts). A value a library supplies without the app writing it shows up here too: pass \
that folder in `extra` or judge it. Composition and hierarchy are not measured.";

static HEX: LazyLock<Regex> = LazyLock::new(|| pattern(r"#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})\b"));
static FUNCTIONAL: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:rgba?|hsla?|oklch|oklab)\([^)]*\)"));
static VAR_DEFINITION: LazyLock<Regex> = LazyLock::new(|| pattern(r"--([\w-]+)\s*:\s*([^;}]+)"));
static VAR_REFERENCE: LazyLock<Regex> = LazyLock::new(|| pattern(r"var\(\s*--([\w-]+)"));
static VAR_SET: LazyLock<Regex> = LazyLock::new(|| pattern(r#"setProperty\(\s*["']--([\w-]+)["']"#));
static FONT_FAMILY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)font-family\s*:\s*([^;}]+)"));
static FONT_SHORTHAND: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)(?<![\w-])font\s*:\s*([^;}]+)"));
static FONT_SIZE_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\d[\d.]*(?:px|rem|em|%|pt)(?:\s*/\s*[\d.]+(?:px|rem|em|%)?)?\s+"));
static FONT_RESOURCE: LazyLock<Regex> = LazyLock::new(|| pattern(r"R\.font\.(\w+)"));
static FONT_PACKAGE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A@fontsource(?:-variable)?/([\w-]+)\z"));
static FONT_FAMILY_SOURCE: LazyLock<Regex> = LazyLock::new(|| pattern(r"fontFamily\s*:\s*\{([^}]*)\}"));
static FONT_ENTRY: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\w+\s*:\s*(?:\[([^\]]*)\]|(['"][^'"]*['"]))"#));
static FAMILY_SHAPE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\A[a-z0-9][a-z0-9 .+]{0,39}\z"));
static COMPOSE_COLOR: LazyLock<Regex> = LazyLock::new(|| pattern(r"Color\(\s*0x([0-9a-fA-F]{8})\s*\)"));
static LENGTH: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?<![\w.])(\d+(?:\.\d+)?)\.?(px|rem|dp|sp)\b"));
static CSS_DECLARATION: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)(?<![\w-])([a-z-]+)\s*:\s*([^;{}]+)"));
static COMPOSE_CALL: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\.?(padding|size|height|width|heightIn|widthIn|offset|spacedBy|RoundedCornerShape|fontSize|lineHeight)\s*\(([^()]*)\)",
    )
});
static COMPOSE_SHADOW: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:elevation|shadow)\s*(?:\(|=)"));
static TAILWIND_SPACING: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"(?<![\w-])-?(?:p|px|py|pt|pb|pl|pr|ps|pe|m|mx|my|mt|mb|ml|mr|ms|me|gap|gap-x|gap-y|space-x|space-y|inset|top|left|right|bottom)",
        r"-(\d+(?:\.\d+)?|px)\b",
    ))
});
static TAILWIND_SIZE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?<![\w-])(?:w|h|min-w|min-h|max-w|max-h|size)-(\d+(?:\.\d+)?|px)\b"));
static TAILWIND_RADIUS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?<![\w-])rounded(?:-[trbl]{1,2}|-[se]{1,2})?(?:-(none|sm|md|lg|xl|2xl|3xl|4xl|full))?\b")
});
static TAILWIND_TEXT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?<![\w-])text-(xs|sm|base|lg|xl|2xl|3xl|4xl|5xl|6xl|7xl|8xl|9xl)\b"));
static TAILWIND_ARBITRARY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?<![\w-])([a-z-]+)-\[(\d+(?:\.\d+)?)(px|rem)\]"));
static TAILWIND_SHADOW: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?<![\w-])shadow(?:-(none|sm|md|lg|xl|2xl|inner))?\b"));
static SHADOW: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)box-shadow\s*:\s*([^;}]+)"));
static ICON_SOURCE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)(?:from\s+|import\s+|href=|src=)["']([^"']+)["']"#));
static COMPOSE_ICONS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\bIcons\.(?:Default|Filled|Outlined|Rounded|Sharp|TwoTone|AutoMirrored)\b"));
static DRAWABLE: LazyLock<Regex> = LazyLock::new(|| pattern(r"R\.drawable\.\w+"));
static STYLE_ATTR: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?i)style\s*=\s*["']([^"']*)["']"#));
static STYLE_BLOCK: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?is)<style[^>]*>(.*?)</style>"));
static CLASS_ATTR: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?i)class(?:Name)?\s*=\s*["']([^"']*)["']"#));

type Outcome<T> = Result<T, String>;

#[derive(Default, Clone)]
struct Tally {
    counts: IndexMap<u64, (f64, usize)>,
}

impl Tally {
    fn add(&mut self, value: f64, count: usize) {
        let key = if value == 0.0 {
            0.0f64.to_bits()
        } else {
            value.to_bits()
        };
        self.counts.entry(key).or_insert((value, 0)).1 += count;
    }

    fn contains(&self, value: f64) -> bool {
        self.counts.values().any(|(known, _)| *known == value)
    }

    fn merged(&self, other: &Tally) -> Tally {
        let mut out = self.clone();
        for (value, count) in other.counts.values() {
            out.add(*value, *count);
        }
        out
    }

    fn closest(&self, value: f64) -> Option<f64> {
        self.counts
            .values()
            .min_by(|(first, first_count), (second, second_count)| {
                let key = |known: f64, count: usize| ((known - value).abs(), -(count as i64), known);
                let (a, b) = (key(*first, *first_count), key(*second, *second_count));
                a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2))
            })
            .map(|(known, _)| *known)
    }
}

fn named(lowered: &str, words: &[&str], ends: bool) -> bool {
    words.iter().any(|word| {
        lowered == *word || lowered.starts_with(&format!("{word}-")) || (ends && lowered.ends_with(&format!("-{word}")))
    })
}

fn family_of(name: &str) -> Option<&'static str> {
    let lowered = name.to_lowercase();
    let lowered = lowered.trim_matches('-');
    if named(lowered, RADIUS_WORDS, true) {
        return Some("radius");
    }
    if named(lowered, TYPE_WORDS, false) {
        return Some("type");
    }
    if named(lowered, SPACING_WORDS, true) {
        return Some("spacing");
    }
    if named(lowered, SIZE_WORDS, true) {
        return Some("size");
    }
    None
}

fn px(value: &str, unit: &str) -> f64 {
    let number: f64 = value.parse().unwrap_or(0.0);
    if unit == "rem" {
        compat::round_to(number * REM, 2)
    } else {
        number
    }
}

fn compose_family(call: &str) -> &'static str {
    match call {
        "padding" | "offset" | "spacedBy" => "spacing",
        "RoundedCornerShape" => "radius",
        "fontSize" | "lineHeight" => "type",
        _ => "size",
    }
}

fn family_name(raw: &str) -> Option<String> {
    let trimmed = compat::py_strip(compat::py_strip(raw).trim_matches(['"', '\'']));
    let lowered = trimmed.to_lowercase().replace(['_', '-'], " ");
    let mut name = compat::py_strip(&lowered).to_string();
    if let Some(cut) = name.strip_suffix(" variable") {
        name = cut.to_string();
    }
    let valid = !name.is_empty() && !GENERIC_FAMILIES.contains(&name.as_str()) && crate::re::hit(&FAMILY_SHAPE, &name);
    valid.then_some(name)
}

fn icon_library(source: &str) -> Option<&'static str> {
    let lowered = source.to_lowercase();
    ICON_WORDS.iter().find(|word| lowered.contains(*word)).copied()
}

fn split(regex: &Regex, text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cursor = 0;
    for found in captures(regex, text) {
        let whole = found.get(0).expect("match");
        parts.push(text[cursor..whole.start()].to_string());
        cursor = whole.end();
    }
    parts.push(text[cursor..].to_string());
    parts
}

fn increment(map: &mut IndexMap<String, usize>, key: &str, count: usize) {
    *map.entry(key.to_string()).or_insert(0) += count;
}

fn most_common(map: &IndexMap<String, usize>) -> Vec<(&String, &usize)> {
    let mut items: Vec<(&String, &usize)> = map.iter().collect();
    items.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
    items
}

#[derive(Default)]
struct Design {
    colors: IndexMap<String, usize>,
    variables: HashSet<String>,
    fonts: IndexMap<String, usize>,
    lengths: IndexMap<&'static str, Tally>,
    shadows: usize,
    icons: IndexMap<String, usize>,
}

impl Design {
    fn new() -> Self {
        let mut design = Design::default();
        for family in FAMILIES.iter().chain([ANY].iter()) {
            design.lengths.insert(family, Tally::default());
        }
        design
    }

    fn color(&mut self, text: &str) {
        for regex in [&*HEX, &*FUNCTIONAL] {
            for found in captures(regex, text) {
                if let Some(color) = parse(group(&found, 0)) {
                    increment(&mut self.colors, &to_hex(color), 1);
                }
            }
        }
    }

    fn font(&mut self, stack: &str) {
        if let Some(name) = family_name(stack.split(',').next().unwrap_or_default()) {
            increment(&mut self.fonts, &name, 1);
        }
    }

    fn length(&mut self, family: &str, value: f64) {
        if let Some(tally) = self.lengths.get_mut(family) {
            tally.add(value, 1);
        }
    }

    fn lengths_in(&mut self, family: &str, value: &str) {
        for found in captures(&LENGTH, value) {
            self.length(family, px(group(&found, 1), group(&found, 2)));
        }
    }

    fn css(&mut self, text: &str) {
        self.color(text);
        for found in captures(&VAR_DEFINITION, text) {
            let (name, value) = (group(&found, 1), group(&found, 2));
            self.variables.insert(name.to_string());
            let lowered = name.to_lowercase();
            if FONT_VARIABLE_WORDS.iter().any(|word| lowered.contains(word))
                && (value.contains('"') || value.contains('\''))
            {
                self.font(value);
            }
            if lowered.contains("shadow") {
                self.shadows += 1;
            }
            if let Some(family) = family_of(name) {
                self.lengths_in(family, value);
            }
        }
        for stack in findall(&FONT_FAMILY, text) {
            self.font(&stack);
        }
        for shorthand in findall(&FONT_SHORTHAND, text) {
            let parts = split(&FONT_SIZE_TOKEN, &shorthand);
            if parts.len() > 1 {
                self.font(parts.last().map_or("", String::as_str));
            }
        }
        for found in captures(&CSS_DECLARATION, text) {
            let property = group(&found, 1);
            if property.starts_with("--") {
                continue;
            }
            if let Some(family) = family_of(property) {
                self.lengths_in(family, group(&found, 2));
            }
        }
        self.shadows += captures(&SHADOW, text).len();
    }

    fn tailwind(&mut self, text: &str) {
        let scaled = |raw: &str| {
            if raw == "px" {
                1.0
            } else {
                raw.parse::<f64>().unwrap_or(0.0) * TAILWIND_UNIT
            }
        };
        for raw in findall(&TAILWIND_SPACING, text) {
            self.length("spacing", scaled(&raw));
        }
        for raw in findall(&TAILWIND_SIZE, text) {
            self.length("size", scaled(&raw));
        }
        for found in captures(&TAILWIND_RADIUS, text) {
            let step = group(&found, 1);
            let value = TAILWIND_RADIUS_PX
                .iter()
                .find(|(name, _)| *name == step)
                .map_or(4.0, |(_, px)| *px);
            self.length("radius", value);
        }
        for step in findall(&TAILWIND_TEXT, text) {
            let value = TAILWIND_TEXT_PX
                .iter()
                .find(|(name, _)| *name == step)
                .map_or(16.0, |(_, px)| *px);
            self.length("type", value);
        }
        for found in captures(&TAILWIND_ARBITRARY, text) {
            let family = family_of(group(&found, 1)).unwrap_or("spacing");
            self.length(family, px(group(&found, 2), group(&found, 3)));
        }
        self.shadows += captures(&TAILWIND_SHADOW, text).len();
    }

    fn compose(&mut self, text: &str) {
        self.color(text);
        for argb in findall(&COMPOSE_COLOR, text) {
            if let Some(color) = parse(&format!("#{}{}", &argb[2..], &argb[..2])) {
                increment(&mut self.colors, &to_hex(color), 1);
            }
        }
        for resource in findall(&FONT_RESOURCE, text) {
            increment(&mut self.fonts, &resource.to_lowercase().replace('_', " "), 1);
        }
        for found in captures(&COMPOSE_CALL, text) {
            self.lengths_in(compose_family(group(&found, 1)), group(&found, 2));
        }
        for found in captures(&LENGTH, text) {
            let unit = group(&found, 2);
            self.length(if unit == "sp" { "type" } else { ANY }, px(group(&found, 1), unit));
        }
        self.shadows += captures(&COMPOSE_SHADOW, text).len();
        let icons = captures(&COMPOSE_ICONS, text).len();
        if icons > 0 {
            increment(&mut self.icons, "material-icons", icons);
        }
        let drawables = captures(&DRAWABLE, text).len();
        if drawables > 0 {
            increment(&mut self.icons, "drawables", drawables);
        }
    }

    fn markup(&mut self, text: &str) {
        for source in findall(&ICON_SOURCE, text) {
            if let Some(library) = icon_library(&source) {
                increment(&mut self.icons, library, 1);
            }
        }
    }

    fn dependencies(&mut self, file: &Path, text: &str) -> Outcome<()> {
        if compat::file_name(file) == "package.json" {
            let Ok(data) = serde_json::from_str::<Value>(text) else {
                return Ok(());
            };
            let object = data.as_object().ok_or("'list' object has no attribute 'get'")?;
            let mut names: IndexMap<String, ()> = IndexMap::new();
            for key in ["dependencies", "devDependencies"] {
                match object.get(key) {
                    None => {}
                    Some(Value::Object(map)) => names.extend(map.keys().map(|name| (name.clone(), ()))),
                    Some(_) => return Err("'str' object is not a mapping".into()),
                }
            }
            for name in names.keys() {
                if icon_library(name).is_some() {
                    increment(&mut self.icons, name, 1);
                }
                if let Some(font) = FONT_PACKAGE.captures(name.as_str()).ok().flatten() {
                    increment(&mut self.fonts, &group(&font, 1).replace('-', " "), 1);
                }
            }
            return Ok(());
        }
        for line in compat::splitlines(text) {
            if let Some(library) = icon_library(line)
                && (line.contains("implementation") || line.contains('='))
            {
                increment(&mut self.icons, library, 1);
            }
        }
        Ok(())
    }

    fn theme(&mut self, file: &Path) {
        for theme in read_theme(file).values() {
            for color in theme.values() {
                increment(&mut self.colors, &to_hex(*color), 1);
            }
        }
    }

    fn has_length(&self, family: &str, value: f64) -> bool {
        self.lengths[family].contains(value) || self.lengths[ANY].contains(value)
    }

    fn summary(&self) -> Value {
        let lengths: Map<String, Value> = FAMILIES
            .iter()
            .map(|family| (family.to_string(), json!(self.lengths[*family].counts.len())))
            .collect();
        json!({
            "colors": self.colors.len(),
            "variables": self.variables.len(),
            "fonts": self.fonts.keys().collect::<BTreeSet<_>>(),
            "lengths": lengths,
            "shadows": self.shadows,
            "icons": self.icons.keys().collect::<BTreeSet<_>>(),
        })
    }
}

fn skipped(path: &Path) -> bool {
    py::parts(path).iter().any(|part| SKIP_DIRS.contains(&part.as_str()))
}

fn design_files(base: &Path) -> Outcome<Vec<PathBuf>> {
    if base.is_file() {
        return Ok(vec![base.to_path_buf()]);
    }
    let mut files = source_files(base)?;
    for entry in py::rglob_files(base) {
        if skipped(&entry) {
            continue;
        }
        let name = compat::file_name(&entry);
        let suffix = py::suffix(&entry);
        let small = || entry.metadata().is_ok_and(|meta| meta.len() <= THEME_JSON_MAX);
        let design = DEPENDENCY_FILES.contains(&name.as_str()) || STYLE_EXT.contains(&suffix.as_str());
        if design || (suffix == ".json" && !name.contains("lock") && small()) {
            files.push(entry);
        }
    }
    Ok(files)
}

fn read_design(path: &str, extra: &str) -> Outcome<Design> {
    let mut design = Design::new();
    let roots = std::iter::once(path.to_string()).chain(
        extra
            .split(',')
            .map(|item| compat::py_strip(item).to_string())
            .filter(|item| !item.is_empty()),
    );
    let mut seen: HashSet<Vec<String>> = HashSet::new();
    for root in roots {
        for file in design_files(Path::new(&root))? {
            if !seen.insert(py::path_key(&file)) {
                continue;
            }
            let name = compat::file_name(&file);
            let suffix = py::suffix(&file);
            if DEPENDENCY_FILES.contains(&name.as_str()) {
                design.dependencies(&file, &compat::read_text(&file)?)?;
            } else if suffix == ".json" {
                design.theme(&file);
            } else if suffix == ".kt" || suffix == ".kts" {
                design.compose(&compat::read_text(&file)?);
            } else if STYLE_EXT.contains(&suffix.as_str()) {
                design.css(&compat::read_text(&file)?);
            } else if DESIGN_EXT.contains(&suffix.as_str()) {
                let text = compat::read_text(&file)?;
                design.css(&styled_text(&text));
                design.color(&text);
                design.tailwind(&text);
                design.markup(&text);
                for block in findall(&FONT_FAMILY_SOURCE, &text) {
                    for entry in captures(&FONT_ENTRY, &block) {
                        let listed = group(&entry, 1);
                        design.font(if listed.is_empty() { group(&entry, 2) } else { listed });
                    }
                }
            }
        }
    }
    Ok(design)
}

fn styled_text(markup: &str) -> String {
    format!(
        "{}\n{}",
        findall(&STYLE_BLOCK, markup).join("\n"),
        findall(&STYLE_ATTR, markup).join(";\n")
    )
}

fn mockup_text(mockup: &str) -> Outcome<(String, String, Option<PathBuf>)> {
    let candidate = Path::new(mockup);
    if mockup.chars().count() < INLINE_LIMIT && candidate.is_file() {
        let resolved = PathBuf::from(crate::pyos::realpath(mockup));
        return Ok((
            compat::file_name(candidate),
            compat::read_text(candidate)?,
            Some(resolved),
        ));
    }
    Ok(("inline".into(), mockup.to_string(), None))
}

fn reportable(family: &str, value: f64) -> bool {
    match family {
        "spacing" | "size" => value <= COMPONENT_MAX,
        "radius" => value < PILL_RADIUS,
        _ => true,
    }
}

fn known_icons(library: &str, known: &IndexMap<String, usize>) -> bool {
    let lowered = library.to_lowercase();
    known.keys().any(|name| {
        let name = name.to_lowercase();
        name.contains(&lowered) || lowered.contains(&name)
    })
}

pub fn check_mockup(mockup: &str, path: &str, extra: &str) -> Outcome<Value> {
    let (name, html, source) = mockup_text(mockup)?;
    let app = read_design(path, extra)?;
    let mut used = Design::new();
    let styles = collect_css(&html, source.as_deref())?;
    used.css(&styles);
    used.tailwind(&findall(&CLASS_ATTR, &html).join(" "));
    used.markup(&html);
    used.variables.extend(
        captures(&VAR_DEFINITION, &html)
            .iter()
            .map(|found| group(found, 1).to_string()),
    );
    used.variables.extend(findall(&VAR_SET, &html));
    let referenced: BTreeSet<String> = findall(&VAR_REFERENCE, &styles).into_iter().collect();

    let mut findings = Map::new();
    let colors: Vec<Value> = most_common(&used.colors)
        .into_iter()
        .filter(|(color, _)| {
            !app.colors.contains_key(*color) && !UNIVERSAL_INKS.contains(&compat::clip(color, 7).as_str())
        })
        .map(|(color, count)| json!({"value": color, "count": count}))
        .collect();
    if !colors.is_empty() {
        findings.insert("colors".into(), json!(colors));
    }
    let variables: Vec<Value> = referenced
        .iter()
        .filter(|item| !used.variables.contains(*item) && !app.variables.contains(*item))
        .map(|item| json!({"value": format!("--{item}")}))
        .collect();
    if !variables.is_empty() {
        findings.insert("variables".into(), json!(variables));
    }
    let fonts: Vec<Value> = most_common(&used.fonts)
        .into_iter()
        .filter(|(font, _)| !app.fonts.contains_key(*font))
        .map(|(font, count)| json!({"value": font, "count": count}))
        .collect();
    if !fonts.is_empty() {
        findings.insert("fonts".into(), json!(fonts));
    }
    for family in FAMILIES {
        let pool = app.lengths[*family].merged(&app.lengths[ANY]);
        let mut values: Vec<(f64, usize)> = used.lengths[*family].counts.values().copied().collect();
        values.sort_by(|first, second| first.0.total_cmp(&second.0).then(first.1.cmp(&second.1)));
        let missing: Vec<Value> = values
            .into_iter()
            .filter(|(value, _)| !app.has_length(family, *value) && reportable(family, *value))
            .map(|(value, count)| json!({"value": value, "count": count, "closest": pool.closest(value)}))
            .collect();
        if !missing.is_empty() {
            findings.insert(family.to_string(), json!(missing));
        }
    }
    if used.shadows > 0 && app.shadows == 0 {
        findings.insert(
            "shadows".into(),
            json!([{"value": "box-shadow", "count": used.shadows}]),
        );
    }
    let icons: Vec<Value> = used
        .icons
        .iter()
        .filter(|(library, _)| !known_icons(library, &app.icons))
        .map(|(library, count)| json!({"value": library, "count": count}))
        .collect();
    if !icons.is_empty() {
        findings.insert("icons".into(), json!(icons));
    }
    let total: usize = findings.values().filter_map(Value::as_array).map(Vec::len).sum();
    Ok(json!({
        "mockup": name,
        "app": path,
        "app_design": app.summary(),
        "mockup_uses": used.summary(),
        "findings": findings,
        "total": total,
        "note": NOTE,
    }))
}
