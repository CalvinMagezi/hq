use super::*;
use crate::tools::AgentTool;
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
use serde_json::json;

#[test]
fn truncate_output_does_not_panic_on_a_multibyte_boundary() {
    // 50 bytes of a 3-byte-per-char string lands mid-character at byte 48
    // or 49 with a raw slice — this must truncate cleanly instead of
    // panicking on a non-UTF-8-boundary slice.
    let output = "€".repeat(30); // 90 bytes, 3 bytes per '€'
    let truncated = truncate_output(&output, 50);
    assert!(truncated.starts_with("€€€€€€€€€€€€€€€€"));
    assert!(truncated.contains("truncated at 50KB"));
}

#[test]
fn truncate_output_leaves_short_output_untouched() {
    assert_eq!(truncate_output("short", 50), "short");
}

#[tokio::test]
async fn find_tool_and_grep_tool_report_read_only() {
    assert!(FindTool.is_read_only());
    assert!(GrepTool.is_read_only());
}

fn edit_tool() -> (EditTool, tempfile::TempDir) {
    let cache = FileStateCache::default();
    let history = FileHistory::default();
    let tmp = tempfile::tempdir().unwrap();
    (EditTool::new(cache, history), tmp)
}

#[tokio::test]
async fn edit_tool_refuses_to_edit_a_file_it_has_not_read() {
    let (tool, tmp) = edit_tool();
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "hello world\n").unwrap();

    let result = tool
        .execute(
            "id",
            json!({
                "file_path": path.to_string_lossy(),
                "old_string": "hello",
                "new_string": "goodbye",
            }),
        )
        .await
        .unwrap();
    let text = &result.content[0].text;
    assert!(
        text.contains("has not been read"),
        "expected a staleness error, got: {text}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello world\n");
}

#[tokio::test]
async fn edit_tool_refuses_a_no_op_edit() {
    let (tool, tmp) = edit_tool();
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "hello world\n").unwrap();
    tool.state_cache.record_read(&path);

    let result = tool
        .execute(
            "id",
            json!({
                "file_path": path.to_string_lossy(),
                "old_string": "hello",
                "new_string": "hello",
            }),
        )
        .await
        .unwrap();
    let text = &result.content[0].text;
    assert!(
        text.contains("identical"),
        "expected a no-op error, got: {text}"
    );
}

#[tokio::test]
async fn edit_tool_applies_a_valid_edit_after_a_read() {
    let (tool, tmp) = edit_tool();
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "hello world\n").unwrap();
    tool.state_cache.record_read(&path);

    let result = tool
        .execute(
            "id",
            json!({
                "file_path": path.to_string_lossy(),
                "old_string": "hello",
                "new_string": "goodbye",
            }),
        )
        .await
        .unwrap();
    let text = &result.content[0].text;
    assert!(text.contains("Successfully replaced"), "got: {text}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "goodbye world\n");
}

#[tokio::test]
async fn edit_tool_re_stales_after_a_disk_change_since_the_last_read() {
    let (tool, tmp) = edit_tool();
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "hello world\n").unwrap();
    tool.state_cache.record_read(&path);

    // A change on disk after the read, not through this tool.
    std::thread::sleep(std::time::Duration::from_millis(10));
    std::fs::write(&path, "something else entirely\n").unwrap();

    let result = tool
        .execute(
            "id",
            json!({
                "file_path": path.to_string_lossy(),
                "old_string": "hello",
                "new_string": "goodbye",
            }),
        )
        .await
        .unwrap();
    let text = &result.content[0].text;
    assert!(
        text.contains("modified on disk"),
        "expected a staleness error, got: {text}"
    );
}

#[tokio::test]
async fn read_tool_populates_the_cache_edit_tool_checks() {
    let cache = FileStateCache::default();
    let history = FileHistory::default();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "hello world\n").unwrap();

    let read_tool = ReadTool::new(cache.clone());
    read_tool
        .execute("id", json!({"file_path": path.to_string_lossy()}))
        .await
        .unwrap();

    // The same cache instance ReadTool just populated is what EditTool
    // checks — this is the load-bearing assumption behind adding
    // record_read() to ReadTool instead of bundling a swap of both tools.
    let edit_tool = EditTool::new(cache, history);
    let result = edit_tool
        .execute(
            "id",
            json!({
                "file_path": path.to_string_lossy(),
                "old_string": "hello",
                "new_string": "goodbye",
            }),
        )
        .await
        .unwrap();
    assert!(result.content[0].text.contains("Successfully replaced"));
}

const SHAPES: &str = "use std::fmt;\n\n/// A circle.\n#[derive(Debug)]\npub struct Circle {\n    r: f64,\n}\n\nimpl Circle {\n    pub fn area(&self) -> f64 {\n        3.14 * self.r * self.r\n    }\n}\n\nimpl Square {\n    pub fn area(&self) -> f64 {\n        1.0\n    }\n}\n";

async fn ran(tool: &dyn AgentTool, args: serde_json::Value) -> String {
    tool.execute("id", args).await.unwrap().content[0]
        .text
        .clone()
}

#[tokio::test]
async fn document_outline_lists_declarations_with_line_ranges_and_never_the_bodies() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("shapes.rs");
    std::fs::write(&path, SHAPES).unwrap();
    let text = ran(
        &DocumentOutlineTool,
        json!({ "file_path": path.to_string_lossy() }),
    )
    .await;
    assert!(text.contains("(rust, 19 lines, 5 declarations)"), "{text}");
    assert!(text.contains("3-7  struct Circle"), "{text}");
    assert!(text.contains("9-13  impl Circle"), "{text}");
    assert!(text.contains("10-12    fn area"), "{text}");
    assert!(!text.contains("3.14"), "{text}");
    assert!(DocumentOutlineTool.is_read_only());
}

#[tokio::test]
async fn document_outline_says_so_for_unsupported_missing_and_broken_files() {
    let tmp = tempfile::tempdir().unwrap();
    let md = tmp.path().join("notes.md");
    std::fs::write(&md, "# hi\n").unwrap();
    let text = ran(
        &DocumentOutlineTool,
        json!({ "file_path": md.to_string_lossy() }),
    )
    .await;
    assert!(
        text.contains("not supported") && text.contains("read_file"),
        "{text}"
    );
    let text = ran(
        &DocumentOutlineTool,
        json!({ "file_path": "/nonexistent/a.rs" }),
    )
    .await;
    assert!(text.contains("File not found"), "{text}");
    let broken = tmp.path().join("b.rs");
    std::fs::write(&broken, "fn good() {}\nfn bad( {\n").unwrap();
    let text = ran(
        &DocumentOutlineTool,
        json!({ "file_path": broken.to_string_lossy() }),
    )
    .await;
    assert!(
        text.contains("syntax errors") && text.contains("fn good"),
        "{text}"
    );
}

#[tokio::test]
async fn read_symbol_returns_exactly_the_declaration_with_its_numbered_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("shapes.rs");
    std::fs::write(&path, SHAPES).unwrap();
    let tool = ReadSymbolTool::new(FileStateCache::default());
    let text = ran(
        &tool,
        json!({ "file_path": path.to_string_lossy(), "symbol": "Circle" }),
    )
    .await;
    // The struct's doc comment and attribute come with it; the impl is its own match.
    assert!(
        text.contains(
            "     3\t/// A circle.\n     4\t#[derive(Debug)]\n     5\tpub struct Circle {"
        ),
        "{text}"
    );
    assert!(text.contains("     7\t}\n"), "{text}");
    assert!(!text.contains("Square"), "{text}");

    let one = ran(
        &tool,
        json!({ "file_path": path.to_string_lossy(), "symbol": "Square.area" }),
    )
    .await;
    assert!(
        one.contains("(lines 16-18)") && one.contains("1.0") && !one.contains("3.14"),
        "{one}"
    );
    let both = ran(
        &tool,
        json!({ "file_path": path.to_string_lossy(), "symbol": "area" }),
    )
    .await;
    assert!(both.contains("3.14") && both.contains("1.0"), "{both}");

    let none = ran(
        &tool,
        json!({ "file_path": path.to_string_lossy(), "symbol": "Triangle" }),
    )
    .await;
    assert!(
        none.contains("No symbol `Triangle`") && none.contains("document_outline"),
        "{none}"
    );
    assert!(
        tool.execute("id", json!({ "file_path": path.to_string_lossy() }))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn read_symbol_counts_as_a_read_for_edit_file() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("shapes.rs");
    std::fs::write(&path, SHAPES).unwrap();
    let cache = FileStateCache::default();
    let reader = ReadSymbolTool::new(cache.clone());
    ran(
        &reader,
        json!({ "file_path": path.to_string_lossy(), "symbol": "Circle" }),
    )
    .await;
    let editor = EditTool::new(cache, FileHistory::default());
    let text = ran(
        &editor,
        json!({
            "file_path": path.to_string_lossy(),
            "old_string": "3.14 * self.r * self.r",
            "new_string": "std::f64::consts::PI * self.r * self.r",
        }),
    )
    .await;
    assert!(!text.contains("has not been read"), "{text}");
}
