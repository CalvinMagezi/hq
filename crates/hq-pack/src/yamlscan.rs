//! An exact pre-parse pass over the YAML events: refuses tags and tag directives, and bounds
//! nesting depth before `serde_yaml` (whose cost grows with the square of the depth) sees the text.

use std::mem::MaybeUninit;

use unsafe_libyaml::{
    YAML_DOCUMENT_START_EVENT, YAML_MAPPING_END_EVENT, YAML_MAPPING_START_EVENT, YAML_SCALAR_EVENT,
    YAML_SEQUENCE_END_EVENT, YAML_SEQUENCE_START_EVENT, YAML_STREAM_END_EVENT, yaml_event_delete,
    yaml_event_t, yaml_parser_delete, yaml_parser_initialize, yaml_parser_parse,
    yaml_parser_set_input_string, yaml_parser_t,
};

/// Deepest mapping or sequence nesting a pack may have.
pub const MAX_DEPTH: usize = 64;

/// What the event pass found. A syntax error ends the pass as `Clean`: `serde_yaml` reports it.
#[derive(Debug, PartialEq, Eq)]
pub enum Scan {
    Clean,
    Tag,
    TooDeep,
}

/// Walk every parser event of `text`.
pub fn scan(text: &str) -> Scan {
    let mut parser = MaybeUninit::<yaml_parser_t>::uninit();
    let mut event = MaybeUninit::<yaml_event_t>::uninit();
    let mut depth = 0usize;
    let mut found = Scan::Clean;
    // SAFETY: text outlives the parser, which and every parsed event are freed once on all paths.
    unsafe {
        if yaml_parser_initialize(parser.as_mut_ptr()).fail {
            return Scan::Clean;
        }
        yaml_parser_set_input_string(parser.as_mut_ptr(), text.as_ptr(), text.len() as u64);
        while !yaml_parser_parse(parser.as_mut_ptr(), event.as_mut_ptr()).fail {
            let ev = &*event.as_ptr();
            let kind = ev.type_;
            let hit = if kind == YAML_DOCUMENT_START_EVENT {
                let d = ev.data.document_start;
                (d.tag_directives.start != d.tag_directives.end).then_some(Scan::Tag)
            } else if kind == YAML_SCALAR_EVENT {
                (!ev.data.scalar.tag.is_null()).then_some(Scan::Tag)
            } else if kind == YAML_SEQUENCE_START_EVENT || kind == YAML_MAPPING_START_EVENT {
                let tag = if kind == YAML_SEQUENCE_START_EVENT {
                    ev.data.sequence_start.tag
                } else {
                    ev.data.mapping_start.tag
                };
                depth += 1;
                if !tag.is_null() {
                    Some(Scan::Tag)
                } else {
                    (depth > MAX_DEPTH).then_some(Scan::TooDeep)
                }
            } else {
                if kind == YAML_SEQUENCE_END_EVENT || kind == YAML_MAPPING_END_EVENT {
                    depth = depth.saturating_sub(1);
                }
                None
            };
            let end = kind == YAML_STREAM_END_EVENT;
            yaml_event_delete(event.as_mut_ptr());
            if let Some(h) = hit {
                found = h;
                break;
            }
            if end {
                break;
            }
        }
        yaml_parser_delete(parser.as_mut_ptr());
    }
    found
}
