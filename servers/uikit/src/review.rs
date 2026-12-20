use std::path::Path;
use std::sync::LazyLock;

use serde_json::{Value, json};

use crate::pairs::source_files;
use crate::py;
use crate::re::{Regex, captures, findall, group, hit, pattern};

static MUTATION: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\b(?:useMutation|mutateAsync|use(?:Create|Update|Delete|Remove)\w*)\s*\(|\.mutate\s*\(")
});
static PENDING: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(isPending|isLoading|isSubmitting|loading|busy|pending|Spinner|Skeleton)\b"));
static HANDLER: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\b(?:onPress|onClick|onLongPress|onSelect)\s*=|^\s*(?:const|function)\s+(?:on|handle)\w*")
});
static DESTROYS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(?:\w*[Dd]elete|\w*[Rr]emove|\w*[Dd]estroy|\w*[Ww]ipe)\w*\s*\("));
static HOST_API: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\.(?:delete|remove|removeChild|removeAttribute|removeEventListener|removeAll\w*|clear)\s*\(|\b(?:URL|localStorage|sessionStorage|Reflect|Object)\.|removeAllRanges|removeListener",
    )
});
static CONFIRM: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(Confirm\w*|confirm\(|AlertDialog|areYouSure|DestructiveDialog)\b"));
static RAW_ERROR: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\{\s*(?:[\w.]*\b(?:error|err|e)\.message|String\(\s*\w*[Ee]rr\w*\s*\))"));
static JSX_TEXT: LazyLock<Regex> = LazyLock::new(|| pattern(r">\s*([A-Za-zÁÉÍÓÚÜÑáéíóúüñ][^<>{}\n]{2,80}?)\s*</"));
static TEXT_ATTR: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"\b(placeholder|label|title|alt|aria-label|accessibilityLabel)\s*=\s*"([^"]{2,80})""#));
static TYPE_LINE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^\s*(?:export\s+)?(?:type|interface)\b|^\s*\w+\??\s*:\s*\(|=>\s*\w+;?\s*$"));
static CODEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"[()\[\]{}/\\|+=*;_$@#&]|\.\w|=>|::"));
static I18N: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\bt\(\s*["'`]"#));
static WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"[A-Za-zÁÉÍÓÚÜÑáéíóúüñ]{2,}"));
const MARKUP_EXT: [&str; 5] = [".tsx", ".jsx", ".svelte", ".vue", ".html"];
const I18N_DIRS: [&str; 5] = ["i18n", "locales", "lang", "messages", "translations"];
const HITS: usize = 60;
const TEXT_LIMIT: usize = 110;
const NOTE: &str = "Evidence for a review, not a verdict: every hit is a place to look, and the file is checked as a \
whole, so a loading state or a confirmation elsewhere in it clears the line. Four of the ten heuristics leave a trace a \
parser can follow; the rest (consistency, recognition over recall, accelerators, minimalism, documentation) are read, \
not measured. Walk the hits with design_guide('heuristics') as the rubric.";

fn looks_like_copy(value: &str, phrase_only: bool) -> bool {
    if hit(&CODEY, value) {
        return false;
    }
    let words = findall(&WORD, value).len();
    if words == 0 {
        return false;
    }
    if phrase_only {
        return words > 1;
    }
    value.chars().count() > 3 && value.chars().next().is_some_and(char::is_uppercase)
}

fn signal(heuristic: &str, asks: &str, hits: &[Value]) -> Value {
    json!({
        "heuristic": heuristic,
        "asks": asks,
        "count": hits.len(),
        "hits": hits.iter().take(HITS).collect::<Vec<_>>(),
    })
}

pub fn review_context(path: &str) -> Result<Value, String> {
    let base = Path::new(path);
    let folder = base.is_dir();
    let (mut status, mut destructive, mut raw_errors, mut literals) = (vec![], vec![], vec![], vec![]);
    let mut scanned = 0;
    for file in source_files(base)? {
        let text = compat::read_text(&file)?;
        scanned += 1;
        let place = if folder {
            compat::relative_native(&file, base)
        } else {
            compat::py_path(path)
        };
        let in_i18n = py::parts(&file).iter().any(|part| I18N_DIRS.contains(&part.as_str()));
        let markup = MARKUP_EXT.contains(&py::suffix(&file).as_str());
        let (has_pending, has_confirm) = (hit(&PENDING, &text), hit(&CONFIRM, &text));
        let entry = |number: usize, text: &str| json!({"file": place, "line": number, "text": compat::clip(compat::py_strip(text), TEXT_LIMIT)});
        for (index, line) in compat::splitlines(&text).into_iter().enumerate() {
            let number = index + 1;
            let declaration = hit(&TYPE_LINE, line);
            if hit(&MUTATION, line) && !has_pending && !declaration {
                status.push(entry(number, line));
            }
            let destroys = hit(&DESTROYS, line) && !hit(&HOST_API, line);
            if destroys && hit(&HANDLER, line) && !has_confirm && !declaration {
                destructive.push(entry(number, line));
            }
            if hit(&RAW_ERROR, line) {
                raw_errors.push(entry(number, line));
            }
            if in_i18n || hit(&I18N, line) || declaration {
                continue;
            }
            if markup {
                for found in findall(&JSX_TEXT, line) {
                    if looks_like_copy(&found, true) {
                        literals.push(entry(number, &found));
                    }
                }
            }
            for found in captures(&TEXT_ATTR, line) {
                let value = group(&found, 2);
                if looks_like_copy(value, false) {
                    literals.push(entry(number, value));
                }
            }
        }
    }
    let total = status.len() + destructive.len() + raw_errors.len() + literals.len();
    Ok(json!({
        "path": compat::py_path(path),
        "scanned_files": scanned,
        "signals": {
            "status_without_feedback": signal(
                "1. Visibility of system status", "does this action tell the user it is running?", &status),
            "destructive_without_confirm": signal(
                "5. Error prevention", "is the committing action confirmed, or only reported afterwards?", &destructive),
            "raw_error_shown": signal(
                "9. Help users recognise and recover from errors",
                "is the message plain language, or the exception as it came?",
                &raw_errors,
            ),
            "text_outside_i18n": signal(
                "2. Match between the system and the real world",
                "does it speak the user's language, including enum values?",
                &literals,
            ),
        },
        "total": total,
        "note": NOTE,
    }))
}
