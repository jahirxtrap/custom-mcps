use std::collections::BTreeSet;
use std::sync::LazyLock;

use indexmap::IndexMap;
use roxmltree::{Document, Node, NodeType};

use crate::re::{Regex, hit, pattern};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const KNOWN_PREFIXES: &[(&str, &str)] = &[
    (XML_NS, "xml"),
    ("http://www.w3.org/1999/xhtml", "html"),
    ("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "rdf"),
    ("http://schemas.xmlsoap.org/wsdl/", "wsdl"),
    ("http://www.w3.org/2001/XMLSchema", "xs"),
    ("http://www.w3.org/2001/XMLSchema-instance", "xsi"),
    ("http://purl.org/dc/elements/1.1/", "dc"),
    (SVG_NS, ""),
    (XLINK_NS, "xlink"),
];
const SVG_TAGS: &[&str] = &[
    "svg",
    "g",
    "a",
    "defs",
    "symbol",
    "use",
    "path",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "rect",
    "text",
    "tspan",
    "textPath",
    "title",
    "desc",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "marker",
    "filter",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
];

static DTD: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)<!(?:DOCTYPE|ENTITY)"));

#[derive(Clone, PartialEq, Eq, Hash)]
struct Name {
    uri: Option<String>,
    local: String,
}

struct Element {
    tag: Name,
    attributes: Vec<(Name, String)>,
    text: String,
    children: Vec<Element>,
    tail: String,
}

fn name(uri: Option<&str>, local: &str) -> Name {
    Name {
        uri: uri.map(str::to_string),
        local: local.to_string(),
    }
}

fn text_run<'a>(nodes: impl Iterator<Item = Node<'a, 'a>>) -> String {
    let mut out = String::new();
    for node in nodes {
        match node.node_type() {
            NodeType::Element => break,
            NodeType::Text => out.push_str(node.text().unwrap_or_default()),
            _ => {}
        }
    }
    out
}

fn build(node: Node) -> Element {
    Element {
        tag: name(node.tag_name().namespace(), node.tag_name().name()),
        attributes: node
            .attributes()
            .map(|attribute| {
                (
                    name(attribute.namespace(), attribute.name()),
                    attribute.value().to_string(),
                )
            })
            .collect(),
        text: text_run(node.children()),
        children: node.children().filter(Node::is_element).map(build).collect(),
        tail: text_run(node.next_siblings().skip(1)),
    }
}

fn scrub(element: &mut Element, removed: &mut Vec<String>) {
    let mut kept = Vec::new();
    for mut child in std::mem::take(&mut element.children) {
        let svg = child.tag.uri.as_deref() == Some(SVG_NS) && SVG_TAGS.contains(&child.tag.local.as_str());
        if !svg {
            let local = if child.tag.local.is_empty() {
                "node"
            } else {
                &child.tag.local
            };
            removed.push(format!("<{local}>"));
            continue;
        }
        child.attributes.retain(|(key, value)| {
            let attribute = key.local.to_lowercase();
            let unsafe_link = attribute == "href" && !compat::py_strip(value).starts_with('#');
            if attribute.starts_with("on") || unsafe_link {
                removed.push(format!("{attribute}="));
                return false;
            }
            true
        });
        scrub(&mut child, removed);
        kept.push(child);
    }
    element.children = kept;
}

fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn escape_attribute(text: &str) -> String {
    escape_text(text)
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#09;")
}

struct Names {
    qnames: IndexMap<Name, String>,
    namespaces: IndexMap<String, String>,
}

impl Names {
    fn add(&mut self, qname: &Name) {
        if self.qnames.contains_key(qname) {
            return;
        }
        let Some(uri) = &qname.uri else {
            self.qnames.insert(qname.clone(), qname.local.clone());
            return;
        };
        let prefix = match self.namespaces.get(uri) {
            Some(prefix) => prefix.clone(),
            None => {
                let known = KNOWN_PREFIXES
                    .iter()
                    .find(|(known, _)| known == uri)
                    .map(|(_, prefix)| prefix.to_string());
                let prefix = known.unwrap_or_else(|| format!("ns{}", self.namespaces.len()));
                if prefix != "xml" {
                    self.namespaces.insert(uri.clone(), prefix.clone());
                }
                prefix
            }
        };
        let rendered = if prefix.is_empty() {
            qname.local.clone()
        } else {
            format!("{prefix}:{}", qname.local)
        };
        self.qnames.insert(qname.clone(), rendered);
    }

    fn collect(&mut self, element: &Element) {
        self.add(&element.tag);
        for (key, _) in &element.attributes {
            self.add(key);
        }
        for child in &element.children {
            self.collect(child);
        }
    }
}

fn serialize(element: &Element, names: &Names, declare: bool, out: &mut String) {
    let tag = &names.qnames[&element.tag];
    out.push('<');
    out.push_str(tag);
    if declare {
        let mut declared: Vec<(&String, &String)> = names.namespaces.iter().collect();
        declared.sort_by(|first, second| first.1.cmp(second.1));
        for (uri, prefix) in declared {
            let suffix = if prefix.is_empty() {
                String::new()
            } else {
                format!(":{prefix}")
            };
            out.push_str(&format!(" xmlns{suffix}=\"{}\"", escape_attribute(uri)));
        }
    }
    for (key, value) in &element.attributes {
        out.push_str(&format!(" {}=\"{}\"", names.qnames[key], escape_attribute(value)));
    }
    if element.text.is_empty() && element.children.is_empty() {
        out.push_str(" />");
    } else {
        out.push('>');
        out.push_str(&escape_text(&element.text));
        for child in &element.children {
            serialize(child, names, false, out);
        }
        out.push_str(&format!("</{tag}>"));
    }
    out.push_str(&escape_text(&element.tail));
}

fn tostring(element: &Element) -> String {
    let mut names = Names {
        qnames: IndexMap::new(),
        namespaces: IndexMap::new(),
    };
    names.collect(element);
    let mut out = String::new();
    serialize(element, &names, true, &mut out);
    out
}

fn ids(element: &Element, found: &mut BTreeSet<String>) {
    if let Some((_, id)) = element
        .attributes
        .iter()
        .find(|(key, _)| key.uri.is_none() && key.local == "id")
        && !id.is_empty()
    {
        found.insert(id.clone());
    }
    for child in &element.children {
        ids(child, found);
    }
}

fn decode(data: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(data).ok()?;
    Some(text.strip_prefix('\u{feff}').unwrap_or(text))
}

pub struct Sprite {
    pub markup: String,
    pub ids: BTreeSet<String>,
    pub removed: Vec<String>,
}

pub fn sprite_markup(data: &[u8]) -> Option<Sprite> {
    if hit(&DTD, &String::from_utf8_lossy(data)) {
        return None;
    }
    let document = Document::parse(decode(data)?).ok()?;
    let root = document.root_element();
    if root.tag_name().namespace() != Some(SVG_NS) || root.tag_name().name() != "svg" {
        return None;
    }
    let mut tree = build(root);
    let mut removed = Vec::new();
    scrub(&mut tree, &mut removed);
    let mut found = BTreeSet::new();
    ids(&tree, &mut found);
    let markup = tree.children.iter().map(tostring).collect();
    Some(Sprite {
        markup,
        ids: found,
        removed,
    })
}
