use std::sync::LazyLock;

use fancy_regex::Regex;
use serde_json::{Map, Value, json};

use crate::re::{captures, pattern};

const FILLERS: &[&str] = &[
    "en el vibrante mundo de",
    "en el panorama de",
    "en la era de",
    "en el mundo actual",
    "profundizar en",
    "en conclusion",
    "en resumen",
    "cabe destacar",
    "cabe mencionar",
    "cabe senalar",
    "cabe recalcar",
    "cabe resaltar",
    "cabe indicar",
    "cabe agregar",
    "es importante senalar",
    "es importante destacar",
    "en ultima instancia",
    "hoy en dia",
    "a dia de hoy",
    "sin lugar a dudas",
    "merece la pena destacar",
    "a lo largo de la historia",
    "desde tiempos inmemoriales",
    "in conclusion",
    "in summary",
    "it's important to note",
    "it is important to note",
    "it's worth noting",
    "it is worth noting",
    "it's worth mentioning",
    "it is worth mentioning",
    "delve into",
    "in the realm of",
    "in the world of",
    "in today's world",
    "needless to say",
    "at the end of the day",
    "when it comes to",
    "in the ever-evolving",
    "throughout history",
    "since the dawn of time",
];
const AI_VOCAB: &[&str] = &[
    "fundamental",
    "crucial",
    "pivotal",
    "robusto",
    "fomentar",
    "subrayar",
    "tapiz",
    "fascinante",
    "vibrante",
    "intrincado",
    "meticuloso",
    "primordial",
    "delve",
    "tapestry",
    "testament",
    "vibrant",
    "intricate",
    "bolster",
    "underscore",
    "leverage",
    "robust",
    "seamless",
    "showcase",
    "showcasing",
    "meticulous",
    "realm",
    "foster",
];
const VAGUE: &[&str] = &[
    "los expertos coinciden",
    "los expertos afirman",
    "estudios demuestran",
    "estudios muestran",
    "se ha observado que",
    "se ha demostrado que",
    "diversos estudios",
    "numerosos estudios",
    "segun los expertos",
    "experts agree",
    "studies show",
    "studies demonstrate",
    "research suggests",
    "research shows",
    "it has been shown",
    "it is widely known",
    "it is well known",
    "scientists believe",
];
const META: &[&str] = &[
    "como modelo de lenguaje",
    "como ia",
    "en este ensayo exploraremos",
    "en este ensayo",
    "en este trabajo exploraremos",
    "en este articulo analizaremos",
    "espero que esto ayude",
    "as an ai language model",
    "as a language model",
    "as an ai",
    "i hope this helps",
    "in this essay we will",
    "in this essay, we will",
    "in this article we will",
];
const TRANSITIONS: &[&str] = &[
    "ademas",
    "asimismo",
    "por otro lado",
    "es mas",
    "en definitiva",
    "por consiguiente",
    "en este sentido",
    "moreover",
    "furthermore",
    "additionally",
    "in addition",
    "on the other hand",
    "consequently",
    "that being said",
    "besides",
];
const HEDGES: &[&str] = &[
    "podria",
    "podrian",
    "quiza",
    "quizas",
    "tal vez",
    "en cierta medida",
    "hasta cierto punto",
    "posiblemente",
    "probablemente",
    "aparentemente",
    "might",
    "perhaps",
    "possibly",
    "arguably",
    "to some extent",
    "to a certain extent",
    "seemingly",
];
const NEGATIVE: &[&str] = &[
    r"no solo\b.{0,80}?\bsino\b",
    r"no se trata de\b.{0,80}?\bsino\b",
    r"not only\b.{0,80}?\bbut\b",
    r"it(?:'s| is) not (?:just|about|merely|only)\b.{0,80}?\bbut\b",
];
const WEIGHTS: &[(&str, i64)] = &[
    ("em_dash", 4),
    ("filler", 5),
    ("ai_vocabulary", 2),
    ("negative_parallelism", 6),
    ("vague_attribution", 6),
    ("meta_commentary", 10),
    ("chained_transitions", 3),
    ("stacked_hedging", 4),
    ("rule_of_three", 2),
    ("repeated_openings", 3),
];
const CAP: usize = 25;
const OPENING_WORDS: usize = 2;
const OPENING_RUN: usize = 3;
const SNIPPET: usize = 80;

fn fold(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            'a' => "[aáàä]".to_string(),
            'e' => "[eéèë]".to_string(),
            'i' => "[iíìï]".to_string(),
            'o' => "[oóòö]".to_string(),
            'u' => "[uúùü]".to_string(),
            'n' => "[nñ]".to_string(),
            'c' => "[cç]".to_string(),
            other => other.to_string(),
        })
        .collect()
}

fn alternatives(items: &[&str]) -> String {
    items
        .iter()
        .map(|item| fold(&fancy_regex::escape(item)))
        .collect::<Vec<_>>()
        .join("|")
}

static FILLER: LazyLock<Regex> = LazyLock::new(|| phrases(FILLERS));
static VOCAB: LazyLock<Regex> = LazyLock::new(|| words(AI_VOCAB));
static VAGUE_RE: LazyLock<Regex> = LazyLock::new(|| phrases(VAGUE));
static META_RE: LazyLock<Regex> = LazyLock::new(|| phrases(META));
static HEDGE: LazyLock<Regex> = LazyLock::new(|| words(HEDGES));
static TRANSITION: LazyLock<Regex> =
    LazyLock::new(|| pattern(&format!(r"(?im)(?:^|[.!?]\s+|\n)\s*({})\b", alternatives(TRANSITIONS))));
static NEGATIVES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    NEGATIVE
        .iter()
        .map(|source| pattern(&format!("(?is){}", fold(source))))
        .collect()
});
static TRIAD: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        "(?i){}",
        fold(r"\b[\w-]+(?:\s[\w-]+){0,2},\s[\w-]+(?:\s[\w-]+){0,2},?\s(?:y|e|and)\s[\w-]+(?:\s[\w-]+){0,2}")
    ))
});
static WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b[\w']+\b"));
static SENTENCE: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^.!?]+[.!?]*"));
static SENTENCE_BREAK: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?<=[.!?])\s+"));

fn phrases(items: &[&str]) -> Regex {
    pattern(&format!(r"(?i)(?<!\w)(?:{})(?!\w)", alternatives(items)))
}

fn words(items: &[&str]) -> Regex {
    pattern(&format!(r"(?i)\b(?:{})\b", alternatives(items)))
}

fn line_of(text: &str, position: usize) -> usize {
    text[..position].matches('\n').count() + 1
}

fn hit(text: &str, matched: &str, position: usize) -> Value {
    json!({"match": matched, "line": line_of(text, position)})
}

fn snippet(text: &str) -> String {
    compat::clip(&compat::py_split(text).join(" "), SNIPPET)
}

fn word_list(text: &str) -> Vec<String> {
    captures(&WORD, text)
        .iter()
        .filter_map(|found| found.get(0))
        .map(|m| m.as_str().to_string())
        .collect()
}

fn collect(text: &str, regex: &Regex, group: usize) -> Vec<Value> {
    captures(regex, text)
        .iter()
        .filter_map(|found| found.get(group))
        .map(|matched| hit(text, compat::py_strip(matched.as_str()), matched.start()))
        .collect()
}

fn repeated_openings(text: &str) -> Vec<Value> {
    let mut hits = Vec::new();
    let mut runs: Vec<(Vec<String>, usize, String)> = Vec::new();
    let close = |runs: &mut Vec<(Vec<String>, usize, String)>, hits: &mut Vec<Value>| {
        if runs.len() >= OPENING_RUN {
            hits.push(hit(text, &format!("{} x{}", runs[0].2, runs.len()), runs[0].1));
        }
        runs.clear();
    };
    for found in captures(&SENTENCE, text) {
        let Some(segment) = found.get(0) else { continue };
        let words = word_list(segment.as_str());
        if words.len() < OPENING_WORDS {
            close(&mut runs, &mut hits);
            continue;
        }
        let key: Vec<String> = words[..OPENING_WORDS].iter().map(|word| word.to_lowercase()).collect();
        if runs.last().is_some_and(|last| last.0 != key) {
            close(&mut runs, &mut hits);
        }
        let start = segment.start() + segment.as_str().len() - compat::py_lstrip(segment.as_str()).len();
        runs.push((key, start, words[..OPENING_WORDS].join(" ")));
    }
    close(&mut runs, &mut hits);
    hits
}

pub fn writing_check(text: &str) -> Value {
    let mut categories: Vec<(&str, Vec<Value>)> = WEIGHTS.iter().map(|(name, _)| (*name, Vec::new())).collect();
    let mut set = |name: &str, hits: Vec<Value>| {
        if let Some(entry) = categories.iter_mut().find(|(key, _)| *key == name) {
            entry.1 = hits;
        }
    };
    set(
        "em_dash",
        text.match_indices('\u{2014}')
            .map(|(index, _)| hit(text, "-", index))
            .collect(),
    );
    set("filler", collect(text, &FILLER, 0));
    set("ai_vocabulary", collect(text, &VOCAB, 0));
    set("vague_attribution", collect(text, &VAGUE_RE, 0));
    set("meta_commentary", collect(text, &META_RE, 0));
    set("chained_transitions", collect(text, &TRANSITION, 1));
    set("rule_of_three", collect(text, &TRIAD, 0));
    set("repeated_openings", repeated_openings(text));
    let negative: Vec<Value> = NEGATIVES
        .iter()
        .flat_map(|regex| captures(regex, text))
        .filter_map(|found| found.get(0).map(|m| hit(text, &snippet(m.as_str()), m.start())))
        .collect();
    set("negative_parallelism", negative);
    let hedged: Vec<Value> = captures(&SENTENCE, text)
        .iter()
        .filter_map(|found| found.get(0))
        .filter(|segment| captures(&HEDGE, segment.as_str()).len() >= 2)
        .map(|segment| hit(text, &snippet(segment.as_str()), segment.start()))
        .collect();
    set("stacked_hedging", hedged);

    let penalty: i64 = categories
        .iter()
        .map(|(name, hits)| {
            WEIGHTS
                .iter()
                .find(|(key, _)| key == name)
                .map_or(0, |(_, weight)| *weight)
                * hits.len() as i64
        })
        .sum();
    let score = (100 - penalty).max(0);
    let total: usize = categories.iter().map(|(_, hits)| hits.len()).sum();
    let nonzero = categories.iter().filter(|(_, hits)| !hits.is_empty()).count();
    let mut found = Map::new();
    for (name, hits) in &categories {
        if !hits.is_empty() {
            found.insert(
                name.to_string(),
                json!({"count": hits.len(), "hits": &hits[..hits.len().min(CAP)]}),
            );
        }
    }
    json!({
        "score": score,
        "total_hits": total,
        "wordcount": word_list(text).len(),
        "summary": format!("score {score}/100, {total} potential AI tells across {nonzero} categories"),
        "categories": found,
    })
}

pub fn split_sentences(text: &str) -> Vec<String> {
    let stripped = compat::py_strip(text);
    let mut parts = Vec::new();
    let mut cursor = 0;
    for found in captures(&SENTENCE_BREAK, stripped) {
        let Some(gap) = found.get(0) else { continue };
        parts.push(&stripped[cursor..gap.start()]);
        cursor = gap.end();
    }
    parts.push(&stripped[cursor..]);
    parts
        .into_iter()
        .filter(|part| !compat::py_strip(part).is_empty())
        .map(str::to_string)
        .collect()
}

pub fn burstiness(text: &str) -> Value {
    let lengths: Vec<usize> = split_sentences(text)
        .iter()
        .map(|sentence| word_list(sentence).len())
        .filter(|count| *count > 0)
        .collect();
    if lengths.len() < 2 {
        return json!({"sentences": lengths.len(), "score": 0, "label": "not enough sentences to measure"});
    }
    let count = lengths.len() as f64;
    let mean = lengths.iter().sum::<usize>() as f64 / count;
    let variance = lengths
        .iter()
        .map(|length| (*length as f64 - mean).powf(2.0))
        .sum::<f64>()
        / count;
    let stdev = variance.powf(0.5);
    let cv = if mean != 0.0 { stdev / mean } else { 0.0 };
    let (low, high) = (mean * 0.75, mean * 1.25);
    let uniform = lengths
        .iter()
        .filter(|length| low <= **length as f64 && **length as f64 <= high)
        .count() as f64
        / count
        * 100.0;
    let score = ((cv * 140.0).round_ties_even() as i64).clamp(0, 100);
    let label = if score < 35 {
        "uniform (reads AI-like): vary your sentence length"
    } else if score < 60 {
        "some variation"
    } else {
        "varied (human-like)"
    };
    json!({
        "sentences": lengths.len(),
        "mean_words": compat::round_to(mean, 2),
        "stdev_words": compat::round_to(stdev, 2),
        "coefficient_of_variation": compat::round_to(cv, 2),
        "uniform_pct": compat::round_to(uniform, 1),
        "shortest": lengths.iter().min(),
        "longest": lengths.iter().max(),
        "score": score,
        "label": label,
    })
}
