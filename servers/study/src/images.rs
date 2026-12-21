use serde_json::{Value, json};
use web::url::quote_plus;

const KIND_QUERIES: &[(&str, &[&str])] = &[
    ("photo", &["{s} photo", "{s} high resolution photograph"]),
    ("diagram", &["{s} diagram", "{s} labeled diagram", "{s} schematic"]),
    ("illustration", &["{s} illustration", "{s} drawing"]),
    ("map", &["{s} map", "{s} location map"]),
    ("portrait", &["{s} portrait", "{s} headshot"]),
    ("logo", &["{s} logo", "{s} logo transparent"]),
];
const BASE_QUERIES: &[&str] = &["{s}", "{s} public domain", "{s} creative commons"];

fn providers(query: &str) -> Value {
    let q = quote_plus(query);
    json!([
        {
            "name": "Wikimedia Commons",
            "search": format!("https://commons.wikimedia.org/w/index.php?search={q}&title=Special:MediaSearch&type=image"),
            "api": format!("https://commons.wikimedia.org/w/api.php?action=query&generator=search&gsrnamespace=6&gsrsearch={q}&prop=imageinfo&iiprop=url|extmetadata&format=json"),
            "license": "public domain and Creative Commons; credit CC BY and CC BY-SA",
        },
        {
            "name": "Openverse",
            "search": format!("https://openverse.org/search?q={q}"),
            "api": format!("https://api.openverse.org/v1/images/?q={q}"),
            "license": "CC and public domain; filter with license_type",
        },
        {
            "name": "Google Images (reusable)",
            "search": format!("https://www.google.com/search?tbm=isch&tbs=il:cl&q={q}"),
            "license": "filtered to Creative Commons; verify on the source page",
        },
        {
            "name": "Flickr Commons",
            "search": format!("https://www.flickr.com/search/?text={q}&license=9%2C10"),
            "license": "public domain and no known copyright restrictions",
        },
    ])
}

pub fn image_search(subject: &str, kind: &str) -> Value {
    let stripped = compat::py_strip(subject);
    let name = if stripped.is_empty() { "subject" } else { stripped };
    let kind = compat::py_strip(kind).to_lowercase();
    let extra = KIND_QUERIES
        .iter()
        .find(|(key, _)| *key == kind)
        .map_or(&[][..], |(_, queries)| *queries);
    let mut queries: Vec<String> = Vec::new();
    for template in BASE_QUERIES.iter().chain(extra) {
        let query = template.replace("{s}", name);
        if !queries.contains(&query) {
            queries.push(query);
        }
    }
    json!({
        "subject": name,
        "kind": if kind.is_empty() { None } else { Some(kind) },
        "decision": "The user asked to search, so pull from the free sources below. Generate with AI only if the user explicitly asked to generate an image or to use AI.",
        "queries": queries,
        "providers": providers(name),
        "look_for": [
            "A license that allows your use: public domain and CC0 are free; CC BY and CC BY-SA need credit.",
            "The full-resolution original from the file page, not a thumbnail or a watermarked preview.",
            "An image that clearly matches the subject and the figure's purpose.",
            "The author, title, source URL and license, to store with the figure.",
        ],
        "license": [
            "Public domain and CC0: use freely, no attribution required.",
            "CC BY and CC BY-SA: allowed with credit (author, title, source, license); SA keeps the same license.",
            "Check NonCommercial (NC) and NoDerivs (ND) terms before reusing.",
            "Unsplash, Pexels and Pixabay: free under their own license; crediting is polite.",
        ],
        "ai_generation": {
            "when": "only when the user explicitly asks to generate an image or to use AI",
            "tool": "Pollinations (free, no key): https://image.pollinations.ai/prompt/<text>",
            "note": "disclose that a figure is AI-generated when honesty about the source matters.",
        },
        "workflow": [
            "Run a query on a free provider with your host web search, or fetch the API URL.",
            "Open the file page, confirm the license, and take the full-resolution original.",
            "Record the credit (author, title, source, license) in the caption or reference library.",
            "Generate with AI only if the user explicitly asked for it.",
        ],
        "note": "This brief does not fetch images; it says where to search and what to check. Use your host web tools (search/fetch) to pull the actual files.",
    })
}
