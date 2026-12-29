//! `hq_show`: a 3D model from the canvas as a view the owner can turn, inside the chat that asked
//! (MCP Apps: a tool that names a `ui://` page, which the chat draws in a sealed frame).
//!
//! It is `canvas_look` under a name of its own, because a chat ties a page to a tool, not to the
//! arguments of one. Every check a `canvas_look` call meets, this one meets.

use rmcp::model::{Tool, ToolAnnotations};
use serde_json::{Map, Value, json};

use crate::reach::Reach;

pub const SHOW_TOOL: &str = "hq_show";
/// The tool it runs.
pub const BEHIND: &str = "canvas_look";
pub const VIEWER_URI: &str = "ui://hq/model-viewer.html";
const MIME: &str = "text/html;profile=mcp-app";
const VIEWER: &str = include_str!("../assets/model-viewer.html");

/// The argument the gateway sets, after a caller's own `_hq_` keys are gone, to ask for the
/// model's triangles; and the key the tool answers with.
pub(crate) const VIEW_KEY: &str = "_hq_view";
/// Where the triangles travel in the result: `_meta` reaches the page and not the model.
const META_KEY: &str = "hq/view";

/// Whether this caller may look at canvases, which is what showing one takes.
pub fn available(
    registry: &hq_tool_api::registry::ToolRegistry,
    allowed: Option<&[&str]>,
    reach: &Reach,
) -> bool {
    registry.get(BEHIND).is_some() && reach.has(allowed, BEHIND)
}

pub(crate) fn tool() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "The canvas note that holds the <model>, vault-relative." },
            "board": { "type": "string", "description": "The board, by name or id, when the note holds several." }
        },
        "required": ["path"]
    });
    let mut tool = Tool::new(
        SHOW_TOOL,
        "Show the person a 3D object from HQ as a view they can turn, right in this chat. Call it \
         after drawing or changing a <model> with the `canvas` tool (run through hq_write; action \
         `help` gives the markup), and whenever they ask to see one. Where the chat cannot show a \
         view, you get a still picture and the note's path to give them.",
        rmcp::model::object(schema),
    )
    .annotate(
        ToolAnnotations::new()
            .read_only(true)
            .destructive(false)
            .idempotent(true)
            .open_world(false),
    );
    let mut meta = rmcp::model::MetaObject::default();
    meta.0
        .insert("ui".into(), json!({ "resourceUri": VIEWER_URI }));
    tool.meta = Some(meta);
    tool
}

/// The call of [`BEHIND`] that an `hq_show` call stands for.
pub fn call_args(arguments: Option<&Map<String, Value>>) -> Map<String, Value> {
    let args: Map<String, Value> = arguments
        .into_iter()
        .flatten()
        .filter(|(k, _)| matches!(k.as_str(), "path" | "board"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Map::from_iter([
        ("tool".to_string(), json!(BEHIND)),
        ("args".to_string(), Value::Object(args)),
    ])
}

/// Takes the view out of a tool's answer: the triangles as the result's `_meta`, which the model
/// never reads, and the still picture (base64 PNG) to send back as an image.
pub(crate) fn lift(result: &mut Value) -> Option<(rmcp::model::MetaObject, Option<String>)> {
    let mut view = result.as_object_mut()?.remove(VIEW_KEY)?;
    let picture = view
        .as_object_mut()
        .and_then(|v| v.remove("picture"))
        .and_then(|p| p.as_str().map(str::to_string));
    let mut meta = rmcp::model::MetaObject::default();
    meta.0.insert(META_KEY.into(), view);
    Some((meta, picture))
}

/// The answer to `resources/list`.
pub fn resources(shown: bool) -> Value {
    let list = if shown {
        vec![json!({ "uri": VIEWER_URI, "name": "3D model viewer", "mimeType": MIME })]
    } else {
        Vec::new()
    };
    json!({ "resources": list })
}

/// The answer to `resources/read`, for the one page there is. It holds no data of anyone's.
pub fn read_resource(uri: &str) -> Option<Value> {
    (uri == VIEWER_URI).then(|| {
        json!({ "contents": [{
            "uri": VIEWER_URI,
            "mimeType": MIME,
            "text": VIEWER,
            // No `csp`: the page may reach nothing.
            "_meta": { "ui": { "prefersBorder": true } }
        }] })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_show_call_carries_only_the_path_and_board() {
        let asked =
            json!({"path": "a.md", "board": "b", "_hq_view": false, "tool": "vault_delete"});
        let got = Value::Object(call_args(asked.as_object()));
        assert_eq!(
            got,
            json!({"tool": "canvas_look", "args": {"path": "a.md", "board": "b"}})
        );
    }

    #[test]
    fn the_tool_names_the_page_that_the_server_serves() {
        let tool = serde_json::to_value(tool()).unwrap();
        let uri = tool["_meta"]["ui"]["resourceUri"].as_str().unwrap();
        let page = read_resource(uri).unwrap();
        assert_eq!(page["contents"][0]["mimeType"], MIME);
        assert!(read_resource("ui://hq/other.html").is_none());
        // The frame it runs in has no network: nothing may be fetched from outside.
        assert!(!VIEWER.contains("http://") && !VIEWER.contains("https://"));
    }

    #[test]
    fn the_triangles_stay_from_the_model_and_the_picture_goes_back_as_one() {
        let mut result = json!({
            "name": "Box",
            "_hq_view": {"mesh": "AAAA", "picture": "iVBO"},
        });
        let (meta, picture) = lift(&mut result).unwrap();
        assert_eq!(result, json!({"name": "Box"}));
        assert_eq!(meta.0[META_KEY], json!({"mesh": "AAAA"}));
        assert_eq!(picture.as_deref(), Some("iVBO"));
        assert!(lift(&mut result).is_none());
    }
}
