//! Opens files HQ did not make with `office_open`, for the quality audit, and prints the note
//! and the warnings. `cargo run -p hq-tools-office --example import_probe -- <vault> <file in vault>...`.

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let vault = std::path::PathBuf::from(args.next().expect("a vault directory"));
    for rel in args {
        println!("=== {rel}");
        match hq_tools_office::open::open_file(&vault, &rel, None, None).await {
            Ok(o) => {
                println!(
                    "note: {} ({})\n{}\nwarnings: {:#?}",
                    o.note, o.kind, o.summary, o.warnings
                );
                println!(
                    "---\n{}",
                    std::fs::read_to_string(vault.join(&o.note)).unwrap_or_default()
                );
                let fmt = match o.kind {
                    "sheet" => "xlsx",
                    "doc" => "docx",
                    _ => "pptx",
                };
                match hq_tools_office::author::export_to_exports(&vault, &o.note, fmt).await {
                    Ok(v) => println!(
                        "exported: {}\nwarnings: {}",
                        v["files"][0]["path"], v["warnings"]
                    ),
                    Err(e) => println!("export error: {e:#}"),
                }
            }
            Err(e) => println!("error: {e:#}"),
        }
    }
}
