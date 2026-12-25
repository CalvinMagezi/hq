//! Arguments of a tool that also travel as headers (`x-mcp-header` in its schema), so whatever
//! stands in front of the server can route a call without reading it.

use std::collections::HashSet;

use anyhow::{Result, anyhow};
use reqwest::header::{HeaderName, HeaderValue};
use serde_json::Value;

use super::wire::encoded;

const MARK: &str = "x-mcp-header";
/// JavaScript's safe range, which the specification holds whole numbers to.
const MAX_WHOLE: i64 = (1 << 53) - 1;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ParamHeader {
    name: HeaderName,
    /// Where the value is in the arguments.
    path: Vec<String>,
}

impl ParamHeader {
    /// The header for these arguments; none when they leave the value out.
    pub fn of(&self, args: &Value) -> Result<Option<(HeaderName, HeaderValue)>> {
        let mut v = args;
        for key in &self.path {
            match v.get(key) {
                Some(next) => v = next,
                None => return Ok(None),
            }
        }
        let text = match v {
            Value::Null => return Ok(None),
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n)
                if n.as_i64()
                    .is_some_and(|n| (-MAX_WHOLE..=MAX_WHOLE).contains(&n)) =>
            {
                n.to_string()
            }
            _ => {
                return Err(anyhow!(
                    "`{}` is text, a whole number or true/false",
                    self.path.join(".")
                ));
            }
        };
        Ok(Some((self.name.clone(), header_value(&text)?)))
    }
}

pub(super) fn header_value(text: &str) -> Result<HeaderValue> {
    HeaderValue::from_str(&encoded(text)).map_err(|_| anyhow!("that cannot go in a header"))
}

/// The marked arguments of a tool's schema, or why the tool must be left out.
pub(super) fn headers_of(schema: &Value) -> std::result::Result<Vec<ParamHeader>, &'static str> {
    let mut found = Vec::new();
    walk(schema, &mut Vec::new(), true, &mut found)?;
    let mut names = HashSet::new();
    if !found.iter().all(|h| names.insert(h.name.clone())) {
        return Err("two arguments share a header");
    }
    Ok(found)
}

fn walk(
    schema: &Value,
    path: &mut Vec<String>,
    // Reached through `properties` only, so its value has one place in the arguments.
    direct: bool,
    found: &mut Vec<ParamHeader>,
) -> std::result::Result<(), &'static str> {
    let Some(schema) = schema.as_object() else {
        return Ok(());
    };
    if let Some(mark) = schema.get(MARK) {
        let kind = schema.get("type").and_then(Value::as_str).unwrap_or("");
        if !direct || path.is_empty() || !matches!(kind, "string" | "integer" | "boolean") {
            return Err("a header is asked for where none can come from");
        }
        let name = mark
            .as_str()
            .filter(|n| !n.is_empty())
            .and_then(|n| HeaderName::try_from(format!("Mcp-Param-{n}")).ok())
            .ok_or("a header's name is not one")?;
        found.push(ParamHeader {
            name,
            path: path.clone(),
        });
    }
    for (key, v) in schema {
        match key.as_str() {
            "properties" => {
                for (name, child) in v.as_object().into_iter().flatten() {
                    path.push(name.clone());
                    walk(child, path, direct, found)?;
                    path.pop();
                }
            }
            // Values, not schemas.
            "default" | "const" | "enum" | "examples" => {}
            "$defs" | "definitions" | "patternProperties" | "dependentSchemas" => {
                for child in v.as_object().into_iter().flatten().map(|(_, c)| c) {
                    walk(child, path, false, found)?;
                }
            }
            _ => match v {
                Value::Array(all) => {
                    for child in all {
                        walk(child, path, false, found)?;
                    }
                }
                child => walk(child, path, false, found)?,
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn marked_arguments_become_headers() {
        let schema = json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "at": {"type": "object", "properties": {"n": {"type": "integer", "x-mcp-header": "N"}}},
            "x-mcp-header": {"type": "string"},
            "free": {"type": "string", "default": {"x-mcp-header": 1}},
        }});
        let all = headers_of(&schema).unwrap();
        assert_eq!(all.len(), 2);
        let args = json!({"region": "Größe", "at": {"n": 42}, "free": "x"});
        let mut got: Vec<_> = all
            .iter()
            .map(|h| h.of(&args).unwrap().unwrap())
            .map(|(n, v)| format!("{n}: {}", v.to_str().unwrap()))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                "mcp-param-n: 42",
                "mcp-param-region: =?base64?R3LDtsOfZQ==?="
            ]
        );
        assert!(
            all.iter()
                .all(|h| h.of(&json!({"region": null})).unwrap().is_none())
        );
        assert!(all.iter().any(|h| h.of(&json!({"region": [1]})).is_err()));
    }

    #[test]
    fn a_tool_that_marks_them_wrongly_is_left_out() {
        let bad = [
            json!({"properties": {"a": {"type": "number", "x-mcp-header": "A"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "a\r\nb"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "A"},
                                  "b": {"type": "string", "x-mcp-header": "a"}}}),
            json!({"properties": {"a": {"type": "array", "items": {"type": "string", "x-mcp-header": "A"}}}}),
            json!({"anyOf": [{"properties": {"a": {"type": "string", "x-mcp-header": "A"}}}]}),
            json!({"type": "string", "x-mcp-header": "A"}),
        ];
        for schema in bad {
            assert!(headers_of(&schema).is_err(), "{schema}");
        }
        assert!(headers_of(&Value::Null).unwrap().is_empty());
    }
}
