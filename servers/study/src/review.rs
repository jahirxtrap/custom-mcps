use std::path::Path;

use compat::{path_text, py_str, truthy};
use serde_json::{Value, json};

use crate::grammar::grammar_check;
use crate::reading::{self, Reading};
use crate::text::{burstiness, writing_check};

fn locate(value: &mut Value, reading: &Reading) {
    match value {
        Value::Object(map) => {
            let place = map
                .get("line")
                .and_then(Value::as_u64)
                .and_then(|line| reading.place(line as usize));
            if let Some(place) = place {
                map.insert("where".into(), json!(place));
            }
            map.values_mut().for_each(|inner| locate(inner, reading));
        }
        Value::Array(items) => items.iter_mut().for_each(|inner| locate(inner, reading)),
        _ => {}
    }
}

pub fn final_check(text: &str, path: &str, language: &str) -> Result<Value, String> {
    let reading = match (compat::py_strip(path), compat::py_strip(text)) {
        ("", "") => return Err("give the finished 'text', or the 'path' of the file that holds it".into()),
        ("", _) => Reading::whole(text),
        (path, _) => reading::read(Path::new(path))?,
    };
    let mut writing = writing_check(&reading.text);
    let rhythm = burstiness(&reading.text);
    let mut grammar = grammar_check(&reading.text, language)?;
    let field = |key: &str| grammar.get(key).cloned().unwrap_or(Value::Null);
    let grammar_line = if truthy(&field("available")) && grammar.get("error").is_none() {
        format!("grammar {} findings", py_str(&field("total_hits")))
    } else {
        let reason = field("reason");
        let why = if truthy(&reason) { reason } else { field("error") };
        format!("grammar not checked ({})", py_str(&why))
    };
    let summary = format!(
        "writing {}/100 with {} tells, burstiness {}/100, {grammar_line}",
        py_str(&writing["score"]),
        py_str(&writing["total_hits"]),
        py_str(&rhythm["score"])
    );
    locate(&mut writing, &reading);
    locate(&mut grammar, &reading);
    let mut report = json!({"summary": summary, "writing": writing, "burstiness": rhythm, "grammar": grammar});
    if !path.is_empty() {
        report["path"] = json!(path_text(Path::new(path)));
        report["words"] = json!(compat::py_split(&reading.text).len());
    }
    Ok(report)
}
