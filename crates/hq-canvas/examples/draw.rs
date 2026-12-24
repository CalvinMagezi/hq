//! Draws a canvas file to pictures: `cargo run -p hq-canvas --example draw -- <file> <out dir>`.
//! Prints what the check found and how long it took.

use std::path::PathBuf;

use hq_canvas::{Format, NoAssets, RenderOptions, layout, parse, render};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("give a canvas file")?;
    let out = PathBuf::from(args.next().ok_or("give a folder for the pictures")?);
    std::fs::create_dir_all(&out)?;
    let source = std::fs::read_to_string(&file)?;
    let start = std::time::Instant::now();
    let laid = layout(&parse(&source)?, &NoAssets)?;
    println!("laid out in {:?}", start.elapsed());
    for finding in &laid.findings {
        println!("{finding}");
    }
    let mut names: Vec<Option<String>> = laid.boards.iter().map(|b| Some(b.id.clone())).collect();
    if laid.boards.len() > 1 {
        names.push(None);
    }
    for name in names {
        for format in [Format::Png, Format::Svg] {
            let start = std::time::Instant::now();
            let picture = render(
                &laid,
                name.as_deref(),
                &RenderOptions {
                    format,
                    ..Default::default()
                },
            )?;
            let path = out.join(format!(
                "{}.{}",
                name.as_deref().unwrap_or("all"),
                format.extension()
            ));
            std::fs::write(&path, &picture.bytes)?;
            println!(
                "{} {}x{} {} KB in {:?}",
                path.display(),
                picture.width,
                picture.height,
                picture.bytes.len() / 1024,
                start.elapsed()
            );
        }
    }
    Ok(())
}
