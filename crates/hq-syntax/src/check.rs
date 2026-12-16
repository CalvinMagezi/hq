//! The pre-push syntax gate: `ERROR` and `MISSING` nodes of a tree-sitter parse, as diagnostics
//! a coder can act on.

use crate::lang::Lang;
use tree_sitter::Node;

/// Most diagnostics kept for one file; the first few are what a fix starts from.
const MAX_PER_FILE: usize = 10;
/// Most diagnostics in one report, over every file.
const MAX_TOTAL: usize = 30;
const MAX_SNIPPET_CHARS: usize = 200;
const MAX_TOKEN_CHARS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticKind {
    /// Text the grammar could not fit anywhere.
    Error,
    /// A token the grammar expected and the parser inserted to recover (a closing brace, say).
    Missing,
}

/// One place a file does not parse. Lines and columns count from 1; columns count characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub message: String,
    /// The source line the problem starts on.
    pub snippet: String,
}

/// The diagnostics of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiagnostics {
    pub path: String,
    pub language: Lang,
    pub diagnostics: Vec<Diagnostic>,
}

/// Checks one file. Empty for valid syntax, for an unsupported extension, and for a file the
/// parser could not finish in time (a limit of the check, not a finding about the file).
pub fn check(path: &str, src: &[u8]) -> Vec<Diagnostic> {
    let Some(lang) = Lang::from_path(path) else {
        return Vec::new();
    };
    // Helm-style templates are not YAML until rendered.
    if lang == Lang::Yaml && src.windows(2).any(|w| w == b"{{") {
        return Vec::new();
    }
    let Some(tree) = lang.parse(src) else {
        return Vec::new();
    };
    let root = tree.root_node();
    if !root.has_error() {
        return Vec::new();
    }
    let mut found = Vec::new();
    // Depth first, in source order, without recursion: a hostile file can nest very deeply.
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if found.len() >= MAX_PER_FILE {
            break;
        }
        if node.is_missing() {
            found.push(diagnostic(DiagnosticKind::Missing, node, src));
        } else if node.is_error() {
            found.push(diagnostic(DiagnosticKind::Error, node, src));
        } else if node.has_error() {
            let mut cursor = node.walk();
            let children: Vec<Node> = node.children(&mut cursor).collect();
            stack.extend(children.into_iter().rev());
        }
    }
    found
}

/// Checks every file given as `(path, content)`. Files with nothing to report are left out, so an
/// empty result means the whole set may be pushed.
pub fn check_files<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Vec<FileDiagnostics> {
    let mut out = Vec::new();
    let mut total = 0;
    for (path, src) in files {
        let Some(language) = Lang::from_path(path) else {
            continue;
        };
        let mut diagnostics = check(path, src);
        if diagnostics.is_empty() {
            continue;
        }
        diagnostics.truncate(MAX_TOTAL.saturating_sub(total).max(1));
        total += diagnostics.len();
        out.push(FileDiagnostics {
            path: path.to_string(),
            language,
            diagnostics,
        });
    }
    out
}

/// The report a coder is given: one block per problem, with the line it starts on.
pub fn render(files: &[FileDiagnostics]) -> String {
    let mut out = String::new();
    for file in files {
        for d in &file.diagnostics {
            out.push_str(&format!(
                "{}:{}:{}: {}\n",
                file.path, d.line, d.column, d.message
            ));
            let gutter = format!("{:>5} | ", d.line);
            out.push_str(&format!("{gutter}{}\n", d.snippet));
            out.push_str(&format!(
                "{}^\n",
                " ".repeat(gutter.chars().count() + d.column.saturating_sub(1))
            ));
        }
    }
    out
}

fn diagnostic(kind: DiagnosticKind, node: Node, src: &[u8]) -> Diagnostic {
    let start = node.start_position();
    let end = node.end_position();
    let line_text = line_at(src, start.row);
    let message = match kind {
        DiagnosticKind::Missing => format!("syntax error: missing `{}`", node.kind()),
        DiagnosticKind::Error => {
            let text = String::from_utf8_lossy(&src[node.start_byte()..node.end_byte()]);
            let token = text.trim();
            if !token.is_empty()
                && !token.contains('\n')
                && token.chars().count() <= MAX_TOKEN_CHARS
            {
                format!("syntax error: unexpected `{token}`")
            } else {
                "syntax error: this text does not parse".to_string()
            }
        }
    };
    Diagnostic {
        kind,
        line: start.row + 1,
        column: char_column(&line_text, start.column),
        end_line: end.row + 1,
        end_column: char_column(&line_at(src, end.row), end.column),
        message,
        snippet: line_text
            .trim_end()
            .chars()
            .take(MAX_SNIPPET_CHARS)
            .collect(),
    }
}

fn line_at(src: &[u8], row: usize) -> String {
    let line = src.split(|b| *b == b'\n').nth(row).unwrap_or_default();
    String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned()
}

/// A 1-based character column for tree-sitter's byte column.
fn char_column(line: &str, byte_column: usize) -> usize {
    let mut end = byte_column.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line[..end].chars().count() + 1
}
