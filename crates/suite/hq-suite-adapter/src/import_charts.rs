//! The charts of an imported workbook, as `plot` blocks over the imported cells (so a chart keeps
//! following its data, and goes back out as a native chart). One plot per series, because a plot
//! draws one. A chart that cannot be said this way is counted and left out: another kind, a series
//! that does not read one column of cells with the header just above it, more rows than a chart
//! takes, a tab that was not imported.

use hq_convert::ingest::{CellRange, WorkbookChart};
use hq_suite_calc::column_name;
use hq_suite_md::{BlockType, TypedBlock};

/// Most labels a bar or line chart takes, and a pie or donut.
const MAX_LABELS: u32 = 50;
const MAX_SLICES: u32 = 12;

pub struct PlotPlan {
    /// Index of the tab the plot reads.
    pub tab: usize,
    ty: String,
    from: String,
    x: String,
    y: String,
    title: Option<String>,
}

impl PlotPlan {
    /// The block text. `stem` names this note, for a plot that reads a tab other than the first
    /// (a plot with no note named reads the first sheet block).
    pub fn render(&self, stem: &str, sheet_name: &str) -> String {
        let from = if self.tab == 0 {
            self.from.clone()
        } else {
            format!("[[{stem}#{sheet_name}]]!{}", self.from)
        };
        let mut attrs = vec![
            ("type", self.ty.as_str()),
            ("from", from.as_str()),
            ("x", self.x.as_str()),
            ("y", self.y.as_str()),
        ];
        if let Some(t) = &self.title {
            attrs.push(("title", t.as_str()));
        }
        TypedBlock::new(BlockType::Plot, &attrs, "").render("\n")
    }
}

/// What came of the charts: the plots, and how many charts of the file were left out.
pub struct Planned {
    pub plots: Vec<PlotPlan>,
    pub found: usize,
    pub kept: usize,
}

/// `tabs` are the imported tabs' names; `texts[tab]` is each tab's grid of cell text with the
/// header row first.
pub fn plan(charts: &[WorkbookChart], tabs: &[String], texts: &[Vec<Vec<String>>]) -> Planned {
    let mut plots = Vec::new();
    let mut kept = 0;
    for chart in charts {
        let before = plots.len();
        let limit = if chart.kind == "pie" || chart.kind == "donut" {
            MAX_SLICES
        } else {
            MAX_LABELS
        };
        let take = if limit == MAX_SLICES {
            1
        } else {
            chart.series.len()
        };
        for (i, s) in chart.series.iter().take(take).enumerate() {
            let (Some(cat), Some(val)) = (&s.categories, &s.values) else {
                continue;
            };
            let Some(plot) = one(chart, i, cat, val, limit, tabs, texts) else {
                continue;
            };
            plots.push(plot);
        }
        // A chart counts as kept when every series it holds became a plot, up to what a plot
        // takes: a pie with two series keeps its first, which is all a pie draws.
        if plots.len() - before == take {
            kept += 1;
        }
    }
    Planned {
        plots,
        found: charts.len(),
        kept,
    }
}

fn one(
    chart: &WorkbookChart,
    index: usize,
    cat: &CellRange,
    val: &CellRange,
    limit: u32,
    tabs: &[String],
    texts: &[Vec<Vec<String>>],
) -> Option<PlotPlan> {
    let single = |r: &CellRange| r.col1 == r.col2;
    if cat.sheet != val.sheet
        || !single(cat)
        || !single(val)
        || cat.row1 != val.row1
        || cat.row2 != val.row2
        || cat.row1 != 2
        || cat.row2 - cat.row1 + 1 > limit
        || cat.col1 == val.col1
    {
        return None;
    }
    let tab = tabs.iter().position(|t| *t == cat.sheet)?;
    // A sheet name that cannot sit inside `[[ ]]` is not named from a plot.
    if tab != 0
        && cat
            .sheet
            .chars()
            .any(|c| c.is_control() || matches!(c, '[' | ']' | '|' | '#'))
    {
        return None;
    }
    let header = texts[tab].first()?;
    let name_at = |col: u32| header.get(col as usize - 1).map(|s| s.trim().to_string());
    let (x, y) = (name_at(cat.col1)?, name_at(val.col1)?);
    if x.is_empty() || y.is_empty() || x.eq_ignore_ascii_case(&y) {
        return None;
    }
    // (`row1 == 2` above: the plot finds a column by the text of the range's first row, so the
    // row just above the data must be the tab's header row.)
    let (c1, c2) = (cat.col1.min(val.col1), cat.col1.max(val.col1));
    // No other column of the range may carry either name.
    let twice = |name: &str| {
        (c1..=c2)
            .filter(|c| {
                header
                    .get(*c as usize - 1)
                    .is_some_and(|h| h.trim().eq_ignore_ascii_case(name))
            })
            .count()
            > 1
    };
    if twice(&x) || twice(&y) {
        return None;
    }
    let from = format!(
        "{}1:{}{}",
        column_name(c1 - 1),
        column_name(c2 - 1),
        cat.row2
    );
    let series_name = chart.series[index]
        .name
        .clone()
        .or_else(|| {
            let r = chart.series[index].name_ref.as_ref()?;
            let t = texts.get(tabs.iter().position(|t| *t == r.sheet)?)?;
            t.get(r.row1 as usize - 1)?
                .get(r.col1 as usize - 1)
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty());
    let title = match (&chart.title, &series_name, chart.series.len() > 1) {
        (Some(t), Some(s), true) => Some(format!("{t}: {s}")),
        (Some(t), _, _) => Some(t.clone()),
        (None, Some(s), true) => Some(s.clone()),
        _ => None,
    };
    Some(PlotPlan {
        tab,
        ty: chart.kind.clone(),
        from,
        x,
        y,
        title,
    })
}
