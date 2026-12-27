//! Headless local MCP front end. All engineering state lives in rattle-core types.
mod faces;
mod files;
mod jobs;
mod protocol;
mod results;
mod schema;
mod studies;
mod view;

use std::path::PathBuf;

use clap::Parser;
use serde_json::{json, Value};

#[derive(Parser)]
#[command(version, about = "Rattle FEA local stdio MCP server")]
struct Args {
    /// Existing authorized directory. Repeat for more roots. Relative paths use the first root.
    #[arg(long, alias = "workspace", default_value = ".")]
    root: Vec<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let workspace = files::Workspace::new(Args::parse().root)?;
    protocol::serve(studies::Server::new(workspace))
}

type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
struct Failure(Value);

impl Failure {
    fn new(code: &str, message: impl AsRef<str>, hint: &str) -> Self {
        Self(json!({"code":code, "message":short(message.as_ref(), 600), "hint":hint}))
    }

    fn invalid(message: impl AsRef<str>) -> Self {
        Self::new(
            "invalid_input",
            message,
            "Check the tool schema, field names and units.",
        )
    }

    fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0[key] = value.into();
        self
    }

    fn file(error: anyhow::Error) -> Self {
        Self::new(
            "file_error",
            format!("{error:#}"),
            "Use a regular workspace file without symlinks. Pick a new name or set overwrite.",
        )
    }
}

impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Self {
        Self::invalid(error.to_string())
    }
}

fn short(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(bytes)]
}

/// Keep the default preview small. All warnings remain available as pages.
fn add_warnings(data: &mut Value, warnings: impl Iterator<Item = impl AsRef<str>>) {
    let mut count = 0;
    let mut truncated = false;
    let mut sample = Vec::new();
    for warning in warnings {
        count += 1;
        if count <= 3 {
            let text = warning.as_ref();
            truncated |= text.len() > 160;
            sample.push(json!(short(text, 160)));
        }
    }
    data["warning_count"] = json!(count);
    data["warnings_truncated"] = json!(truncated || count > sample.len());
    data["warnings"] = Value::Array(sample);
}
