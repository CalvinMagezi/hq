//! How deep an XML part nests, found before anything parses it. The parser and the readers call
//! themselves once for each level, so a few kilobytes of nested tables would overflow the stack
//! and stop the whole of HQ. (`hq-suite-patch` has a check of its own: the suite's crates take
//! nothing from HQ.)

/// Most levels of elements read. A real document stays far under a hundred.
pub(super) const MAX_DEPTH: usize = 256;
/// Entities may refer to entities this many times over before the parser refuses.
const ENTITY_LEVELS: usize = 10;

/// The byte after the `>` that ends the tag or declaration at `from`; one inside quotes ends nothing.
fn tag_end(b: &[u8], from: usize) -> usize {
    let mut quote = None;
    for (i, &c) in b.iter().enumerate().skip(from) {
        match quote {
            None if c == b'>' => return i + 1,
            None if matches!(c, b'"' | b'\'') => quote = Some(c),
            Some(q) if q == c => quote = None,
            _ => {}
        }
    }
    b.len()
}

/// Whether elements nest deeper than [`MAX_DEPTH`], counting what the file's own entities can
/// add. A plain scan, so it cannot itself overflow.
pub(super) fn too_deep(xml: &str) -> bool {
    let (own, entities) = depths(xml, true);
    own + entities * ENTITY_LEVELS > MAX_DEPTH
}

/// The deepest nesting of the text itself and, when `declares`, of the value of any one entity
/// it declares.
fn depths(xml: &str, declares: bool) -> (usize, usize) {
    let b = xml.as_bytes();
    let after = |from: usize, end: &str| {
        xml[from..]
            .find(end)
            .map_or(b.len(), |i| from + i + end.len())
    };
    let (mut depth, mut deepest, mut entities) = (0usize, 0, 0);
    let mut i = 0;
    while let Some(at) = xml[i..].find('<') {
        i += at;
        let rest = &b[i..];
        i = if rest.starts_with(b"<!--") {
            after(i + 4, "-->")
        } else if rest.starts_with(b"<![CDATA[") {
            after(i + 9, "]]>")
        } else if rest.starts_with(b"<?") {
            after(i + 2, "?>")
        } else if rest.starts_with(b"<!DOCTYPE") {
            // Its declarations are read one by one.
            i + 9
        } else if declares && rest.starts_with(b"<!ENTITY") {
            let end = tag_end(b, i);
            // Past the declaration's own `<`, what is left holds only the value's tags.
            entities = entities.max(depths(&xml[i + 1..end], false).0);
            end
        } else if rest.starts_with(b"<!") {
            tag_end(b, i)
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            after(i + 2, ">")
        } else {
            let end = tag_end(b, i);
            if !b[i..end].ends_with(b"/>") {
                depth += 1;
                deepest = deepest.max(depth);
            }
            end
        };
    }
    (deepest, entities)
}

#[cfg(test)]
mod tests {
    use super::{MAX_DEPTH, too_deep};

    fn depths(xml: &str) -> (usize, usize) {
        super::depths(xml, true)
    }

    #[test]
    fn only_open_elements_count() {
        assert_eq!(depths("<a><b/><c></c></a>"), (2, 0));
        assert_eq!(
            depths("<?xml version='1.0'?><!-- <x><x> --><a><![CDATA[<y><y>]]></a>"),
            (1, 0)
        );
        assert_eq!(depths(r#"<a t=">"><b t='<c><c>'/></a>"#), (1, 0));
        assert!(!too_deep(&"<a>".repeat(MAX_DEPTH)));
        assert!(too_deep(&"<a>".repeat(MAX_DEPTH + 1)));
        // Cut short anywhere, it still ends.
        for cut in [
            "<",
            "<!--",
            "<a b=\"",
            "</",
            "<!ENTITY a \"<b>",
            "<!DOCTYPE",
        ] {
            assert!(!too_deep(cut), "{cut}");
        }
        assert!(!too_deep(&"<!ENTITY ".repeat(200_000)));
    }

    #[test]
    fn what_an_entity_holds_counts_once_for_each_level_it_can_be_used_at() {
        let doc = |n: usize| {
            format!(
                "<!DOCTYPE r [<!ENTITY e \"{}{}\">]><r>&e;</r>",
                "<a>".repeat(n),
                "</a>".repeat(n)
            )
        };
        assert_eq!(depths(&doc(3)), (1, 3));
        assert!(!too_deep(&doc(20)));
        assert!(too_deep(&doc(40)));
        // Plain characters, the usual use of an entity, add nothing.
        assert_eq!(
            depths("<!DOCTYPE r [<!ENTITY e '&#233;'>]><r>&e;</r>"),
            (1, 0)
        );
    }
}
