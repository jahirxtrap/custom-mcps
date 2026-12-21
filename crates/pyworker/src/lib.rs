use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const ROOT_VAR: &str = "PLUGIN_ROOT";
const CONSTRAINTS: &str = "constraints.txt";
const PACKAGE_DIR: &str = "worker";
const PYTHON: &str = ">=3.11";

pub enum Answer {
    Done(Value),
    Raised { kind: String, message: String },
}

fn root() -> Result<PathBuf, String> {
    env::var_os(ROOT_VAR)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| format!("{ROOT_VAR} is not set: it names the plugin folder that holds its Python part"))
}

fn last_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    compat::splitlines(&text)
        .into_iter()
        .rev()
        .map(compat::py_strip)
        .find(|line| !line.is_empty())
        .unwrap_or("no output")
        .to_string()
}

pub fn call(module: &str, task: &str, args: Value) -> Result<Answer, String> {
    let root = root()?;
    let mut child = Command::new("uv")
        .args(["run", "--no-project", "--python", PYTHON, "--with-requirements"])
        .arg(root.join(CONSTRAINTS))
        .args(["python", "-m", module])
        .env("PYTHONPATH", root.join(PACKAGE_DIR))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start uv for the Python part: {error}"))?;
    let request = json!({"task": task, "args": args}).to_string();
    child
        .stdin
        .take()
        .ok_or("the Python part has no stdin")?
        .write_all(request.as_bytes())
        .map_err(|error| format!("could not reach the Python part: {error}"))?;
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    let answer: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| format!("the Python part failed: {}", last_line(&output.stderr)))?;
    Ok(match answer.get("error") {
        Some(message) => Answer::Raised {
            kind: compat::py_str(&answer["type"]),
            message: compat::py_str(message),
        },
        None => Answer::Done(answer["result"].clone()),
    })
}

pub fn run(module: &str, task: &str, args: Value) -> Result<Value, String> {
    match call(module, task, args)? {
        Answer::Done(result) => Ok(result),
        Answer::Raised { message, .. } => Err(message),
    }
}
