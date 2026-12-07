//! Drives `office_create` and `office_export` the way the chat model does, for the quality audit.
//! `cargo run -p hq-tools-office --example quality_samples -- <vault dir> [baseline|improved]`.

use hq_tool_api::registry::HqTool;
use hq_tools_office::author::create_author_tools;
use serde_json::{Value, json};

fn tool<'a>(tools: &'a [Box<dyn HqTool>], name: &str) -> &'a dyn HqTool {
    tools.iter().find(|t| t.name() == name).unwrap().as_ref()
}

const DOC: &str = r#"## Summary

Kitende Fresh Foods can supply 4 tonnes of matooke a week to the Kampala school-meals programme at **UGX 1,150 per kilo**, delivered. This is 8% under the current market average and is backed by 120 farmers in Mityana who are paid within 48 hours of delivery.

We ask for a 12-month contract starting 1 February 2027.

## The problem

School kitchens in Kampala buy matooke from three or four middlemen. Prices swing by up to 35% between the dry and wet seasons, deliveries are late about one day in five, and kitchens often receive fruit that is already ripening.

## What we offer

- Weekly delivery every Monday and Thursday before 7:00 am
- Fixed price for six months, reviewed twice a year
- Replacement of any rejected bunch within 24 hours
- A monthly report of volumes, prices and rejections

## Pricing

| Item | Unit | Price (UGX) | Market average (UGX) |
|---|---|---:|---:|
| Matooke, grade A | kg | 1,150 | 1,250 |
| Matooke, grade B | kg | 950 | 1,050 |
| Delivery within Kampala | trip | 0 | 80,000 |

## Timeline

1. **December 2026:** sign contract, agree specifications
2. **January 2027:** pilot with 5 schools
3. **February 2027:** full roll-out to 40 schools

## Risks

The main risks are a drought in Mityana and a rise in fuel prices. We hold a two-week buffer stock and have a second supply group in Masaka.

## Next steps

Please confirm the pilot schools by **15 December 2026**. We will send a draft contract the same week.
"#;

const DECK: &str = r#"## The opportunity

- School kitchens in Kampala buy from 3-4 middlemen
- Prices swing 35% between seasons
- 1 delivery in 5 is late
- 40 schools, 12,000 meals a day

## What we do

- Buy direct from 120 farmers in Mityana
- Deliver twice a week before 7:00 am
- Fixed price for six months
- Replace rejected bunches within 24 hours

## Traction

| Month | Tonnes | Revenue (UGX m) |
|---|---:|---:|
| Sep | 11 | 12.4 |
| Oct | 14 | 15.8 |
| Nov | 17 | 19.1 |

## Why we win

- 8% under market price
- Farmers paid in 48 hours
- Buffer stock of two weeks
- Second supply group in Masaka

## Plan for 2027

1. Pilot with 5 schools in January
2. Roll out to 40 schools by March
3. Add Masaka supply in June

## The ask

- 12-month contract from 1 February 2027
- Confirm pilot schools by 15 December
"#;

const STRESS_DOC: &str = r#"## Quarterly review

> [!NOTE]
> Figures are drawn from the sales sheet and are not audited.

```chart
{"type":"bar","title":"Tonnes by month","labels":["Sep","Oct","Nov","Dec"],"series":[{"name":"Tonnes","values":[11,14,17,19]}]}
```

| Month | Tonnes | Price | Revenue | Costs | Profit | Margin | Farmers | Schools | Notes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| Sep | 11 | 1,100 | 12,100,000 | 9,800,000 | 2,300,000 | 19.0% | 100 | 20 | First full month with the new truck |
| Oct | 14 | 1,130 | 15,820,000 | 12,600,000 | 3,220,000 | 20.4% | 110 | 28 | Rain delayed two deliveries |

## A long paragraph

Matooke is the staple of central Uganda and demand from institutions grows every term. A school kitchen that feeds twelve hundred children needs roughly 700 kilograms a day. Buying that through a chain of middlemen means the farmer sees less than half of the price the kitchen pays. Our model cuts the chain to one hop and pays farmers within 48 hours, which is the single biggest thing that keeps them selling to us rather than to the next trader who passes by on a motorbike.
"#;

const STRESS_DECK: &str = r#"## A slide with far too many bullets

- Buy direct from farmers in Mityana, Masaka and Mubende across three sub-counties each
- Deliver twice a week before 7:00 am to every partner school, including the far ones in Wakiso
- Fixed price for six months, reviewed twice a year with school bursars and the parents committee
- Replace rejected bunches within 24 hours at no cost to the school kitchen
- Monthly report of volumes, prices and rejections sent to the head teacher and the bursar
- Buffer stock of two weeks held in our Kitende store
- Second supply group in Masaka as a drought hedge
- Mobile money payments to farmers within 48 hours of delivery
- Training for 120 farmers on harvest handling

## Wide table

| Month | Tonnes | Price | Revenue | Costs | Profit | Margin | Farmers | Schools |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Sep | 11 | 1,100 | 12,100,000 | 9,800,000 | 2,300,000 | 19.0% | 100 | 20 |
| Oct | 14 | 1,130 | 15,820,000 | 12,600,000 | 3,220,000 | 20.4% | 110 | 28 |
| Nov | 17 | 1,150 | 19,550,000 | 15,100,000 | 4,450,000 | 22.8% | 115 | 33 |

## Chart

```chart
{"type":"line","title":"Tonnes by month","labels":["Sep","Oct","Nov","Dec"],"series":[{"name":"Tonnes","values":[11,14,17,19]}]}
```

## Two columns
<!-- layout: two-column -->

- Left point one
- Left point two

---

- Right point one
- Right point two
"#;

fn sheets() -> Value {
    json!([{
        "name": "Sales",
        "columns": [
            {"name": "Month", "type": "text"},
            {"name": "Tonnes", "type": "num"},
            {"name": "Price per kg", "type": "ugx"},
            {"name": "Revenue", "type": "ugx"},
            {"name": "Costs", "type": "ugx"},
            {"name": "Profit", "type": "ugx"},
            {"name": "Margin", "type": "pct"}
        ],
        "rows": [
            ["Sep", 11, 1100, "=B2*1000*C2", 9800000, "=D2-E2", "=F2/D2"],
            ["Oct", 14, 1130, "=B3*1000*C3", 12600000, "=D3-E3", "=F3/D3"],
            ["Nov", 17, 1150, "=B4*1000*C4", 15100000, "=D4-E4", "=F4/D4"],
            ["Dec", 19, 1150, "=B5*1000*C5", 16900000, "=D5-E5", "=F5/D5"],
            ["Total", "=SUM(B2:B5)", "", "=SUM(D2:D5)", "=SUM(E2:E5)", "=SUM(F2:F5)", "=F6/D6"]
        ]
    }, {
        "name": "Farmers",
        "columns": [
            {"name": "Group", "type": "text"},
            {"name": "Farmers", "type": "int"},
            {"name": "Share of supply", "type": "pct"},
            {"name": "Paid in 48h", "type": "bool"}
        ],
        "rows": [
            ["Mityana North", 48, 0.4, true],
            ["Mityana South", 41, 0.35, true],
            ["Masaka", 31, 0.25, false]
        ]
    }])
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let vault = std::path::PathBuf::from(args.next().expect("vault dir"));
    std::fs::create_dir_all(&vault).unwrap();
    let tools = create_author_tools(vault.clone(), None);
    let create = tool(&tools, "office_create");
    let export = tool(&tools, "office_export");
    let stress = std::env::args().nth(2).as_deref() == Some("stress");
    let jobs: Vec<(Value, &str)> = if stress {
        vec![
            (
                json!({"kind":"doc","title":"Quarterly review","content":STRESS_DOC}),
                "docx",
            ),
            (
                json!({"kind":"slides","title":"Stress deck","content":STRESS_DECK}),
                "pptx",
            ),
        ]
    } else {
        vec![
            (
                json!({"kind":"doc","title":"Matooke supply proposal","content":DOC}),
                "docx",
            ),
            (
                json!({"kind":"slides","title":"Kitende Fresh Foods update","content":DECK}),
                "pptx",
            ),
            (
                json!({"kind":"sheet","title":"Matooke sales 2026","sheets":sheets()}),
                "xlsx",
            ),
        ]
    };
    for (args, fmt) in jobs {
        let made = create.execute(args).await.expect("create");
        let note = made["note"].as_str().unwrap().to_string();
        for f in [fmt, "pdf", "png"] {
            let out = export.execute(json!({"path": note, "format": f})).await;
            match out {
                Ok(v) => {
                    println!("{note} -> {}: {}", v["web_path"], v["fidelity"]);
                    if let Some(w) = v.get("warnings") {
                        println!("   warnings: {w}");
                    }
                }
                Err(e) => println!("{note} -> {f}: ERROR {e}"),
            }
        }
    }
}
