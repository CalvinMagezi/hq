//! A DrawingML chart part (`chart1.xml`) as the JSON of a `chart` block, the form HQ draws itself
//! (`docs/CHART_BLOCKS.md`). Only the data is carried: type, title, axis titles, labels and
//! series. Colours, fonts and layout are not, because HQ draws every chart in its own look.
//!
//! A chart this cannot say faithfully gives `None` and the caller reports it as omitted: more
//! than the block's limits (50 labels, 6 series), a value the file does not hold, a series of a
//! different length, or a kind HQ has no drawing for (radar, stock, bubble, surface).

use std::collections::HashMap;

use roxmltree::Node;
use serde_json::{Value, json};

use super::package::{Package, is, parse_xml, resolve_part};
use crate::types::ConvertError;

pub(super) const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

const MAX_LABELS: usize = 50;
const MAX_SERIES: usize = 6;

/// The charts a part points to, as chart JSON by relationship id. A chart HQ cannot say is left
/// out, so the reader reports it as omitted. `dir` is the folder the part sits in.
pub fn load(
    pkg: &mut Package<'_>,
    dir: &str,
    rels: &HashMap<String, (String, bool)>,
    max: u32,
) -> Result<HashMap<String, String>, ConvertError> {
    let mut out = HashMap::new();
    for (id, (target, external)) in rels {
        if *external || !target.contains("charts/") {
            continue;
        }
        if let Some(xml) = pkg.read_text(&resolve_part(dir, target))?
            && let Some(json) = to_json(&xml, max)
        {
            out.insert(id.clone(), json);
        }
    }
    Ok(out)
}

pub fn to_json(xml: &str, max_nodes: u32) -> Option<String> {
    let doc = parse_xml(xml, false, max_nodes).ok()?;
    let chart = doc.descendants().find(|n| is(*n, C, "chart"))?;
    let area = chart.children().find(|n| is(*n, C, "plotArea"))?;
    let plot = area
        .children()
        .find(|n| n.is_element() && kind(*n).is_some())?;
    let mut ty = kind(plot)?.to_string();
    let grouping = plot
        .children()
        .find(|n| is(*n, C, "grouping"))
        .and_then(|n| n.attribute("val"))
        .unwrap_or("");
    if ty == "bar" && matches!(grouping, "stacked" | "percentStacked") {
        ty = "stacked".into();
    }
    let sers: Vec<Node<'_, '_>> = plot.children().filter(|n| is(*n, C, "ser")).collect();
    if sers.is_empty() || sers.len() > MAX_SERIES {
        return None;
    }
    let scatter = ty == "scatter";
    let (labels, xs) = if scatter {
        let xs = numbers(child_c(sers[0], "xVal")?)?;
        (
            xs.iter().map(|x| text_number(*x)).collect::<Vec<_>>(),
            Some(xs),
        )
    } else {
        (strings(child_c(sers[0], "cat")?)?, None)
    };
    if labels.is_empty() || labels.len() > MAX_LABELS {
        return None;
    }
    let mut series = Vec::new();
    for (i, ser) in sers.iter().enumerate() {
        let values = numbers(child_c(*ser, if scatter { "yVal" } else { "val" })?)?;
        if values.len() != labels.len() {
            return None;
        }
        let name = ser
            .children()
            .find(|n| is(*n, C, "tx"))
            .and_then(|tx| tx.descendants().find(|n| is(*n, C, "v")))
            .and_then(|v| v.text())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map_or_else(|| format!("Series {}", i + 1), str::to_string);
        series.push(json!({"name": name, "values": values}));
        if ty == "pie" || ty == "donut" {
            break;
        }
    }
    let mut out = json!({"type": ty, "labels": labels, "series": series});
    if let (Some(xs), Some(map)) = (xs, out.as_object_mut()) {
        map.insert("xValues".into(), json!(xs));
    }
    if let Some(t) = title_of(chart) {
        out["title"] = Value::String(t);
    }
    for (axis, field) in [("catAx", "xLabel"), ("valAx", "yLabel")] {
        let found = area
            .children()
            .filter(|n| is(*n, C, axis))
            .find_map(title_of);
        if let Some(t) = found {
            out[field] = Value::String(t);
        }
    }
    serde_json::to_string(&out).ok()
}

/// The HQ chart type of a plot element, if HQ can draw it.
pub(super) fn kind(n: Node<'_, '_>) -> Option<&'static str> {
    if n.tag_name().namespace() != Some(C) {
        return None;
    }
    Some(match n.tag_name().name() {
        "barChart" | "bar3DChart" => "bar",
        "lineChart" | "line3DChart" => "line",
        "areaChart" | "area3DChart" => "area",
        "pieChart" | "pie3DChart" => "pie",
        "doughnutChart" => "donut",
        "scatterChart" => "scatter",
        _ => return None,
    })
}

pub(super) fn child_c<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(*c, C, name))
}

pub(super) fn title_of(n: Node<'_, '_>) -> Option<String> {
    let t = child_c(n, "title")?;
    let text: String = t
        .descendants()
        .filter(|d| is(*d, A, "t"))
        .filter_map(|d| d.text())
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(120).collect())
}

/// The cached points of a `cat`, `val`, `xVal` or `yVal` element, by index. `None` when a point
/// the count promises is missing.
fn points(n: Node<'_, '_>) -> Option<Vec<String>> {
    let cache = n
        .descendants()
        .find(|d| is(*d, C, "numCache") || is(*d, C, "strCache"))?;
    let count: usize = child_c(cache, "ptCount")?.attribute("val")?.parse().ok()?;
    if count == 0 || count > MAX_LABELS {
        return None;
    }
    let mut out: Vec<Option<String>> = vec![None; count];
    for pt in cache.children().filter(|d| is(*d, C, "pt")) {
        let idx: usize = pt.attribute("idx")?.parse().ok()?;
        let v = child_c(pt, "v")?.text()?.trim().to_string();
        *out.get_mut(idx)? = Some(v);
    }
    out.into_iter().collect()
}

fn strings(n: Node<'_, '_>) -> Option<Vec<String>> {
    points(n).map(|p| {
        p.into_iter()
            .map(|s| s.chars().take(120).collect())
            .collect()
    })
}

fn numbers(n: Node<'_, '_>) -> Option<Vec<f64>> {
    points(n)?
        .into_iter()
        .map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect()
}

fn text_number(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A column chart with two series over three categories, as Word and PowerPoint write it.
    pub(crate) fn sample(kind: &str, extra: &str) -> String {
        format!(
            r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart>
<c:title><c:tx><c:rich><a:p><a:r><a:t>Revenue by quarter</a:t></a:r></a:p></c:rich></c:tx></c:title>
<c:plotArea><c:{kind}>{extra}
<c:ser><c:idx val="0"/><c:tx><c:strRef><c:f>S!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>2025</c:v></c:pt></c:strCache></c:strRef></c:tx>
<c:cat><c:strRef><c:f>S!$A$2:$A$4</c:f><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt><c:pt idx="2"><c:v>Q3</c:v></c:pt></c:strCache></c:strRef></c:cat>
<c:val><c:numRef><c:f>S!$B$2:$B$4</c:f><c:numCache><c:ptCount val="3"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>12.5</c:v></c:pt><c:pt idx="2"><c:v>9</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>
<c:ser><c:idx val="1"/><c:tx><c:v>2026</c:v></c:tx>
<c:cat><c:strRef><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt><c:pt idx="2"><c:v>Q3</c:v></c:pt></c:strCache></c:strRef></c:cat>
<c:val><c:numRef><c:numCache><c:ptCount val="3"/><c:pt idx="0"><c:v>11</c:v></c:pt><c:pt idx="1"><c:v>14</c:v></c:pt><c:pt idx="2"><c:v>13</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>
</c:{kind}><c:valAx><c:title><c:tx><c:rich><a:p><a:r><a:t>USD (thousands)</a:t></a:r></a:p></c:rich></c:tx></c:title></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
        )
    }

    fn parsed(xml: &str) -> Value {
        serde_json::from_str(&to_json(xml, 100_000).expect("a chart")).unwrap()
    }

    #[test]
    fn a_column_chart_keeps_its_labels_series_title_and_axis() {
        let v = parsed(&sample("barChart", r#"<c:grouping val="clustered"/>"#));
        assert_eq!(v["type"], "bar");
        assert_eq!(v["title"], "Revenue by quarter");
        assert_eq!(v["yLabel"], "USD (thousands)");
        assert_eq!(v["labels"], json!(["Q1", "Q2", "Q3"]));
        assert_eq!(v["series"][0]["name"], "2025");
        assert_eq!(v["series"][0]["values"], json!([10.0, 12.5, 9.0]));
        assert_eq!(v["series"][1]["name"], "2026");
    }

    #[test]
    fn grouping_and_kind_choose_the_type() {
        assert_eq!(
            parsed(&sample("barChart", r#"<c:grouping val="stacked"/>"#))["type"],
            "stacked"
        );
        assert_eq!(parsed(&sample("lineChart", ""))["type"], "line");
        assert_eq!(parsed(&sample("areaChart", ""))["type"], "area");
        let pie = parsed(&sample("pieChart", ""));
        assert_eq!(pie["type"], "pie");
        assert_eq!(
            pie["series"].as_array().unwrap().len(),
            1,
            "a pie draws one series"
        );
    }

    #[test]
    fn a_chart_that_cannot_be_said_faithfully_is_refused() {
        // A kind HQ has no drawing for.
        assert!(to_json(&sample("radarChart", ""), 100_000).is_none());
        // A value the file does not hold.
        let gap = sample("barChart", "").replacen(r#"<c:pt idx="1"><c:v>12.5</c:v></c:pt>"#, "", 1);
        assert!(to_json(&gap, 100_000).is_none());
        // A value that is not a number.
        let text = sample("barChart", "").replacen("<c:v>12.5</c:v>", "<c:v>n/a</c:v>", 1);
        assert!(to_json(&text, 100_000).is_none());
    }
}
