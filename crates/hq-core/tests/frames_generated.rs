//! The web and phone read the chat socket through types generated from `hq_core::frames`. This test
//! writes the two generated files, or fails when they are not what the frames say.
//!
//! Regenerate with `HQ_WRITE_FRAMES=1 cargo test -p hq-core --test frames_generated`.

use hq_core::frames::{FRAME_SHAPES, FrameShape, ServerFrame};
use std::path::PathBuf;

const HEADER: &str = "// Generated from crates/hq-core/src/frames.rs. Do not edit. Regenerate with:\n\
// HQ_WRITE_FRAMES=1 cargo test -p hq-core --test frames_generated\n";

/// A Rust field type, as each app reads it.
struct Kind {
    typescript: &'static str,
    kotlin: &'static str,
    /// The Kotlin expression that reads the field; `{}` stands for the key.
    read: &'static str,
    /// Whether the field may be missing from a frame.
    optional: bool,
}

fn kind(rust: &str) -> Kind {
    let (typescript, kotlin, read, optional) = match rust {
        "String" => ("string", "String", r#"o.optString("{}")"#, false),
        "Option<String>" => ("string", "String?", r#"o.optStringOrNull("{}")"#, true),
        "bool" => ("boolean", "Boolean", r#"o.optBoolean("{}", false)"#, false),
        "Option<bool>" => ("boolean", "Boolean", r#"o.optBoolean("{}", false)"#, true),
        "u32" | "u64" => ("number", "Long", r#"o.optLong("{}", 0)"#, false),
        "Option<u32>" => (
            "number",
            "Long?",
            r#"if (o.isNull("{}")) null else o.optLong("{}")"#,
            true,
        ),
        "Option<f64>" => (
            "number",
            "Double?",
            r#"if (o.isNull("{}")) null else o.optDouble("{}")"#,
            true,
        ),
        "Value" => ("unknown", "JSONObject?", r#"o.optJSONObject("{}")"#, true),
        "Vec<String>" => (
            "string[]",
            "List<String>",
            r#"o.optJSONArray("{}").texts()"#,
            false,
        ),
        "Vec<Value>" => ("unknown[]", "JSONArray?", r#"o.optJSONArray("{}")"#, false),
        other => panic!("teach tests/frames_generated.rs the field type {other}"),
    };
    Kind {
        typescript,
        kotlin,
        read,
        optional,
    }
}

fn kind_of(rust: &str) -> Kind {
    kind(&rust.replace(' ', ""))
}

fn camel(name: &str) -> String {
    let mut parts = name.split('_');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    out
}

fn typescript() -> String {
    let interfaces: String = FRAME_SHAPES
        .iter()
        .map(|FrameShape { name, wire, fields }| {
            let fields: String = fields
                .iter()
                .map(|(field, rust)| {
                    let kind = kind_of(rust);
                    let mark = if kind.optional { "?" } else { "" };
                    format!("  {field}{mark}: {}\n", kind.typescript)
                })
                .collect();
            format!("export interface {name}Frame {{\n  type: '{wire}'\n{fields}}}\n\n")
        })
        .collect();
    let union: String = FRAME_SHAPES
        .iter()
        .map(|f| format!("  | {}Frame\n", f.name))
        .collect();
    let types: String = FRAME_SHAPES
        .iter()
        .map(|f| format!("  '{}',\n", f.wire))
        .collect();
    format!(
        "{HEADER}\n{interfaces}export type ServerFrame =\n{union}\n\
         export const SERVER_FRAME_TYPES = [\n{types}] as const satisfies readonly ServerFrame['type'][]\n"
    )
}

fn kotlin() -> String {
    let classes: String = FRAME_SHAPES
        .iter()
        .map(|FrameShape { name, fields, .. }| {
            let fields = fields
                .iter()
                .map(|(field, rust)| format!("val {}: {}", camel(field), kind_of(rust).kotlin))
                .collect::<Vec<_>>()
                .join(", ");
            format!("    data class {name}({fields}) : ServerFrame\n")
        })
        .collect();
    let arms: String = FRAME_SHAPES
        .iter()
        .map(|FrameShape { name, wire, fields }| {
            let reads = fields
                .iter()
                .map(|(field, rust)| kind_of(rust).read.replace("{}", field))
                .collect::<Vec<_>>()
                .join(", ");
            format!("            \"{wire}\" -> {name}({reads})\n")
        })
        .collect();
    format!(
        "{HEADER}\npackage example.hq.spike.data\n\n\
         import org.json.JSONArray\nimport org.json.JSONObject\n\n\
         /** One frame of the chat socket. */\n\
         internal sealed interface ServerFrame {{\n{classes}\n    companion object {{\n        \
         /** Null for a frame that is not declared with the others. */\n        \
         fun parse(o: JSONObject): ServerFrame? = when (o.optString(\"type\")) {{\n{arms}            \
         else -> null\n        }}\n\n        \
         private fun JSONArray?.texts(): List<String> = if (this == null) emptyList() else (0 until length()).map {{ optString(it) }}\n    \
         }}\n}}\n"
    )
}

#[test]
fn the_apps_have_the_current_frames() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let write = std::env::var_os("HQ_WRITE_FRAMES").is_some();
    for (path, expected) in [
        ("apps/hq-web/src/gen/serverFrames.gen.ts", typescript()),
        (
            "apps/android/app/src/main/kotlin/example/hq/spike/data/ServerFrame.gen.kt",
            kotlin(),
        ),
    ] {
        let file = root.join(path);
        if write {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).expect("make the folder");
            }
            std::fs::write(&file, &expected).expect("write the generated file");
        }
        // Windows checkouts may carry CRLF.
        let actual = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert_eq!(
            actual, expected,
            "{path} is out of date, see the top of this test"
        );
    }
}

#[test]
fn a_frame_names_its_type_and_leaves_out_what_it_has_no_value_for() {
    let frame = hq_core::frames::TurnEnd {
        thread_id: Some("t".into()),
        for_owner: Some(false),
        ..Default::default()
    };
    assert_eq!(
        ServerFrame::from(frame).json(),
        serde_json::json!({"type": "turn_end", "thread_id": "t", "for_owner": false})
    );
}
