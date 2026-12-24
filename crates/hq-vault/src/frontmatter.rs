use anyhow::Result;
use std::collections::HashMap;

/// How deep a frontmatter block may nest. Real notes use two or three levels.
const MAX_DEPTH: usize = 64;
/// How many times it may repeat a value by name (`*name`). Notes do not use these at all, and each
/// repeat can multiply everything the one before it stood for.
const MAX_ALIASES: usize = 8;

/// The YAML of a note, for `gray_matter`. A note may come from anywhere (a clone, an import, a
/// shared folder), and the reader underneath neither bounds how deep a block nests nor how large it
/// grows when it repeats itself, so a block no person would write reads as no frontmatter.
pub struct NoteYaml;

impl gray_matter::engine::Engine for NoteYaml {
    fn parse(content: &str) -> gray_matter::Pod {
        if is_plain(content) {
            gray_matter::engine::YAML::parse(content)
        } else {
            gray_matter::Pod::Null
        }
    }
}

/// Whether a frontmatter block stays within [`MAX_DEPTH`] and [`MAX_ALIASES`]. Lists written in
/// brackets are not counted here, since the reader bounds those itself.
fn is_plain(yaml: &str) -> bool {
    // Marks that open a word: `&` names a value and `*` repeats it.
    let marks = |mark: char| {
        let mut before = ' ';
        let mut count = 0;
        let mut chars = yaml.chars().peekable();
        while let Some(c) = chars.next() {
            let opens = before.is_whitespace() || ",[]{}:-?\"'".contains(before);
            if c == mark && opens && chars.peek().is_some_and(|n| !n.is_whitespace()) {
                count += 1;
            }
            before = c;
        }
        count
    };
    // A repeat needs a named value; without one the stars are only emphasis in a text.
    if marks('&') > 0 && marks('*') > MAX_ALIASES {
        return false;
    }
    // The columns at which something is open: an indented line, or a `- ` or `? ` on it.
    let mut open: Vec<usize> = Vec::new();
    for line in yaml.split(['\n', '\r']) {
        let body = line.trim_start_matches([' ', '\t']);
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let mut column = line.len() - body.len();
        open.retain(|c| *c < column);
        open.push(column);
        let mut rest = body;
        while let Some(after) = rest.strip_prefix(['-', '?'])
            && after.starts_with([' ', '\t'])
        {
            let inner = after.trim_start_matches([' ', '\t']);
            column += rest.len() - inner.len();
            open.push(column);
            rest = inner;
            if open.len() > MAX_DEPTH {
                return false;
            }
        }
        if open.len() > MAX_DEPTH {
            return false;
        }
    }
    true
}

/// Parse a markdown file into frontmatter + content body.
pub(crate) fn parse(raw: &str) -> Result<(HashMap<String, serde_yaml::Value>, String)> {
    let matter = gray_matter::Matter::<NoteYaml>::new();
    let result = matter.parse(raw);
    if !is_plain(&result.matter) {
        // Kept in the body, so a tool that reads this note and writes it back loses nothing.
        return Ok((HashMap::new(), raw.to_string()));
    }

    let frontmatter: HashMap<String, serde_yaml::Value> = match result.data {
        Some(gray_matter::Pod::Hash(map)) => {
            let mut fm = HashMap::new();
            for (k, v) in map {
                fm.insert(k, pod_to_yaml_value(&v));
            }
            fm
        }
        _ => HashMap::new(),
    };

    Ok((frontmatter, result.content))
}

/// Serialize frontmatter + content back to a markdown string. YAML quoting is the serializer's, so
/// a title with a colon in it still reads back as one value. The keys come out in one fixed order
/// (`title`, `created`, `updated`, then the rest alphabetically) so the same note always writes the
/// same bytes. Use [`serialize_over`] when the note already exists: it keeps what the file had.
pub fn serialize(
    frontmatter: &HashMap<String, serde_yaml::Value>,
    content: &str,
) -> Result<String> {
    if frontmatter.is_empty() {
        return Ok(content.to_string());
    }
    let mut yaml = String::new();
    for key in ordered_keys(frontmatter.keys()) {
        yaml.push_str(&entry_yaml(key, &frontmatter[key])?);
    }
    Ok(format!("---\n{}---\n\n{}", yaml, content))
}

/// The keys of a frontmatter map in the order new keys are written: the three every note has first
/// (`title`, `created`, `updated`), then the rest alphabetically.
fn ordered_keys<'a>(keys: impl Iterator<Item = &'a String>) -> Vec<&'a String> {
    const FIRST: [&str; 3] = ["title", "created", "updated"];
    let mut keys: Vec<&String> = keys.collect();
    keys.sort_by(|a, b| {
        let rank = |k: &String| FIRST.iter().position(|f| f == k).unwrap_or(FIRST.len());
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    keys
}

/// One `key: value` entry as YAML text ending in a newline (more lines for a list or a map).
fn entry_yaml(key: &str, value: &serde_yaml::Value) -> Result<String> {
    let mut one = serde_yaml::Mapping::new();
    one.insert(serde_yaml::Value::String(key.to_string()), value.clone());
    Ok(serde_yaml::to_string(&one)?)
}

/// Like [`serialize`], for a note that is being rewritten: `original` is the file as it is now.
///
/// What the file had stays as it was, byte for byte: the order of its keys, the comments above
/// them, how a list was written. Only the keys whose value differs from `frontmatter` are
/// rewritten, a key missing from `frontmatter` is removed, and a new key is added after the
/// last one. A hand-edited note therefore keeps its shape through a tool's read, change and write.
///
/// When the original frontmatter is not a plain block of `key: value` entries (a flow-style map,
/// say), or the result would not read back as `frontmatter`, this falls back to [`serialize`].
pub fn serialize_over(
    original: &str,
    frontmatter: &HashMap<String, serde_yaml::Value>,
    content: &str,
) -> Result<String> {
    if let Some(yaml) = patch_original(original, frontmatter) {
        return Ok(format!("---\n{yaml}---\n\n{content}"));
    }
    serialize(frontmatter, content)
}

/// One top-level entry of a frontmatter block: the comment and blank lines above it, then the key
/// line and everything indented under it. `key` is `None` for lines after the last entry.
struct Block {
    key: Option<String>,
    text: String,
    /// How many bytes of `text` are the comment and blank lines above the entry.
    lead: usize,
}

/// The key of a top-level `key: value` line, or `None` when the line is something else.
fn key_of(line: &str) -> Option<String> {
    let line = line.trim_end();
    if let Some(quote) = line.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let rest = &line[1..];
        let end = rest.find(quote)?;
        let after = rest[end + 1..].trim_start();
        return (after.starts_with(':')).then(|| rest[..end].to_string());
    }
    if line.starts_with(['[', '{', '?', '&', '*', '|', '>', '!', '%', '@', '`']) {
        return None;
    }
    let at = if line.ends_with(':') {
        line.len() - 1
    } else {
        line.find(": ")?
    };
    let key = line[..at].trim_end();
    (!key.is_empty()).then(|| key.to_string())
}

fn split_blocks(yaml: &str) -> Option<Vec<Block>> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut pending = String::new();
    for line in yaml.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare.trim().is_empty() || bare.starts_with('#') {
            pending.push_str(line);
        } else if bare.starts_with([' ', '\t']) || bare == "-" || bare.starts_with("- ") {
            // Under the entry above: its value, or a list written without indentation.
            let last = blocks.last_mut()?;
            last.text.push_str(&pending);
            pending.clear();
            last.text.push_str(line);
        } else {
            let key = key_of(bare)?;
            let lead = pending.len();
            let mut text = std::mem::take(&mut pending);
            text.push_str(line);
            blocks.push(Block {
                key: Some(key),
                text,
                lead,
            });
        }
    }
    if !pending.is_empty() {
        blocks.push(Block {
            key: None,
            text: pending,
            lead: 0,
        });
    }
    Some(blocks)
}

/// The frontmatter text of `original` with `frontmatter` applied, or `None` when it cannot be done
/// without risking the result.
fn patch_original(
    original: &str,
    frontmatter: &HashMap<String, serde_yaml::Value>,
) -> Option<String> {
    let (yaml, _) = hq_core::frontmatter_utils::split_frontmatter(original.trim_start());
    let yaml = yaml?;
    let (old, _) = parse(original.trim_start()).ok()?;
    let mut blocks = split_blocks(yaml)?;
    let mut out = String::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut trailer = String::new();
    for block in blocks.drain(..) {
        let Some(key) = block.key.clone() else {
            trailer = block.text;
            continue;
        };
        seen.insert(key.clone());
        match (frontmatter.get(&key), old.get(&key)) {
            (Some(new), Some(was)) if new == was => out.push_str(&block.text),
            (Some(new), _) => {
                out.push_str(&block.text[..block.lead]);
                out.push_str(&entry_yaml(&key, new).ok()?);
            }
            // The file has it and the new map does not: removed on purpose.
            (None, Some(_)) => {}
            // Something the reader did not understand as an entry: leave it alone.
            (None, None) => out.push_str(&block.text),
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let mut fresh: Vec<&String> = frontmatter.keys().filter(|k| !seen.contains(*k)).collect();
    fresh = ordered_keys(fresh.into_iter());
    for key in fresh {
        out.push_str(&entry_yaml(key, &frontmatter[key]).ok()?);
    }
    out.push_str(&trailer);
    if out.trim().is_empty() {
        return None;
    }
    // Whatever was done above, the result has to read back as the map that was asked for.
    let (back, _) = parse(&format!("---\n{out}---\n")).ok()?;
    (back == *frontmatter).then_some(out)
}

/// A note once a frontmatter block at the start of its content is merged into its own. A block
/// left in the body is a second frontmatter whose tags are never real tags. `title` wins over the
/// block's title when it is not empty; `tags` are added to the block's.
pub struct MergedNote {
    pub frontmatter: std::collections::HashMap<String, serde_yaml::Value>,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
}

pub fn merge_leading_frontmatter(title: String, content: &str, tags: Vec<String>) -> MergedNote {
    let (mut frontmatter, body) =
        match hq_core::frontmatter_utils::split_frontmatter(content.trim_start()) {
            (Some(yaml), body) => match serde_yaml::from_str::<
                std::collections::HashMap<String, serde_yaml::Value>,
            >(yaml)
            {
                Ok(map) => (map, body.trim_start_matches(['\r', '\n']).to_string()),
                Err(_) => (std::collections::HashMap::new(), content.to_string()),
            },
            (None, _) => (std::collections::HashMap::new(), content.to_string()),
        };
    let title = if title.is_empty() {
        frontmatter
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_default()
    } else {
        title
    };
    frontmatter.insert("title".into(), serde_yaml::Value::String(title.clone()));

    let mut all_tags = yaml_tags(frontmatter.get("tags"));
    for tag in tags {
        if !all_tags.contains(&tag) {
            all_tags.push(tag);
        }
    }
    if !all_tags.is_empty() {
        let list = all_tags
            .iter()
            .cloned()
            .map(serde_yaml::Value::String)
            .collect();
        frontmatter.insert("tags".into(), serde_yaml::Value::Sequence(list));
    }
    MergedNote {
        frontmatter,
        title,
        content: body,
        tags: all_tags,
    }
}

/// Whether the properties pin the note: `pinned: true`, or `yes`.
pub fn is_pinned(fm: &HashMap<String, serde_yaml::Value>) -> bool {
    is_yes(fm.get("pinned"))
}

/// Whether a note's own frontmatter pins it. Text that merely contains the words, in the body, a
/// quoted mail or a code block, does not.
pub fn pins_itself(raw: &str) -> bool {
    raw.contains("pinned") && parse(raw).is_ok_and(|(fm, _)| is_pinned(&fm))
}

/// A property a person set to `true` or `yes`, quoted or not. YAML reads a bare `yes` as text.
pub fn is_yes(value: Option<&serde_yaml::Value>) -> bool {
    match value {
        Some(serde_yaml::Value::Bool(b)) => *b,
        Some(serde_yaml::Value::String(s)) => {
            s.eq_ignore_ascii_case("yes") || s.eq_ignore_ascii_case("true")
        }
        _ => false,
    }
}

/// Tags from a frontmatter value: a list, or one comma-separated string. A tag that is a number
/// (`2026`) is still a tag.
pub fn yaml_tags(value: Option<&serde_yaml::Value>) -> Vec<String> {
    match value {
        Some(serde_yaml::Value::Sequence(items)) => items
            .iter()
            .filter_map(|v| match v {
                serde_yaml::Value::String(s) => Some(s.clone()),
                serde_yaml::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        Some(serde_yaml::Value::Number(n)) => vec![n.to_string()],
        Some(serde_yaml::Value::String(s)) => s
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

pub fn pod_to_yaml_value(pod: &gray_matter::Pod) -> serde_yaml::Value {
    match pod {
        gray_matter::Pod::String(s) => serde_yaml::Value::String(s.clone()),
        gray_matter::Pod::Integer(i) => serde_yaml::Value::Number(serde_yaml::Number::from(*i)),
        gray_matter::Pod::Float(f) => serde_yaml::Value::Number(serde_yaml::Number::from(*f)),
        gray_matter::Pod::Boolean(b) => serde_yaml::Value::Bool(*b),
        gray_matter::Pod::Null => serde_yaml::Value::Null,
        gray_matter::Pod::Array(arr) => {
            serde_yaml::Value::Sequence(arr.iter().map(pod_to_yaml_value).collect())
        }
        gray_matter::Pod::Hash(map) => {
            let mapping: serde_yaml::Mapping = map
                .iter()
                .map(|(k, v)| (serde_yaml::Value::String(k.clone()), pod_to_yaml_value(v)))
                .collect();
            serde_yaml::Value::Mapping(mapping)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_read_from_a_list_or_one_line_and_yes_means_yes() {
        let value = |text: &str| serde_yaml::from_str::<serde_yaml::Value>(text).unwrap();
        assert_eq!(yaml_tags(Some(&value("[rent, 2026]"))), ["rent", "2026"]);
        assert_eq!(yaml_tags(Some(&value("rent, water"))), ["rent", "water"]);
        assert_eq!(yaml_tags(Some(&value("2026"))), ["2026"]);
        assert!(yaml_tags(None).is_empty());
        for yes in ["true", "yes", "'True'"] {
            assert!(is_yes(Some(&value(yes))), "{yes}");
        }
        for no in ["false", "no", "1", "[yes]"] {
            assert!(!is_yes(Some(&value(no))), "{no}");
        }
    }

    #[test]
    fn parse_frontmatter_and_content() {
        let raw =
            "---\ntitle: Hello World\ntags:\n  - rust\n  - hq\n---\n\n# Hello\n\nThis is content.";
        let (fm, content) = parse(raw).unwrap();
        assert_eq!(
            fm.get("title").unwrap(),
            &serde_yaml::Value::String("Hello World".to_string())
        );
        assert!(content.contains("# Hello"));
    }

    #[test]
    fn parse_no_frontmatter() {
        let raw = "# Just markdown\n\nNo frontmatter here.";
        let (fm, content) = parse(raw).unwrap();
        assert!(fm.is_empty());
        assert!(content.contains("# Just markdown"));
    }

    const HAND_WRITTEN: &str = "---\n# kept by hand\nzeta: last alphabetically\ntitle: Plan\nreview_by: 2027-01-31\ntags:\n- one\n- two\naudience: private # not for drafts\n---\n\nBody.\n";

    fn frontmatter_of(raw: &str) -> String {
        hq_core::frontmatter_utils::split_frontmatter(raw)
            .0
            .unwrap()
            .to_string()
    }

    #[test]
    fn a_rewrite_with_the_same_properties_keeps_every_byte_of_them() {
        let (fm, _) = parse(HAND_WRITTEN).unwrap();
        let out = serialize_over(HAND_WRITTEN, &fm, "New body.\n").unwrap();
        assert_eq!(frontmatter_of(&out), frontmatter_of(HAND_WRITTEN));
        assert!(out.ends_with("New body.\n"));
    }

    #[test]
    fn one_changed_property_changes_only_its_own_lines() {
        let (mut fm, _) = parse(HAND_WRITTEN).unwrap();
        fm.insert("title".into(), "Plan v2".into());
        let out = serialize_over(HAND_WRITTEN, &fm, "x").unwrap();
        let want = frontmatter_of(HAND_WRITTEN).replace("title: Plan\n", "title: Plan v2\n");
        assert_eq!(frontmatter_of(&out), want);
    }

    #[test]
    fn a_removed_property_goes_and_a_new_one_follows_the_last() {
        let (mut fm, _) = parse(HAND_WRITTEN).unwrap();
        fm.remove("review_by");
        fm.insert("status".into(), "current".into());
        let out = serialize_over(HAND_WRITTEN, &fm, "x").unwrap();
        let got = frontmatter_of(&out);
        assert!(!got.contains("review_by"), "{got}");
        assert!(got.starts_with("# kept by hand\nzeta:"), "{got}");
        assert!(
            got.contains("- one\n- two\n"),
            "list kept as written: {got}"
        );
        assert!(got.ends_with("status: current\n"), "{got}");
        assert_eq!(parse(&out).unwrap().0, fm);
    }

    #[test]
    fn a_flow_style_original_falls_back_to_a_plain_rewrite() {
        let raw = "---\n{title: Plan, status: draft}\n---\n\nBody\n";
        let (mut fm, _) = parse(raw).unwrap();
        fm.insert("status".into(), "done".into());
        let out = serialize_over(raw, &fm, "Body\n").unwrap();
        assert_eq!(parse(&out).unwrap().0, fm);
    }

    #[test]
    fn new_notes_write_the_same_bytes_every_time_with_title_first() {
        let mut fm = HashMap::new();
        for key in ["zeta", "alpha", "updated", "title", "created", "mid"] {
            fm.insert(key.to_string(), serde_yaml::Value::String("v".into()));
        }
        let first = serialize(&fm, "b").unwrap();
        for _ in 0..20 {
            assert_eq!(serialize(&fm, "b").unwrap(), first);
        }
        let keys: Vec<&str> = frontmatter_of(&first)
            .lines()
            .map(|l| l.split(':').next().unwrap().to_string())
            .map(|k| &*Box::leak(k.into_boxed_str()))
            .collect();
        assert_eq!(
            keys,
            ["title", "created", "updated", "alpha", "mid", "zeta"]
        );
    }

    #[test]
    fn a_block_that_grows_or_nests_without_end_is_not_read_as_properties() {
        // Each row repeats the one before it nine times: 9^9 values from a few hundred bytes.
        let mut grows = String::from("---\na0: &a0 [x, x, x]\n");
        for i in 1..9 {
            let again = vec![format!("*a{}", i - 1); 9].join(", ");
            grows.push_str(&format!("a{i}: &a{i} [{again}]\n"));
        }
        grows.push_str("---\nhello\n");
        let dashes = format!("---\na:\n {}x\n---\nhello\n", "- ".repeat(50_000));
        let returns = format!("---\na:\r {}x\n---\nhello\n", "- ".repeat(50_000));
        let mut maps = String::from("---\n");
        for i in 0..200 {
            maps.push_str(&format!("{}a:\n", " ".repeat(i)));
        }
        maps.push_str("---\nhello\n");
        for note in [grows, dashes, returns, maps] {
            let (fm, body) = parse(&note).unwrap();
            assert!(fm.is_empty(), "{}", &note[..40]);
            assert_eq!(body, note, "nothing of the note is lost");
        }
    }

    #[test]
    fn ordinary_blocks_keep_their_properties() {
        let deep = "---\ntags:\n  - one\n  - two\nplan:\n  steps:\n    - name: a\n      with:\n        x: 1\n\
                    note: \"*this* and *that* and *more* and *more* and *so* *on* *and* *on* *yes*\"\n\
                    ---\nhello\n";
        let (fm, body) = parse(deep).unwrap();
        assert_eq!(fm.len(), 3);
        assert_eq!(body, "hello");
        let (fm, _) = parse("---\nshared: &s [1, 2]\nagain: *s\n---\nhello\n").unwrap();
        assert_eq!(fm["again"], fm["shared"]);
    }

    #[test]
    fn roundtrip() {
        let mut fm = HashMap::new();
        fm.insert(
            "title".to_string(),
            serde_yaml::Value::String("Test".to_string()),
        );
        let content = "# Test\n\nBody text.";
        let serialized = serialize(&fm, content).unwrap();
        let (fm2, content2) = parse(&serialized).unwrap();
        assert_eq!(fm2.get("title"), fm.get("title"));
        assert!(content2.contains("Body text."));
    }
}
