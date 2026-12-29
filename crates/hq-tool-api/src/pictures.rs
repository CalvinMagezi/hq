//! How a tool hands the model a picture.
//!
//! A tool returns JSON. One that wants its caller to see a picture puts the picture's file in an
//! array under [`KEY`]; the session adapter lifts that key out of the text and attaches the files
//! to the tool result as pictures (`ToolResultContent::image`). Only the tools in [`TOOLS`] and the
//! owner's connected tools may do it; a connected server's own keys are removed before HQ adds any,
//! so a server cannot make HQ read a local file and send it to the model.

use std::path::PathBuf;

use serde_json::Value;

/// The key a picture-returning tool puts its files under. A top-level key of the result object.
pub const KEY: &str = "_hq_pictures";

/// The tools that may return pictures.
pub const TOOLS: &[&str] = &[
    "look_at_image",
    "office_check",
    "host_file",
    "canvas_look",
    "office_part",
    "pdf_form",
    "pdf_sign",
    "browser",
    "helper_browser",
    "computer_screen",
    "e2e",
    "test_browser",
];

/// The picture files `tool` returned in `value`, taken out of it so they are not printed as text.
/// Empty, and `value` untouched, for a tool that may not return pictures.
pub fn take(tool: &str, value: &mut Value) -> Vec<PathBuf> {
    // A connected tool's key is HQ's own: whatever the server put there is removed on the way in
    // (`hq_tools_web::remote_mcp`), and HQ adds the pictures it saved from the answer.
    if !TOOLS.contains(&tool) && crate::connected::server_of(tool).is_none() {
        return Vec::new();
    }
    let Some(Value::Array(files)) = value.as_object_mut().and_then(|o| o.remove(KEY)) else {
        return Vec::new();
    };
    files
        .iter()
        .filter_map(Value::as_str)
        .map(PathBuf::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_picture_tool_gives_up_its_files_and_the_key_leaves_the_text() {
        let mut v = json!({"ok": true, "_hq_pictures": ["/tmp/a.png", 7, "/tmp/b.png"]});
        let got = take("look_at_image", &mut v);
        assert_eq!(
            got,
            [PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b.png")]
        );
        assert_eq!(v, json!({"ok": true}));
    }

    #[test]
    fn any_other_tool_keeps_its_output_as_it_is() {
        let mut v = json!({"_hq_pictures": ["/etc/passwd.png"]});
        assert!(take("remote_server_tool", &mut v).is_empty());
        assert!(v.get(KEY).is_some());
    }
}
