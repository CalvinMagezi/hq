use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use serde_json::json;

use super::fill::stored;
use super::geometry::Sheet;
use super::*;

/// A one page form made here: printed labels, then a text box, a comb box, a tick box, a pair of
/// radio buttons, a list and a signature box. `turn` shows the page rotated.
pub(super) fn form(turn: i64) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let words = "BT /F1 11 Tf 60 703 Td (Full name:) Tj ET\n\
                 BT /F1 11 Tf 60 663 Td (Phone:) Tj ET\n\
                 BT /F1 11 Tf 80 623 Td (I agree to the terms) Tj ET\n\
                 BT /F1 11 Tf 60 403 Td (Sign here:) Tj ET\n";
    let content = doc.add_object(Stream::new(Dictionary::new(), words.as_bytes().to_vec()));
    let page_id = doc.new_object_id();

    let look = |doc: &mut Document, ops: &str| {
        doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 12.into(), 12.into()],
            },
            ops.as_bytes().to_vec(),
        ))
    };
    let ticked = look(&mut doc, "0 g 2 2 8 8 re f");
    let empty = look(&mut doc, "");

    let rect = |a: i64, b: i64, c: i64, d: i64| -> Object {
        vec![a.into(), b.into(), c.into(), d.into()].into()
    };
    let field = |doc: &mut Document, mut d: Dictionary| {
        d.set("Type", "Annot");
        d.set("Subtype", "Widget");
        d.set("P", page_id);
        doc.add_object(d)
    };
    let name = field(
        &mut doc,
        dictionary! {
            "FT" => "Tx", "T" => Object::string_literal("name"),
            "Rect" => rect(130, 698, 430, 716),
            "DA" => Object::string_literal("/Helv 0 Tf 0 g"),
        },
    );
    let phone = field(
        &mut doc,
        dictionary! {
            "FT" => "Tx", "T" => Object::string_literal("phone"),
            "Rect" => rect(130, 658, 330, 676),
            "MaxLen" => 10, "Ff" => 1 << 24,
            "DA" => Object::string_literal("/Helv 10 Tf 0 0 1 rg"),
        },
    );
    let notes = field(
        &mut doc,
        dictionary! {
            "FT" => "Tx", "T" => Object::string_literal("notes"),
            "Rect" => rect(60, 480, 430, 560), "Ff" => 1 << 12,
        },
    );
    let agree = field(
        &mut doc,
        dictionary! {
            "FT" => "Btn", "T" => Object::string_literal("agree"),
            "Rect" => rect(62, 621, 74, 633), "AS" => "Off",
            "AP" => dictionary! { "N" => dictionary! { "Yes" => ticked, "Off" => empty } },
        },
    );
    let group_id = doc.new_object_id();
    let button = |doc: &mut Document, value: &str, x: i64| {
        field(
            doc,
            dictionary! {
                "Parent" => group_id, "Rect" => rect(x, 590, x + 12, 602), "AS" => "Off",
                "AP" => dictionary! { "N" => dictionary! { value => ticked, "Off" => empty } },
            },
        )
    };
    let cash = button(&mut doc, "Cash", 62);
    let momo = button(&mut doc, "MoMo", 140);
    doc.set_object(
        group_id,
        dictionary! {
            "FT" => "Btn", "Ff" => 1 << 15, "T" => Object::string_literal("payment"),
            "Kids" => vec![cash.into(), momo.into()],
        },
    );
    let district = field(
        &mut doc,
        dictionary! {
            "FT" => "Ch", "T" => Object::string_literal("district"), "Ff" => 1 << 17,
            "Rect" => rect(60, 450, 200, 468),
            "Opt" => vec![Object::string_literal("Kampala"), Object::string_literal("Gulu")],
        },
    );
    let sig = field(
        &mut doc,
        dictionary! {
            "FT" => "Sig", "T" => Object::string_literal("signature"),
            "Rect" => rect(130, 390, 330, 430),
        },
    );
    let annots: Vec<Object> = [name, phone, notes, agree, cash, momo, district, sig]
        .into_iter()
        .map(Object::Reference)
        .collect();
    doc.set_object(
        page_id,
        dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            "Annots" => annots, "Rotate" => turn,
        },
    );
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        },
    );
    let fields: Vec<Object> = [name, phone, notes, agree, group_id, district, sig]
        .into_iter()
        .map(Object::Reference)
        .collect();
    let acro = doc.add_object(dictionary! {
        "Fields" => fields, "NeedAppearances" => true,
        "DR" => dictionary! { "Font" => dictionary! { "Helv" => font } },
    });
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages_id, "AcroForm" => acro,
    });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

pub(super) fn drawn() -> Signature {
    Signature::Strokes {
        width: 300.0,
        height: 100.0,
        strokes: vec![
            vec![[20.0, 70.0], [60.0, 20.0], [90.0, 80.0], [130.0, 30.0]],
            vec![[140.0, 60.0], [200.0, 55.0], [280.0, 40.0]],
        ],
    }
}

fn answers() -> Vec<(String, serde_json::Value)> {
    vec![
        ("name".into(), json!("Nalŋoma Okello")),
        ("phone".into(), json!("0772000000")),
        (
            "notes".into(),
            json!(
                "First line\nand a much longer second line that has to wrap because the box is only so wide, and then some more words."
            ),
        ),
        ("agree".into(), json!(true)),
        ("payment".into(), json!("MoMo")),
        ("district".into(), json!("Gulu")),
    ]
}

fn words(bytes: &[u8]) -> String {
    let form = inspect(bytes.to_vec()).unwrap();
    form.pages
        .iter()
        .flat_map(|p| p.lines.iter().map(|l| l.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// How much of a page's picture is ink inside an area.
fn inked(bytes: &[u8], a: Area) -> usize {
    let png = render_page(bytes.to_vec(), 1, 792, &Marks::None).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgb8();
    let scale = img.width().max(img.height()) as f32 / 792.0;
    let mut n = 0;
    for y in (a.y * scale) as u32..((a.y + a.height) * scale) as u32 {
        for x in (a.x * scale) as u32..((a.x + a.width) * scale) as u32 {
            if img.get_pixel_checked(x, y).is_some_and(|p| p[0] < 160) {
                n += 1;
            }
        }
    }
    n
}

fn field<'a>(form: &'a Form, name: &str) -> &'a Field {
    form.fields.iter().find(|f| f.name == name).unwrap()
}

#[test]
fn the_fields_are_found_with_their_places_and_the_words_beside_them() {
    let form = inspect(form(0)).unwrap();
    assert_eq!(form.fields.len(), 7);
    assert!(!form.digitally_signed && !form.xfa_only);
    let name = field(&form, "name");
    assert_eq!(name.kind, Kind::Text);
    assert_eq!(name.near.as_deref(), Some("Full name:"));
    assert_eq!(
        name.area,
        Area {
            x: 130.0,
            y: 76.0,
            width: 300.0,
            height: 18.0
        }
    );
    assert_eq!(
        field(&form, "agree").near.as_deref(),
        Some("I agree to the terms")
    );
    assert_eq!(field(&form, "payment").options, ["Cash", "MoMo"]);
    assert_eq!(field(&form, "district").options, ["Kampala", "Gulu"]);
    assert_eq!(field(&form, "phone").max_len, Some(10));
    assert_eq!(field(&form, "signature").kind, Kind::Signature);
}

#[test]
fn filled_values_are_stored_and_drawn() {
    let blank = form(0);
    let request = Request {
        values: answers(),
        keep_fields: true,
        ..Default::default()
    };
    let filled = fill(&blank, &request, None).unwrap();
    assert_eq!(filled.pages, [1]);
    for (name, want) in [
        ("name", "Nalŋoma Okello"),
        ("phone", "0772000000"),
        ("agree", "Yes"),
        ("payment", "MoMo"),
        ("district", "Gulu"),
    ] {
        assert_eq!(stored(&filled.bytes, name).as_deref(), Some(want), "{name}");
    }
    let form = inspect(filled.bytes.clone()).unwrap();
    // Every filled box shows ink where it was empty before.
    for name in ["name", "phone", "notes", "agree", "district"] {
        let area = field(&form, name).area;
        assert!(inked(&filled.bytes, area) > inked(&blank, area), "{name}");
    }
}

#[test]
fn a_flattened_form_has_no_fields_and_keeps_what_was_filled() {
    let request = Request {
        values: answers(),
        ..Default::default()
    };
    let filled = fill(&form(0), &request, None).unwrap();
    let after = inspect(filled.bytes.clone()).unwrap();
    assert!(after.fields.is_empty());
    let text = words(&filled.bytes);
    for want in ["Full name:", "Gulu", "and a much longer"] {
        assert!(text.contains(want), "{want} in {text}");
    }
    let radio_momo = Area {
        x: 140.0,
        y: 190.0,
        width: 12.0,
        height: 12.0,
    };
    let radio_cash = Area {
        x: 62.0,
        ..radio_momo
    };
    assert!(inked(&filled.bytes, radio_momo) > 20);
    assert_eq!(inked(&filled.bytes, radio_cash), 0);
}

#[test]
fn words_ticks_and_a_signature_land_where_they_are_put_on_any_turn() {
    for turn in [0, 90, 180, 270] {
        let spot = Area {
            x: 100.0,
            y: 200.0,
            width: 120.0,
            height: 40.0,
        };
        let request = Request {
            add: vec![Placement {
                page: 1,
                x: 100.0,
                y: 100.0,
                text: Some("Written here".into()),
                tick: false,
                size: Some(14.0),
                width: None,
            }],
            sign: vec![SignAt {
                page: Some(1),
                x: Some(spot.x),
                y: Some(spot.y + spot.height * 0.8),
                width: Some(spot.width),
                height: Some(spot.height),
                field: None,
            }],
            ..Default::default()
        };
        let blank = form(turn);
        let filled = fill(&blank, &request, Some(&drawn())).unwrap();
        let written = Area {
            x: 100.0,
            y: 88.0,
            width: 90.0,
            height: 14.0,
        };
        assert!(
            inked(&filled.bytes, written) > inked(&blank, written) + 40,
            "words at turn {turn}"
        );
        assert!(
            inked(&filled.bytes, spot) > inked(&blank, spot) + 40,
            "signature at turn {turn}"
        );
    }
}

#[test]
fn a_signature_box_is_signed_by_name() {
    let request = Request {
        sign: vec![SignAt {
            field: Some("signature".into()),
            ..Default::default()
        }],
        keep_fields: true,
        ..Default::default()
    };
    let blank = form(0);
    let area = field(&inspect(blank.clone()).unwrap(), "signature").area;
    let filled = fill(&blank, &request, Some(&drawn())).unwrap();
    assert!(inked(&filled.bytes, area) > inked(&blank, area) + 40);
    assert!(fill(&blank, &request, None).is_err());
}

#[test]
fn what_the_form_does_not_allow_is_refused_in_words() {
    let blank = form(0);
    let ask = |name: &str, value: serde_json::Value| {
        fill(
            &blank,
            &Request {
                values: vec![(name.into(), value)],
                ..Default::default()
            },
            None,
        )
        .unwrap_err()
        .to_string()
    };
    assert!(ask("nmae", json!("x")).contains("no field called nmae"));
    assert!(ask("phone", json!("07720000001234")).contains("at most 10"));
    assert!(ask("payment", json!("Cheque")).contains("Cash, MoMo"));
    assert!(ask("district", json!("Mbale")).contains("Kampala, Gulu"));
    assert!(ask("signature", json!("x")).contains("sign it instead"));
    assert!(ask("name", json!("漢字")).contains("cannot be written"));
}

#[test]
fn a_digitally_signed_file_is_added_to_and_not_rewritten() {
    let mut doc = Document::load_mem(&form(0)).unwrap();
    let seal = doc.add_object(dictionary! {
        "Type" => "Sig", "Contents" => Object::string_literal("x"),
        "ByteRange" => vec![0.into(), 1.into(), 2.into(), 3.into()],
    });
    doc.add_object(dictionary! { "FT" => "Sig", "V" => seal });
    let mut original = Vec::new();
    doc.save_to(&mut original).unwrap();
    let request = Request {
        values: answers(),
        ..Default::default()
    };
    let filled = fill(&original, &request, None).unwrap();
    assert!(filled.bytes.starts_with(&original));
    assert!(filled.notes.iter().any(|n| n.contains("digital signature")));
    assert_eq!(stored(&filled.bytes, "district").as_deref(), Some("Gulu"));
}

#[test]
fn what_is_not_a_form_is_refused() {
    assert!(inspect(b"hello".to_vec()).is_err());
    assert!(inspect(b"%PDF-1.7\ngarbage".to_vec()).is_err());
}

#[test]
fn a_page_turned_any_way_maps_back_to_itself() {
    for turn in [0, 90, 180, 270] {
        let doc = Document::load_mem(&form(turn)).unwrap();
        let page = doc.get_pages()[&1];
        let sheet = Sheet::of(&doc, page);
        let (x, y) = sheet.to_file(30.0, 40.0);
        let back = sheet.area([x, y, x, y]);
        assert_eq!((back.x, back.y), (30.0, 40.0), "turn {turn}");
    }
}

#[test]
fn a_photo_of_a_signature_loses_its_paper() {
    let mut photo = image::RgbImage::from_pixel(400, 200, image::Rgb([205, 203, 196]));
    for x in 100..300 {
        for y in 90..100 {
            photo.put_pixel(x, y, image::Rgb([30, 30, 60]));
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    photo.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let signature = from_photo(png.get_ref()).unwrap();
    signature.check().unwrap();
    let Signature::Image { png } = &signature else {
        panic!("a photo stays a picture");
    };
    let kept = super::signature::decode(png).unwrap();
    assert_eq!(kept.dimensions(), (200, 10));
    let request = Request {
        sign: vec![SignAt {
            field: Some("signature".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let blank = form(0);
    let area = field(&inspect(blank.clone()).unwrap(), "signature").area;
    let filled = fill(&blank, &request, Some(&signature)).unwrap();
    assert!(inked(&filled.bytes, area) > inked(&blank, area) + 100);
}

#[test]
fn a_blank_photo_and_an_empty_drawing_are_not_signatures() {
    let paper = image::RgbImage::from_pixel(100, 100, image::Rgb([240, 240, 240]));
    let mut png = std::io::Cursor::new(Vec::new());
    paper.write_to(&mut png, image::ImageFormat::Png).unwrap();
    assert!(from_photo(png.get_ref()).is_err());
    let empty = Signature::Strokes {
        width: 100.0,
        height: 50.0,
        strokes: Vec::new(),
    };
    assert!(empty.check().is_err());
    let dot = Signature::Strokes {
        width: 100.0,
        height: 50.0,
        strokes: vec![vec![[1.0, 1.0]]],
    };
    assert!(dot.check().is_err());
    drawn().check().unwrap();
}

/// Writes the test form, filled and signed, to `HQ_PDF_FORM_OUT` for looking at by eye.
#[test]
#[ignore = "writes files for a person to look at: HQ_PDF_FORM_OUT=/tmp/forms cargo test -p hq-convert -- --ignored writes_samples"]
fn writes_samples() {
    let dir = std::path::PathBuf::from(std::env::var("HQ_PDF_FORM_OUT").expect("HQ_PDF_FORM_OUT"));
    let blank = form(0);
    std::fs::write(dir.join("blank.pdf"), &blank).unwrap();
    let request = Request {
        values: answers(),
        sign: vec![SignAt {
            field: Some("signature".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let filled = fill(&blank, &request, Some(&drawn())).unwrap();
    std::fs::write(dir.join("filled.pdf"), &filled.bytes).unwrap();
    let png = render_page(filled.bytes, 1, 1280, &Marks::None).unwrap();
    std::fs::write(dir.join("filled.png"), png).unwrap();
}

/// A PDF is often from a stranger, and a reader that calls itself once per level can use up the
/// stack, which ends all of HQ. The deepest nesting the checks let through must still be read.
#[test]
fn deep_nesting_does_not_end_the_program() {
    for (open, close) in [("[", "]"), ("<</a ", ">>")] {
        for depth in [200, 9_900, 100_000] {
            let nest = format!("{}{}", open.repeat(depth), close.repeat(depth));
            let objects = [
                "<< /Type /Catalog /Pages 2 0 R /Deep 4 0 R >>".to_string(),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_string(),
                format!("<< /v {nest} >>"),
            ];
            let mut pdf = b"%PDF-1.6\n".to_vec();
            let mut at = Vec::new();
            for (i, body) in objects.iter().enumerate() {
                at.push(pdf.len());
                pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
            }
            let xref = pdf.len();
            pdf.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
            for offset in at {
                pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
            }
            pdf.extend_from_slice(
                format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n")
                    .as_bytes(),
            );
            // The size of the thread a tool call runs its work on.
            std::thread::Builder::new()
                .stack_size(2 << 20)
                .spawn(move || {
                    let _ = inspect(pdf.clone());
                    let _ = render_page(pdf, 1, 200, &Marks::None);
                })
                .unwrap()
                .join()
                .unwrap();
        }
    }
}
