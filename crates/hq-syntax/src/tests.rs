use super::*;

const BROKEN: &[(&str, &str, usize)] = &[
    ("src/a.rs", "fn main() {\n    let x = ;\n}\n", 2),
    ("src/b.rs", "fn main() {\n    println!(\"hi\");\n", 1),
    (
        "src/a.ts",
        "export function add(a: number {\n  return a;\n}\n",
        1,
    ),
    ("src/a.tsx", "export const A = () => <div>;\n", 1),
    ("src/a.js", "function add(a, b) {\n  return a + ;\n}\n", 2),
    ("src/a.py", "def add(a, b)\n    return a + b\n", 1),
    ("src/a.kt", "fun add(a: Int {\n    return a\n}\n", 1),
    (
        "src/a.dart",
        "int add(int a, int b {\n  return a + b;\n}\n",
        1,
    ),
    ("src/a.json", "{\"a\": 1,, \"b\": }\n", 1),
    ("src/a.yaml", "a: [1, 2\nb: c\n", 1),
    ("src/a.toml", "[package\nname = \"x\"\n", 1),
];

const VALID: &[(&str, &str)] = &[
    (
        "src/a.rs",
        "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
    ),
    (
        "src/a.ts",
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    ),
    ("src/a.tsx", "export const A = () => <div>hi</div>;\n"),
    ("src/a.js", "function add(a, b) {\n  return a + b;\n}\n"),
    ("src/a.py", "def add(a, b):\n    return a + b\n"),
    (
        "src/a.kt",
        "fun add(a: Int, b: Int): Int {\n    return a + b\n}\n",
    ),
    (
        "src/a.dart",
        "int add(int a, int b) {\n  return a + b;\n}\n",
    ),
    ("src/a.json", "{\"a\": 1, \"b\": [true, null]}\n"),
    ("src/a.yml", "a: [1, 2]\nb:\n  c: d\n"),
    ("src/a.toml", "[package]\nname = \"x\"\n"),
];

#[test]
fn broken_syntax_is_rejected_in_every_supported_language() {
    for (path, src, line) in BROKEN {
        let found = check_files([(*path, src.as_bytes())]);
        assert_eq!(found.len(), 1, "{path} was not rejected");
        let first = &found[0].diagnostics[0];
        assert_eq!(first.line, *line, "{path}: {first:?}");
        assert!(first.column >= 1 && first.message.starts_with("syntax error"));
        assert_eq!(
            first.snippet,
            src.lines().nth(line - 1).unwrap(),
            "{path}: the snippet is the line the problem starts on"
        );
    }
}

#[test]
fn a_diagnostic_names_the_line_the_column_and_what_is_wrong() {
    let found = check_files([("src/a.rs", "fn main() {\n    let x = ;\n}\n".as_bytes())]);
    let d = &found[0].diagnostics[0];
    assert_eq!((d.line, d.column), (2, 11));
    assert_eq!(d.kind, DiagnosticKind::Error);
    assert_eq!(d.message, "syntax error: unexpected `=`");
    let report = render(&found);
    assert!(report.starts_with("src/a.rs:2:11: syntax error: unexpected `=`\n"));
    assert!(report.contains("    2 |     let x = ;\n"));

    let found = check_files([("a.ts", "export function add(a: number {\n}\n".as_bytes())]);
    let d = &found[0].diagnostics[0];
    assert_eq!(d.kind, DiagnosticKind::Missing);
    assert_eq!(d.message, "syntax error: missing `)`");
    assert_eq!((d.line, d.column), (1, 30));
}

#[test]
fn columns_count_characters_not_bytes() {
    let found = check_files([("a.rs", "fn é() { let x = ; }\n".as_bytes())]);
    let d = &found[0].diagnostics[0];
    // `fn é() { let x = ; }`: the `=` is the 16th character and the 17th byte.
    assert_eq!(d.column, 16);
}

#[test]
fn valid_files_pass() {
    for (path, src) in VALID {
        assert!(
            check_files([(*path, src.as_bytes())]).is_empty(),
            "{path} was rejected"
        );
    }
}

#[test]
fn unsupported_extensions_and_templated_yaml_pass_unchecked() {
    let garbage = "fn ( {{ [ ;;\n".as_bytes();
    for path in [
        "README.md",
        "notes.txt",
        "Cargo.lock",
        "Makefile",
        "a.rs.bak",
        "x",
    ] {
        assert!(check(path, garbage).is_empty(), "{path}");
        assert!(Lang::from_path(path).is_none(), "{path}");
    }
    assert!(
        check(
            "chart/templates/a.yaml",
            "a: {{ .Values.x }}\nb: [\n".as_bytes()
        )
        .is_empty()
    );
}

#[test]
fn only_files_with_problems_are_reported_and_the_report_is_bounded() {
    let found = check_files([
        ("good.rs", "fn a() {}\n".as_bytes()),
        ("bad.py", "def a(\n".as_bytes()),
        ("doc.md", "# (\n".as_bytes()),
    ]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "bad.py");
    assert_eq!(found[0].language, Lang::Python);

    let many = "fn a() { let = ; }\n".repeat(200);
    let found = check_files([("big.rs", many.as_bytes())]);
    assert!(found[0].diagnostics.len() <= 10);
}

type Row = (String, &'static str, usize, usize, usize);

fn symbols(path: &str, src: &str) -> Vec<Row> {
    outline(path, src.as_bytes())
        .unwrap()
        .symbols
        .into_iter()
        .map(|s| (s.name, s.kind, s.depth, s.start_line, s.end_line))
        .collect()
}

fn row(name: &str, kind: &'static str, depth: usize, from: usize, to: usize) -> Row {
    (name.to_string(), kind, depth, from, to)
}

#[test]
fn rust_outline_lists_declarations_with_their_docs_and_attributes() {
    let src = "use std::fmt;\n/// A circle.\n#[derive(Debug)]\npub struct Circle {\n    r: f64,\n}\n\npub trait Shape {\n    fn area(&self) -> f64;\n}\n\nimpl Shape for Circle {\n    fn area(&self) -> f64 {\n        3.14 * self.r\n    }\n}\n\nimpl Circle {\n    pub fn new(r: f64) -> Self {\n        Self { r }\n    }\n}\n\nconst K: i32 = 1;\n";
    assert_eq!(
        symbols("a.rs", src),
        vec![
            row("Circle", "struct", 0, 2, 6),
            row("Shape", "trait", 0, 8, 10),
            row("area", "fn", 1, 9, 9),
            row("Shape for Circle", "impl", 0, 12, 16),
            row("area", "fn", 1, 13, 15),
            row("Circle", "impl", 0, 18, 22),
            row("new", "fn", 1, 19, 21),
            row("K", "const", 0, 24, 24),
        ]
    );
}

#[test]
fn python_outline_includes_decorators_and_methods() {
    let src = "import os\n\nclass Circle(Base):\n    def __init__(self, r):\n        self.r = r\n\n    @property\n    def area(self):\n        return 1\n\n@deco\ndef run():\n    pass\n\nX = 3\n";
    assert_eq!(
        symbols("a.py", src),
        vec![
            row("Circle", "class", 0, 3, 9),
            row("__init__", "method", 1, 4, 5),
            row("area", "method", 1, 7, 9),
            row("run", "function", 0, 11, 13),
            row("X", "variable", 0, 15, 15),
        ]
    );
}

#[test]
fn typescript_and_javascript_outlines_see_through_export() {
    let src = "import { x } from \"y\";\nexport interface Shape {\n  area(): number;\n}\nexport type Id = string;\nexport enum Color { Red, Green }\nexport class Circle implements Shape {\n  private r: number;\n  constructor(r: number) { this.r = r; }\n  area(): number { return 3 * this.r; }\n}\nexport function add(a: number, b: number): number { return a + b; }\nexport const mul = (a: number, b: number) => a * b;\nconst plain = 3;\n";
    assert_eq!(
        symbols("a.ts", src),
        vec![
            row("Shape", "interface", 0, 2, 4),
            row("area", "method", 1, 3, 3),
            row("Id", "type", 0, 5, 5),
            row("Color", "enum", 0, 6, 6),
            row("Circle", "class", 0, 7, 11),
            row("r", "field", 1, 8, 8),
            row("constructor", "method", 1, 9, 9),
            row("area", "method", 1, 10, 10),
            row("add", "function", 0, 12, 12),
            row("mul", "function", 0, 13, 13),
            row("plain", "variable", 0, 14, 14),
        ]
    );
    let js = "class Circle extends Base {\n  area() { return 1; }\n}\nfunction add(a, b) { return a + b; }\nconst fn2 = function () {};\n";
    assert_eq!(
        symbols("a.js", js),
        vec![
            row("Circle", "class", 0, 1, 3),
            row("area", "method", 1, 2, 2),
            row("add", "function", 0, 4, 4),
            row("fn2", "function", 0, 5, 5),
        ]
    );
}

#[test]
fn kotlin_outline_tells_interfaces_enums_and_members_apart() {
    let src = "package x\n\ninterface Shape {\n    fun area(): Double\n}\n\nclass Circle(val r: Double) : Shape {\n    override fun area(): Double = 3.14 * r * r\n    val label: String = \"c\"\n}\n\nobject Single {\n    fun go() {}\n}\n\nenum class Color { RED, GREEN }\n\nfun add(a: Int, b: Int): Int { return a + b }\n\ntypealias Fn = (Int) -> Int\n";
    assert_eq!(
        symbols("a.kt", src),
        vec![
            row("Shape", "interface", 0, 3, 5),
            row("area", "method", 1, 4, 4),
            row("Circle", "class", 0, 7, 10),
            row("area", "method", 1, 8, 8),
            row("label", "property", 1, 9, 9),
            row("Single", "object", 0, 12, 14),
            row("go", "method", 1, 13, 13),
            row("Color", "enum", 0, 16, 16),
            row("add", "function", 0, 18, 18),
            row("Fn", "typealias", 0, 20, 20),
        ]
    );
}

#[test]
fn dart_outline_names_constructors_getters_and_fields() {
    let src = "abstract class Shape {\n  double area();\n}\n\nclass Circle extends Shape {\n  final double r;\n  Circle(this.r);\n  Circle.unit() : r = 1;\n  @override\n  double area() => 3.14 * r * r;\n  String get label => 'c';\n}\n\nmixin Walker {\n  void walk() {}\n}\n\nenum Color { red, green }\n\ntypedef Fn = int Function(int);\n\nint add(int a, int b) {\n  return a + b;\n}\n";
    assert_eq!(
        symbols("a.dart", src),
        vec![
            row("Shape", "class", 0, 1, 3),
            row("area", "method", 1, 2, 2),
            row("Circle", "class", 0, 5, 12),
            row("r", "field", 1, 6, 6),
            row("Circle", "constructor", 1, 7, 7),
            row("Circle.unit", "constructor", 1, 8, 8),
            row("area", "method", 1, 9, 10),
            row("label", "getter", 1, 11, 11),
            row("Walker", "mixin", 0, 14, 16),
            row("walk", "method", 1, 15, 15),
            row("Color", "enum", 0, 18, 18),
            row("Fn", "typedef", 0, 20, 20),
            row("add", "function", 0, 22, 24),
        ]
    );
}

#[test]
fn data_file_outlines_list_keys_and_tables() {
    assert_eq!(
        symbols(
            "a.json",
            "{\n  \"name\": \"x\",\n  \"deps\": {\n    \"a\": 1\n  },\n  \"list\": [1]\n}\n"
        ),
        vec![
            row("name", "key", 0, 2, 2),
            row("deps", "key", 0, 3, 5),
            row("a", "key", 1, 4, 4),
            row("list", "key", 0, 6, 6),
        ]
    );
    assert_eq!(
        symbols("a.yaml", "name: x\ndeps:\n  a: 1\nlist:\n  - one\n"),
        vec![
            row("name", "key", 0, 1, 1),
            row("deps", "key", 0, 2, 3),
            row("a", "key", 1, 3, 3),
            row("list", "key", 0, 4, 5),
        ]
    );
    assert_eq!(
        symbols(
            "a.toml",
            "title = \"x\"\n\n[package]\nname = \"y\"\n\n[dependencies.foo]\nversion = \"1\"\n\n[[bin]]\nname = \"z\"\n"
        ),
        vec![
            row("title", "key", 0, 1, 1),
            row("package", "table", 0, 3, 5),
            row("name", "key", 1, 4, 4),
            row("dependencies.foo", "table", 0, 6, 8),
            row("version", "key", 1, 7, 7),
            row("bin", "table_array", 0, 9, 10),
            row("name", "key", 1, 10, 10),
        ]
    );
}

#[test]
fn find_matches_a_name_a_qualified_path_and_every_overload() {
    let src = "struct Circle;\nstruct Square;\nimpl Circle {\n    fn area(&self) {}\n}\nimpl Square {\n    fn area(&self) {}\n}\nimpl Drop for Circle {\n    fn drop(&mut self) {}\n}\n";
    let o = outline("a.rs", src.as_bytes()).unwrap();
    let lines = |q: &str| o.find(q).iter().map(|s| s.start_line).collect::<Vec<_>>();
    assert_eq!(lines("area"), vec![4, 7]);
    assert_eq!(lines("Circle.area"), vec![4]);
    assert_eq!(lines("Square::area"), vec![7]);
    assert_eq!(lines("Circle.drop"), vec![10]);
    assert!(o.find("Circle.nothing").is_empty());
    assert!(o.find("").is_empty());
}

#[test]
fn a_symbol_range_reads_back_exactly_its_declaration() {
    let src = "/// Adds.\n#[inline]\nfn add(a: i32) -> i32 {\n    a\n}\n\nfn other() {}\n";
    let o = outline("a.rs", src.as_bytes()).unwrap();
    let s = o.find("add")[0];
    assert_eq!(
        &src[s.start_byte..s.end_byte],
        "/// Adds.\n#[inline]\nfn add(a: i32) -> i32 {\n    a\n}"
    );
    assert_eq!(s.signature, "fn add(a: i32) -> i32 {");
}

#[test]
fn an_outline_of_a_broken_file_is_partial_and_says_so() {
    let o = outline("a.rs", "fn good() {}\nfn bad( {\n".as_bytes()).unwrap();
    assert!(o.has_errors);
    assert!(o.symbols.iter().any(|s| s.name == "good"));
    assert!(!outline("a.rs", b"fn good() {}\n").unwrap().has_errors);
}

#[test]
fn an_unsupported_file_has_no_outline() {
    assert_eq!(outline("notes.md", b"# hi"), Err(OutlineError::Unsupported));
}
