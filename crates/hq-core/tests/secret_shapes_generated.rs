//! The paste guard on web and phone reads its key shapes from `hq_core::redact`. This test writes
//! the two generated files, or fails when they are not what the lists say.
//!
//! Regenerate with `HQ_WRITE_SHAPES=1 cargo test -p hq-core --test secret_shapes_generated`.

use hq_core::redact::{BOT_TOKEN_SHAPE, KEY_SHAPES, PASTE_SHAPES};
use std::path::PathBuf;

const HEADER: &str = "// Generated from crates/hq-core/src/redact.rs. Do not edit. Regenerate with:\n\
// HQ_WRITE_SHAPES=1 cargo test -p hq-core --test secret_shapes_generated\n";

fn shapes() -> impl Iterator<Item = &'static str> {
    KEY_SHAPES.into_iter().chain(PASTE_SHAPES)
}

fn typescript() -> String {
    let keys: String = shapes().map(|p| format!("  /{p}/,\n")).collect();
    format!(
        "{HEADER}\nexport const KEY_SHAPES: RegExp[] = [\n{keys}]\n\n\
         /** Three dot-separated runs. A match counts only when both outer runs hold a digit and a capital. */\n\
         export const BOT_TOKEN_SHAPE = /{BOT_TOKEN_SHAPE}/\n"
    )
}

fn kotlin() -> String {
    let keys: String = shapes()
        .map(|p| format!("        Regex(\"\"\"{p}\"\"\"),\n"))
        .collect();
    format!(
        "{HEADER}\npackage example.hq.spike.ui.chat\n\n\
         internal object SecretShapes {{\n    val keys = listOf(\n{keys}    )\n\n    \
         /** Three dot-separated runs. A match counts only when both outer runs hold a digit and a capital. */\n    \
         val botToken = Regex(\"\"\"{BOT_TOKEN_SHAPE}\"\"\")\n}}\n"
    )
}

#[test]
fn the_apps_have_the_current_key_shapes() {
    for shape in shapes().chain([BOT_TOKEN_SHAPE]) {
        assert!(
            !shape.contains(['/', '$']) && !shape.contains("(?i)") && !shape.contains("(?s)"),
            "{shape} does not read the same in JavaScript and Kotlin"
        );
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let write = std::env::var_os("HQ_WRITE_SHAPES").is_some();
    for (path, expected) in [
        ("apps/hq-web/src/lib/secretShapes.gen.ts", typescript()),
        (
            "apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/SecretShapes.gen.kt",
            kotlin(),
        ),
    ] {
        let file = root.join(path);
        if write {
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
