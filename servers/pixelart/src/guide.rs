use serde_json::{Value, json};

pub const COLOR_LIMITS: &[(i64, (i64, i64))] = &[(8, (4, 6)), (16, (8, 12)), (32, (12, 16)), (64, (16, 32))];

const HARD_RULES: &[&str] = &[
    "Readable silhouette first; design so it reads at 1x.",
    "Hard edges, NO anti-aliasing: every pixel is fully opaque or fully transparent.",
    "Limited palette per sprite, hue-shifted ramps: cooler/darker shadows, warmer/lighter highlights.",
    "One consistent light source, top-left (~45 degrees).",
    "A dark 1px outline, 8-connected, drawn last.",
    "No floating pixels: content stays wrapped by its own border.",
];

const SILHOUETTE: &[&str] = &[
    "Silhouette test: fill the whole sprite with one solid color. Is it still recognizable? \
    Can you tell front from back and read the pose? If not, fix the shape before adding detail.",
    "Lock the silhouette first; internal detail only earns its place once the outline reads.",
    "Readable shape beats internal detail every time: detail that vanishes at 1x is wasted pixels.",
];

const SIZES: &[&str] = &[
    "8x8: items, bullets, tiny props.",
    "16x16: classic icons and props -- the clarity sweet spot.",
    "32x32: characters and detailed sprites (modern standard).",
    "64x64: large enemies, bosses, portraits.",
    "Chibi proportions: head ~50% of height. Realistic proportions: head ~1/6 to 1/8 of height.",
];

const LIGHT: &[&str] = &[
    "Commit to one light direction (top-left ~45deg) and keep it across the whole set.",
    "Highlights on top surfaces and faces toward the light; midtones on the sides; \
    shadows on bottom surfaces and faces away from the light.",
    "Hue-shift while shading: push shadows toward cool (blue/purple), highlights toward warm \
    (yellow/orange). Just darkening the same hue looks flat.",
    "A small cast shadow under an object grounds it.",
];

const RAMP_NOTES: &[&str] = &[
    "skin: narrow warm ramp; shadows warm, highlights never reach pure white.",
    "hair: subtle sheen, lift toward white only ~5-11%.",
    "clothing/armor/props: wide hue-shifted ramp so volume reads.",
    "Color variants from one sprite: draw NEUTRAL grayscale (no hue) and recolor via tint; \
    a baked hue makes the tint muddy.",
];

const OUTLINE_GOTCHAS: &[&str] = &[
    "The outline cannot draw past the canvas edge: keep content >=1px away from every border, \
    or the border will be incomplete on that side.",
    "A 1px diagonal stroke gets visually doubled by the 8-connected outline: keep diagonal cores thin.",
];

const OUTLINE_EXCEPTIONS: &[&str] = &[
    "Overlays mounted on top of another sprite: NO outer outline (it grows the silhouette 1px). \
    Use inner-rim edge darkening instead.",
    "Composed/mounted figures: NO inner-rim (it creates neck/waist seams). Use shading for volume.",
    "Standalone blobs / distinct parts: inner-rim is fine.",
];

const OUTLINE_STYLES: &[&str] = &[
    "none: softer, painted look -- best for larger or atmospheric sprites.",
    "selective: outline only the outer edge -- clean and readable, a solid default.",
    "full: outline every edge including internal -- bold, cartoon, high visibility.",
    "colored: outline in the darkest shade of the adjacent color (not pure black) -- soft, integrated.",
    "Pick one style and keep 1px weight consistent across a set; mixed weights look amateur.",
];

const DITHERING: &[&str] = &[
    "For a gradient inside a limited palette, use ORDERED dithering (checkerboard / 25% / diagonal), \
    never random noise -- noise looks messy at pixel scale.",
    "Prefer one more ramp step over heavy dithering when the color budget allows it.",
];

const ANTIPATTERNS: &[&str] = &[
    "Pillow shading: darkening all edges uniformly (looks inflated, no light direction).",
    "Detail invisible at 1x.",
    "Non-integer scaling (always scale by whole numbers).",
    "Mixing pixel resolutions in one sprite.",
    "Anti-aliasing against a background color (causes halos on other backgrounds).",
];

const KIND_QUERIES: &[(&str, [&str; 3])] = &[
    (
        "character",
        [
            "{s} character reference",
            "{s} character turnaround",
            "{s} walk cycle sprite sheet",
        ],
    ),
    (
        "creature",
        [
            "{s} animal reference photo",
            "{s} side profile",
            "{s} creature concept art",
        ],
    ),
    ("item", ["{s} reference photo", "{s} game icon", "{s} item pixel art"]),
    (
        "tile",
        ["{s} seamless texture", "{s} tileset pixel art", "{s} top-down tile"],
    ),
    (
        "environment",
        [
            "{s} concept art",
            "{s} landscape reference",
            "{s} parallax background pixel art",
        ],
    ),
];
const BASE_QUERIES: [&str; 3] = ["{s} reference photo", "{s} side view", "{s} silhouette"];

pub fn color_limit(size: i64) -> (i64, i64) {
    COLOR_LIMITS
        .iter()
        .min_by_key(|(standard, _)| (standard - size).abs())
        .map_or((0, 0), |(_, limits)| *limits)
}

pub fn guide(size: i64) -> String {
    let sections: [(&str, &[&str]); 10] = [
        ("Hard rules", HARD_RULES),
        ("Silhouette first", SILHOUETTE),
        ("Sizes & proportions", SIZES),
        ("Shading & light", LIGHT),
        ("Ramps", RAMP_NOTES),
        ("Outline gotchas", OUTLINE_GOTCHAS),
        ("Outline exceptions", OUTLINE_EXCEPTIONS),
        ("Outline styles", OUTLINE_STYLES),
        ("Dithering", DITHERING),
        ("Anti-patterns", ANTIPATTERNS),
    ];
    let mut lines = vec!["# Pixel-art guide".to_string()];
    for (title, items) in sections {
        lines.push(String::new());
        lines.push(format!("## {title}"));
        lines.extend(items.iter().map(|item| format!("- {item}")));
    }
    lines.push(String::new());
    lines.push("## Color budget by size".into());
    for (standard, (low, high)) in COLOR_LIMITS {
        lines.push(format!("- {standard}x{standard}: {low}-{high} colors"));
    }
    if size > 0 {
        let (low, high) = color_limit(size);
        lines.push(String::new());
        lines.push(format!("For {size}x{size}: aim for {low}-{high} distinct colors."));
    }
    lines.extend([
        String::new(),
        "## Reference first".into(),
        "For an unfamiliar subject, call search_reference to get targeted queries and an extraction \
        checklist, then pull real references (photos and similar pixel arts) with your web tools \
        before building the spec. Optional, but it makes results much better."
            .into(),
        String::new(),
        "## Related skill".into(),
        "This server draws by data and verifies by preview. For reference-driven design, sprite-sheet \
        animation and Aseprite workflows, the pixel-art-sprites skill complements it:"
            .into(),
        "- install: npx skills add https://github.com/omer-metin/skills-for-antigravity --skill pixel-art-sprites"
            .into(),
        "- or run the setup: uv run python servers/pixelart/setup.py".into(),
        "- source: https://github.com/omer-metin/skills-for-antigravity".into(),
    ]);
    lines.join("\n")
}

pub fn reference_brief(subject: &str, size: i64, kind: &str) -> Value {
    let stripped = compat::py_strip(subject);
    let name = if stripped.is_empty() { "subject" } else { stripped };
    let kind = compat::py_strip(kind).to_lowercase();
    let pixel_query = if size != 0 {
        format!("{name} pixel art {size}x{size}")
    } else {
        format!("{name} pixel art sprite")
    };
    let extra = KIND_QUERIES
        .iter()
        .find(|(key, _)| *key == kind)
        .map_or(&[][..], |(_, queries)| &queries[..]);
    let mut queries: Vec<String> = Vec::new();
    let raw = BASE_QUERIES
        .iter()
        .chain(extra)
        .map(|query| query.replace("{s}", name))
        .chain([pixel_query, format!("{name} sprite sheet")]);
    for query in raw {
        if !queries.contains(&query) {
            queries.push(query);
        }
    }
    let budget = (size != 0).then(|| {
        let (low, high) = color_limit(size);
        json!([low, high])
    });
    json!({
        "subject": name,
        "size": if size != 0 { json!(size) } else { Value::Null },
        "kind": if kind.is_empty() { Value::Null } else { json!(kind) },
        "queries": queries,
        "look_for": [
            "Overall silhouette and the proportions that read at a glance.",
            "The one or two signature features that make it recognizable.",
            "Dominant colors plus one accent hue (hue-shift them, never copy raw photo colors).",
            "Material and form cues (matte / metal / soft) that shading must convey.",
        ],
        "translate": [
            "Block the silhouette first at the target size; readability beats detail.",
            "Pick a small palette within the size budget; build a hue-shifted ramp from base colors.",
            "At small sizes exaggerate the signature features and drop the rest.",
            "Light from a consistent top-left source, not the photo's lighting.",
        ],
        "workflow": [
            "Run the queries with your own web search; open 2-3 of the best results (one realistic \
            photo plus one or two pixel arts at a similar size).",
            "For a downloaded pixel-art reference, read it with to_grid and its colors with palette.",
            "Then build the render_sprite spec from the silhouette, palette and light you extracted.",
        ],
        "color_budget": budget,
        "note": "This brief does not fetch images; it says what to search and extract. Use your host \
        web tools (search/fetch) to pull the actual references.",
    })
}
