**The edge coder checks syntax before it pushes.** `github_write` now parses every changed Dart,
TypeScript, JavaScript, Rust, Python, Kotlin, JSON, YAML and TOML file with tree-sitter and refuses a
push that contains a syntax error, naming the file, line and column. The `hq-edge` coder gets the
report, repairs the files and publishes again (twice at most) instead of burning a CI run on code that
cannot compile. Coding helpers also gain `document_outline` and `read_symbol`, which list a file's
declarations and read one by name without loading the whole file.
