//! A PDF is read by a second `hq`, so one that asks for all the memory there is does not end the
//! first.
#![cfg(unix)]

use hq_convert::apart;
use hq_convert::ingest::{ConvertOptions, Converted, OcrMode, convert_bytes};
use hq_convert::types::ConvertError;

/// A PDF of these objects, the first being the catalog.
fn file(objects: &[String]) -> Vec<u8> {
    let mut out = String::from("%PDF-1.5\n");
    for (i, object) in objects.iter().enumerate() {
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    (out + "trailer<</Root 1 0 R>>\n%%EOF").into_bytes()
}

fn one_page(text: &str) -> Vec<u8> {
    let content = format!("BT /F 12 Tf 50 700 Td ({text}) Tj ET");
    file(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]>>".into(),
        "<</Type/Page/MediaBox[0 0 600 800]/Contents 4 0 R\
         /Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>>"
            .into(),
        format!("<</Length {}>>stream\n{content}\nendstream", content.len()),
    ])
}

/// Branches written out in place, each naming the next list ten times.
fn endless() -> Vec<u8> {
    let mut objects: Vec<String> = vec![
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids 3 0 R>>".into(),
    ];
    for next in 4..30 {
        let branch = format!("<</Type/Pages/Kids {next} 0 R>>");
        objects.push(format!("[{}]", branch.repeat(10)));
    }
    objects.push("[<</Type/Page>>]".into());
    file(&objects)
}

async fn read(bytes: Vec<u8>) -> Result<Converted, ConvertError> {
    let opts = ConvertOptions {
        ocr: OcrMode::Off,
        ..Default::default()
    };
    convert_bytes(bytes, "pdf", None, &opts).await
}

#[tokio::test]
async fn a_pdf_that_uses_up_its_memory_ends_its_reader_and_nothing_else() {
    apart::use_program(env!("CARGO_BIN_EXE_hq").into());
    let refused = read(endless()).await.unwrap_err();
    assert!(refused.to_string().contains("too much memory"), "{refused}");
    let words = "The quick brown fox jumps over the lazy dog near the old river bank.";
    let good = read(one_page(words)).await.unwrap();
    assert_eq!(good.markdown.trim(), words);
}
