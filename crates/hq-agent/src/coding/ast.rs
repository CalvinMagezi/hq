//! `document_outline` and `read_symbol`: look at a source file by its declarations instead of
//! reading it whole. Both sit on `hq-syntax` (tree-sitter), so they know no language by name.

use std::path::Path;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use hq_syntax::{Outline, OutlineError};
use serde_json::{Value, json};

use crate::tools::AgentTool;

use super::{MAX_OUTPUT_BYTES, text_result, truncate_output};
use hq_tools_coding::file_edit::FileStateCache;

/// Larger files are not parsed here; `read_file` with offset and limit still reaches them.
const MAX_PARSE_BYTES: u64 = 4 * 1024 * 1024;
/// Declarations `read_symbol` prints for one query, so a name that matches everywhere stays small.
const MAX_MATCHES: usize = 8;

fn file_path(args: &Value) -> Result<&str> {
    args.get("file_path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: file_path"))
}

/// Parses `file_path`, or says in words why it cannot.
async fn load(file_path: &str) -> Result<std::result::Result<(Vec<u8>, Outline), String>> {
    let path = Path::new(file_path);
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return Ok(Err(format!("File not found: {file_path}")));
    };
    if !meta.is_file() {
        return Ok(Err(format!("Not a file: {file_path}. Use list_dir.")));
    }
    if meta.len() > MAX_PARSE_BYTES {
        return Ok(Err(format!(
            "{file_path} is {} KB, too large to outline. Use grep, then read_file with offset and limit.",
            meta.len() / 1024
        )));
    }
    let bytes = tokio::fs::read(path).await?;
    let name = file_path.to_string();
    let parsed = tokio::task::spawn_blocking(move || {
        let outline = hq_syntax::outline(&name, &bytes);
        (bytes, outline)
    })
    .await?;
    Ok(match parsed {
        (bytes, Ok(outline)) => Ok((bytes, outline)),
        (_, Err(OutlineError::Unsupported)) => Err(format!(
            "No outline for {file_path}: its language is not supported. Use read_file."
        )),
        (_, Err(OutlineError::Unparsed)) => Err(format!(
            "{file_path} could not be parsed in time. Use grep and read_file."
        )),
    })
}

/// The declarations of one file, with their line ranges.
pub struct DocumentOutlineTool;

#[async_trait]
impl AgentTool for DocumentOutlineTool {
    fn name(&self) -> &str {
        "document_outline"
    }

    fn description(&self) -> &str {
        concat!(
            "Lists the declarations of a source or data file with their line ranges, without ",
            "reading the file: classes, functions, methods, types, constants (or the keys and ",
            "tables of JSON, YAML and TOML). Supports Dart, TypeScript, JavaScript, Rust, ",
            "Python, Kotlin, JSON, YAML and TOML.\n\n",
            "Use it first on a large file, then read_symbol or read_file with offset and limit ",
            "for the part you need. file_path must be an absolute path.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["file_path"],
            "properties": {
                "file_path": {
                    "type": "string",
                    "description": "Absolute path to the file to outline"
                }
            }
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let path = file_path(&args)?;
        let (bytes, outline) = match load(path).await? {
            Ok(loaded) => loaded,
            Err(words) => return Ok(text_result(words)),
        };
        Ok(text_result(truncate_output(
            &render_outline(path, &bytes, &outline),
            MAX_OUTPUT_BYTES,
        )))
    }
}

fn render_outline(path: &str, bytes: &[u8], outline: &Outline) -> String {
    let total = bytes.split(|b| *b == b'\n').count() - usize::from(bytes.ends_with(b"\n"));
    let mut out = format!(
        "{path} ({}, {total} lines, {} declarations)\n",
        outline.language.name(),
        outline.symbols.len()
    );
    if outline.has_errors {
        out.push_str("The file has syntax errors, so this outline may be missing declarations.\n");
    }
    if outline.symbols.is_empty() {
        out.push_str("No declarations found.\n");
    }
    for s in &outline.symbols {
        let lines = match s.start_line == s.end_line {
            true => s.start_line.to_string(),
            false => format!("{}-{}", s.start_line, s.end_line),
        };
        out.push_str(&format!(
            "{lines:>11}  {}{} {}\n",
            "  ".repeat(s.depth),
            s.kind,
            s.name
        ));
    }
    if outline.truncated {
        out.push_str("... the outline was cut short; use grep for the rest.\n");
    }
    out
}

/// One declaration's own lines, found by name.
pub struct ReadSymbolTool {
    pub state_cache: FileStateCache,
}

impl ReadSymbolTool {
    pub fn new(state_cache: FileStateCache) -> Self {
        Self { state_cache }
    }
}

#[async_trait]
impl AgentTool for ReadSymbolTool {
    fn name(&self) -> &str {
        "read_symbol"
    }

    fn description(&self) -> &str {
        concat!(
            "Reads one declaration of a source file by name, with line numbers (cat -n format), ",
            "including its doc comment, attributes and decorators. Use it instead of read_file ",
            "when you know what you want from a large file; document_outline lists the names.\n\n",
            "symbol is a name (`area`) or a path to one (`Circle.area`, `Circle::area`). Every ",
            "match is returned: overloads, or the same name in two impl blocks. file_path must be ",
            "an absolute path.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["file_path", "symbol"],
            "properties": {
                "file_path": {
                    "type": "string",
                    "description": "Absolute path to the file"
                },
                "symbol": {
                    "type": "string",
                    "description": "Name of the declaration, or Parent.name"
                }
            }
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let path = file_path(&args)?;
        let query = args
            .get("symbol")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: symbol"))?;
        let (bytes, outline) = match load(path).await? {
            Ok(loaded) => loaded,
            Err(words) => return Ok(text_result(words)),
        };
        // The read counts for edit_file's staleness check, like read_file.
        self.state_cache.record_read(Path::new(path));
        let found = outline.find(query);
        if found.is_empty() {
            let mut words = format!("No symbol `{query}` in {path}. Try document_outline.");
            if outline.has_errors {
                words.push_str(
                    " The file has syntax errors, so it may be missing from the outline.",
                );
            }
            return Ok(text_result(words));
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let mut out = String::new();
        for s in found.iter().take(MAX_MATCHES) {
            out.push_str(&format!(
                "{path}: {} {} (lines {}-{})\n",
                s.kind, s.name, s.start_line, s.end_line
            ));
            let end = s.end_line.min(lines.len());
            for n in s.start_line..=end {
                out.push_str(&format!("{n:>6}\t{}\n", lines[n - 1]));
            }
            out.push('\n');
        }
        if found.len() > MAX_MATCHES {
            out.push_str(&format!(
                "... {} more matches; name the parent (Parent.{query}) to narrow.\n",
                found.len() - MAX_MATCHES
            ));
        }
        Ok(text_result(truncate_output(&out, MAX_OUTPUT_BYTES)))
    }
}
