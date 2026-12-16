//! A symbol outline of a source file: declarations, their kinds and line ranges, so a reader can
//! look at a file's shape and then read one declaration instead of the whole file.

use crate::lang::Lang;
use tree_sitter::Node;

/// Most symbols one outline holds.
const MAX_SYMBOLS: usize = 500;
/// How many levels of keys an outline of JSON, YAML or TOML shows.
const DATA_DEPTH: usize = 2;
const MAX_NESTING: usize = 24;
const MAX_SIGNATURE_CHARS: usize = 120;
/// Comments and attributes this close above a declaration belong to it.
const ATTACHED: &[&str] = &[
    "attribute_item",
    "line_comment",
    "block_comment",
    "comment",
    "documentation_comment",
    "multiline_comment",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    /// 0 for a top-level declaration.
    pub depth: usize,
    /// The names of the declarations this one sits in, outermost first. An `impl` counts under the
    /// name of its type.
    pub parents: Vec<String>,
    /// 1-based and inclusive, covering the doc comment, attributes, decorators and `export` that
    /// go with the declaration.
    pub start_line: usize,
    pub end_line: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    /// The declaration's first line.
    pub signature: String,
    /// What this symbol is called when it is a parent: the type of an `impl`, else its name.
    scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outline {
    pub language: Lang,
    pub symbols: Vec<Symbol>,
    /// The file has syntax errors, so the outline may be missing declarations.
    pub has_errors: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutlineError {
    Unsupported,
    /// The parser gave up (it ran over its time budget).
    Unparsed,
}

impl std::fmt::Display for OutlineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("no outline for this file type"),
            Self::Unparsed => f.write_str("the file could not be parsed in time"),
        }
    }
}

impl std::error::Error for OutlineError {}

/// The outline of one file, by its extension.
pub fn outline(path: &str, src: &[u8]) -> Result<Outline, OutlineError> {
    let language = Lang::from_path(path).ok_or(OutlineError::Unsupported)?;
    let tree = language.parse(src).ok_or(OutlineError::Unparsed)?;
    let root = tree.root_node();
    let mut walker = Walker {
        lang: language,
        src,
        symbols: Vec::new(),
        truncated: false,
    };
    match language {
        Lang::Json | Lang::Yaml | Lang::Toml => walker.data(root, 0, &mut Vec::new()),
        _ => walker.code(root, None, &mut Vec::new()),
    }
    Ok(Outline {
        language,
        symbols: walker.symbols,
        has_errors: root.has_error(),
        truncated: walker.truncated,
    })
}

impl Outline {
    /// Symbols a reader means by `query`: a name (`area`), or a path to one (`Circle.area`,
    /// `Circle::area`). Several can match: overloads, or one name in two `impl` blocks.
    pub fn find(&self, query: &str) -> Vec<&Symbol> {
        let parts: Vec<&str> = query
            .split("::")
            .flat_map(|p| p.split('.'))
            .filter(|p| !p.is_empty())
            .collect();
        // A key such as `a.b` in TOML is one name; try the whole query first.
        let whole = self.symbols.iter().filter(|s| s.name == query).count() > 0;
        let Some((name, scope)) = parts.split_last() else {
            return Vec::new();
        };
        self.symbols
            .iter()
            .filter(|s| {
                if whole {
                    return s.name == query;
                }
                s.name == *name
                    && s.parents.len() >= scope.len()
                    && s.parents[s.parents.len() - scope.len()..]
                        .iter()
                        .map(String::as_str)
                        .eq(scope.iter().copied())
            })
            .collect()
    }
}

/// What a node kind means to the walk.
enum Role {
    /// Look at its children as if they were this level's.
    Transparent,
    /// Look at its children, and let a declaration found there take this node's range.
    Wrapper,
    /// A declaration. `container` ones have members to list.
    Symbol {
        kind: &'static str,
        container: bool,
    },
    Skip,
}

/// How a declaration is listed, when its node alone does not say.
struct Named {
    name: String,
    /// What it is called as a parent.
    scope: String,
    /// Replaces the table's kind when the node's shape decides it.
    kind: Option<&'static str>,
}

impl Named {
    fn same(name: String) -> Option<Self> {
        Some(Self {
            scope: name.clone(),
            name,
            kind: None,
        })
    }

    fn of_kind(name: String, kind: &'static str) -> Option<Self> {
        Some(Self {
            scope: name.clone(),
            name,
            kind: Some(kind),
        })
    }
}

struct Walker<'a> {
    lang: Lang,
    src: &'a [u8],
    symbols: Vec<Symbol>,
    truncated: bool,
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &'a str {
        std::str::from_utf8(&self.src[node.start_byte()..node.end_byte()]).unwrap_or_default()
    }

    fn code(&mut self, node: Node<'a>, wrapper: Option<Node<'a>>, parents: &mut Vec<String>) {
        if parents.len() > MAX_NESTING || self.symbols.len() >= MAX_SYMBOLS {
            self.truncated |= self.symbols.len() >= MAX_SYMBOLS;
            return;
        }
        match self.role(node, parents.len()) {
            Role::Skip => {}
            Role::Transparent => self.children(node, None, parents),
            Role::Wrapper => self.children(node, wrapper.or(Some(node)), parents),
            Role::Symbol { kind, container } => {
                let Some(named) = self.name_of(node) else {
                    // A declaration with no name of its own (a destructuring) still may hold some.
                    if container {
                        self.children(node, None, parents);
                    }
                    return;
                };
                let kind = named.kind.unwrap_or(kind);
                let kind = match kind {
                    "function" if !parents.is_empty() => "method",
                    other => other,
                };
                self.push(node, wrapper, &named.name, &named.scope, kind, parents);
                if container {
                    parents.push(named.scope);
                    self.children(node, None, parents);
                    parents.pop();
                }
            }
        }
    }

    fn children(&mut self, node: Node<'a>, wrapper: Option<Node<'a>>, parents: &mut Vec<String>) {
        let mut cursor = node.walk();
        let kids: Vec<Node<'a>> = node.named_children(&mut cursor).collect();
        for kid in kids {
            self.code(kid, wrapper, parents);
        }
    }

    fn push(
        &mut self,
        node: Node<'a>,
        wrapper: Option<Node<'a>>,
        name: &str,
        scope: &str,
        kind: &'static str,
        parents: &[String],
    ) {
        if self.symbols.len() >= MAX_SYMBOLS {
            self.truncated = true;
            return;
        }
        let extent = wrapper.unwrap_or(node);
        let mut first = extent;
        while let Some(prev) = first.prev_sibling() {
            if ATTACHED.contains(&prev.kind())
                && prev.end_position().row + 1 >= first.start_position().row
            {
                first = prev;
            } else {
                break;
            }
        }
        let signature = self
            .text(node)
            .lines()
            .find(|l| !l.trim_start().starts_with('@'))
            .unwrap_or_default()
            .trim()
            .chars()
            .take(MAX_SIGNATURE_CHARS)
            .collect();
        self.symbols.push(Symbol {
            name: name.to_string(),
            kind,
            depth: parents.len(),
            parents: parents.to_vec(),
            start_line: first.start_position().row + 1,
            end_line: end_line(extent),
            start_byte: first.start_byte(),
            end_byte: extent.end_byte(),
            signature,
            scope: scope.to_string(),
        });
    }

    fn role(&self, node: Node, depth: usize) -> Role {
        let sym = |kind, container| Role::Symbol { kind, container };
        let kind = node.kind();
        match self.lang {
            Lang::Rust => match kind {
                "source_file" | "declaration_list" => Role::Transparent,
                "struct_item" => sym("struct", false),
                "enum_item" => sym("enum", false),
                "union_item" => sym("union", false),
                "trait_item" => sym("trait", true),
                "impl_item" => sym("impl", true),
                "function_item" | "function_signature_item" => sym("fn", false),
                "const_item" => sym("const", false),
                "static_item" => sym("static", false),
                "mod_item" => sym("mod", true),
                "type_item" => sym("type", false),
                "macro_definition" => sym("macro", false),
                _ => Role::Skip,
            },
            Lang::Python => match kind {
                "module" | "block" => Role::Transparent,
                "decorated_definition" | "expression_statement" => Role::Wrapper,
                "class_definition" => sym("class", true),
                "function_definition" => sym("function", false),
                "assignment" if depth == 0 => sym("variable", false),
                _ => Role::Skip,
            },
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => match kind {
                "program" | "class_body" | "interface_body" | "object_type" => Role::Transparent,
                "statement_block" if depth > 0 => Role::Transparent,
                "export_statement"
                | "ambient_declaration"
                | "expression_statement"
                | "lexical_declaration"
                | "variable_declaration" => Role::Wrapper,
                "class_declaration" | "abstract_class_declaration" => sym("class", true),
                "interface_declaration" => sym("interface", true),
                "enum_declaration" => sym("enum", false),
                "type_alias_declaration" => sym("type", false),
                "function_declaration" | "generator_function_declaration" => sym("function", false),
                "internal_module" | "module" => sym("namespace", true),
                "method_definition" | "method_signature" | "abstract_method_signature" => {
                    sym("method", false)
                }
                "public_field_definition" | "field_definition" | "property_signature" => {
                    sym("field", false)
                }
                "variable_declarator" => sym("variable", false),
                _ => Role::Skip,
            },
            Lang::Kotlin => match kind {
                "source_file" | "class_body" | "enum_class_body" => Role::Transparent,
                "class_declaration" => sym("class", true),
                "object_declaration" => sym("object", true),
                "companion_object" => sym("companion", true),
                "function_declaration" => sym("function", false),
                "property_declaration" => sym("property", false),
                "type_alias" => sym("typealias", false),
                "secondary_constructor" => sym("constructor", false),
                _ => Role::Skip,
            },
            Lang::Dart => match kind {
                "source_file" | "class_body" | "extension_body" => Role::Transparent,
                "class_declaration" => sym("class", true),
                "mixin_declaration" => sym("mixin", true),
                "enum_declaration" => sym("enum", false),
                "extension_declaration" => sym("extension", true),
                "type_alias" => sym("typedef", false),
                "function_declaration" | "member_declaration" => sym("member", false),
                _ => Role::Skip,
            },
            Lang::Json | Lang::Yaml | Lang::Toml => Role::Skip,
        }
    }

    /// The name a declaration is listed under, and the name it has as a parent.
    fn name_of(&self, node: Node<'a>) -> Option<Named> {
        let text = |n: Node<'a>| self.text(n).to_string();
        let child = |kind: &str| {
            let mut cursor = node.walk();
            node.named_children(&mut cursor).find(|c| c.kind() == kind)
        };
        match (self.lang, node.kind()) {
            (Lang::Rust, "impl_item") => {
                let ty = text(node.child_by_field_name("type")?);
                let name = match node.child_by_field_name("trait") {
                    Some(t) => format!("{} for {ty}", self.text(t)),
                    None => ty.clone(),
                };
                Some(Named {
                    name,
                    scope: ty,
                    kind: None,
                })
            }
            (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "variable_declarator") => {
                let name = node.child_by_field_name("name")?;
                if name.kind() != "identifier" {
                    return None;
                }
                let callable = node.child_by_field_name("value").is_some_and(|v| {
                    matches!(
                        v.kind(),
                        "arrow_function"
                            | "function_expression"
                            | "function"
                            | "generator_function"
                    )
                });
                let kind = if callable { "function" } else { "variable" };
                Named::of_kind(text(name), kind)
            }
            (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "field_definition") => {
                Named::same(text(node.child_by_field_name("property")?))
            }
            (Lang::Python, "assignment") => {
                let left = node.child_by_field_name("left")?;
                (left.kind() == "identifier")
                    .then(|| text(left))
                    .and_then(Named::same)
            }
            (Lang::Kotlin, "property_declaration") => {
                let var = child("variable_declaration")?;
                let mut cursor = var.walk();
                let id = var
                    .named_children(&mut cursor)
                    .find(|c| c.kind() == "identifier")?;
                Named::same(text(id))
            }
            (Lang::Kotlin, "type_alias") => Named::same(text(child("identifier")?)),
            (Lang::Kotlin, "companion_object") => Named::same(
                node.child_by_field_name("name")
                    .map_or_else(|| "companion".to_string(), text),
            ),
            (Lang::Kotlin, "secondary_constructor") => Named::same("constructor".into()),
            (Lang::Kotlin, "class_declaration") => {
                let name = text(node.child_by_field_name("name")?);
                let mut cursor = node.walk();
                let mut kind = "class";
                for c in node.children(&mut cursor) {
                    match (c.kind(), self.text(c)) {
                        ("interface", _) => kind = "interface",
                        ("modifiers", m) if m.split_whitespace().any(|w| w == "enum") => {
                            kind = "enum"
                        }
                        _ => {}
                    }
                }
                Named::of_kind(name, kind)
            }
            (Lang::Dart, "type_alias") => Named::same(text(child("type_identifier")?)),
            (Lang::Dart, "function_declaration" | "member_declaration") => self.dart_member(node),
            _ => Named::same(text(node.child_by_field_name("name")?)),
        }
    }

    /// A Dart member wraps a signature that holds its name and decides its kind.
    fn dart_member(&self, node: Node<'a>) -> Option<Named> {
        let mut queue = vec![node];
        let mut next = 0;
        while next < queue.len() && queue.len() <= 64 {
            let current = queue[next];
            next += 1;
            let kind = match current.kind() {
                "function_signature" => Some("function"),
                "getter_signature" => Some("getter"),
                "setter_signature" => Some("setter"),
                "constructor_signature"
                | "factory_constructor_signature"
                | "constant_constructor_signature" => Some("constructor"),
                "operator_signature" => Some("operator"),
                "initialized_identifier" => Some("field"),
                _ => None,
            };
            if let Some(kind) = kind {
                let text = self.text(current);
                let name = if kind == "constructor" {
                    text.split('(').next().unwrap_or(text).trim().to_string()
                } else {
                    self.text(current.child_by_field_name("name")?).to_string()
                };
                return Named::of_kind(name, kind);
            }
            // A body holds local declarations, which are not members.
            if matches!(current.kind(), "function_body" | "block") {
                continue;
            }
            let mut cursor = current.walk();
            queue.extend(current.named_children(&mut cursor));
        }
        None
    }

    fn data(&mut self, node: Node<'a>, depth: usize, parents: &mut Vec<String>) {
        if depth >= DATA_DEPTH || self.symbols.len() >= MAX_SYMBOLS {
            self.truncated |= self.symbols.len() >= MAX_SYMBOLS;
            return;
        }
        let mut cursor = node.walk();
        let kids: Vec<Node<'a>> = node.named_children(&mut cursor).collect();
        for kid in kids {
            let (key, kind): (Option<String>, &'static str) = match (self.lang, kid.kind()) {
                (Lang::Json, "pair") | (Lang::Yaml, "block_mapping_pair") => (
                    kid.child_by_field_name("key")
                        .map(|k| self.text(k).trim().trim_matches(['"', '\'']).to_string()),
                    "key",
                ),
                (Lang::Toml, "pair") => (self.first_key(kid), "key"),
                (Lang::Toml, "table") => (self.first_key(kid), "table"),
                (Lang::Toml, "table_array_element") => (self.first_key(kid), "table_array"),
                _ => (None, "key"),
            };
            let Some(key) = key else {
                // Structure that only holds keys: objects, documents, mapping blocks.
                self.data(kid, depth, parents);
                continue;
            };
            self.push(kid, None, &key, &key, kind, parents);
            parents.push(key);
            let inner = match self.lang {
                Lang::Toml => Some(kid),
                _ => kid.child_by_field_name("value"),
            };
            if let Some(inner) = inner {
                self.data(inner, depth + 1, parents);
            }
            parents.pop();
        }
    }

    fn first_key(&self, node: Node<'a>) -> Option<String> {
        let mut cursor = node.walk();
        let key = node
            .named_children(&mut cursor)
            .find(|c| matches!(c.kind(), "bare_key" | "dotted_key" | "quoted_key"))?;
        Some(self.text(key).trim().trim_matches(['"', '\'']).to_string())
    }
}

/// The last line a node covers. A node that ends at the start of a line (a TOML table runs up to
/// the next one) does not cover that line.
fn end_line(node: Node) -> usize {
    let end = node.end_position();
    if end.column == 0 && end.row > node.start_position().row {
        end.row
    } else {
        end.row + 1
    }
}
