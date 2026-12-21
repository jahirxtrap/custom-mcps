use compat::{py_str, truthy};
use serde_json::{Value, json};

use crate::grammar::grammar_check;
use crate::text::{burstiness, writing_check};

pub fn final_check(text: &str, language: &str) -> Result<Value, String> {
    let writing = writing_check(text);
    let rhythm = burstiness(text);
    let grammar = grammar_check(text, language)?;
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
    Ok(json!({"summary": summary, "writing": writing, "burstiness": rhythm, "grammar": grammar}))
}
