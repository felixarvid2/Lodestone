//! Grid exposes the computed track list, and for a grid container with a box the used sizes of its
//! tracks ([`used`]).
use super::{ident, lp, px, scalar, string};
use crate::{
    ComputedStyle, FitTolerance, GridAutoFlow, GridLine, GridTemplateAreas, LanesAxis,
    TemplateExtra, TrackBreadth, TrackSize,
};
use std::collections::BTreeMap;

fn breadth(b: &TrackBreadth) -> String {
    match b {
        TrackBreadth::FitContent(v) => format!("fit-content({})", lp(v.clone())),
        TrackBreadth::Auto => "auto".into(),
        TrackBreadth::Length(v) => lp(v.clone()),
        TrackBreadth::CalcSize(c) => super::calc_size_text(c),
        TrackBreadth::Fr(f) => format!("{}fr", scalar(*f)),
        TrackBreadth::MaxContent => "max-content".into(),
        TrackBreadth::MinContent => "min-content".into(),
    }
}
fn track(t: &TrackSize) -> String {
    if t.min == t.max
        || matches!(
            (&t.min, &t.max),
            (
                TrackBreadth::Auto,
                TrackBreadth::Fr(_) | TrackBreadth::FitContent(_)
            )
        )
    {
        breadth(&t.max)
    } else {
        format!("minmax({}, {})", breadth(&t.min), breadth(&t.max))
    }
}
pub(super) fn automatic(tracks: &[TrackSize]) -> String {
    if tracks.is_empty() {
        "auto".into()
    } else {
        tracks.iter().map(track).collect::<Vec<_>>().join(" ")
    }
}
pub(super) fn line(l: &GridLine) -> String {
    match l {
        GridLine::Auto => "auto".into(),
        GridLine::Line(i) => i.to_string(),
        GridLine::Span(n) => format!("span {n}"),
        GridLine::Ident(n) => ident(n),
        GridLine::Named { name, n } => format!("{n} {}", ident(name)),
        GridLine::SpanNamed { name, n: 1 } => format!("span {}", ident(name)),
        GridLine::SpanNamed { name, n } => format!("span {n} {}", ident(name)),
    }
}
pub(super) fn flow(flow: GridAutoFlow) -> &'static str {
    match flow {
        GridAutoFlow::Row => "row",
        GridAutoFlow::Column => "column",
        GridAutoFlow::RowDense => "row dense",
        GridAutoFlow::ColumnDense => "column dense",
    }
}
pub(super) fn lanes(s: &ComputedStyle) -> String {
    let d = s.grid_lanes_direction;
    let mut tokens = Vec::new();
    match d.axis {
        LanesAxis::Normal => {}
        LanesAxis::Row => tokens.push("row"),
        LanesAxis::Column => tokens.push("column"),
    };
    if d.track_reverse {
        tokens.push("track-reverse")
    }
    if d.fill_reverse {
        tokens.push("fill-reverse")
    }
    if tokens.is_empty() {
        "normal".into()
    } else {
        tokens.join(" ")
    }
}
pub(super) fn tolerance(s: &ComputedStyle) -> String {
    match &s.fit_tolerance {
        FitTolerance::Normal => "normal".into(),
        FitTolerance::Infinite => "infinite".into(),
        FitTolerance::Size(v) => lp(v.clone()),
    }
}

// The line at an auto-repeat can have two separate sets of names. Preserve
// their order even when the repeat is the entire explicit template.
type Names = BTreeMap<(bool, usize), Vec<String>>;
fn names(e: &TemplateExtra) -> Names {
    let mut names = Names::new();
    for (i, n, after) in &e.names {
        names.entry((*after, *i)).or_default().push(ident(n));
    }
    names
}
fn block(names: &[String]) -> String {
    format!("[{}]", names.join(" "))
}
fn subgrid(e: &TemplateExtra) -> String {
    let names = names(e);
    let mut out = vec!["subgrid".into()];
    for tail in [false, true] {
        if tail && !e.auto_names.is_empty() {
            let blocks = e
                .auto_names
                .iter()
                .map(|list| block(&list.iter().map(|n| ident(n)).collect::<Vec<_>>()))
                .collect::<Vec<_>>();
            out.push(format!("repeat(auto-fill, {})", blocks.join(" ")));
        }
        let mut line = 0;
        for (&(_, i), list) in names.range((tail, 0)..=(tail, usize::MAX)) {
            if i >= crate::MAX_GRID_LINE_NAMES {
                return String::new();
            }
            while line < i {
                out.push("[]".into());
                line += 1
            }
            out.push(block(list));
            line += 1;
        }
    }
    out.join(" ")
}

fn track_list(
    tracks: &[TrackSize],
    names: &Names,
    repeat: Option<(usize, String)>,
    rows: &[String],
) -> String {
    let mut tokens = Vec::new();
    for i in 0..=tracks.len().max(rows.len()) {
        if let Some(list) = names.get(&(false, i)) {
            tokens.push(block(list))
        }
        if let Some((at, value)) = &repeat
            && *at == i
        {
            tokens.push(value.clone())
        }
        if let Some(list) = names.get(&(true, i)) {
            tokens.push(block(list))
        }
        if let Some(row) = rows.get(i) {
            tokens.push(row.clone())
        }
        if let Some(t) = tracks.get(i) {
            tokens.push(track(t))
        }
    }
    if tokens.is_empty() {
        "none".into()
    } else {
        tokens.join(" ")
    }
}
// Numeric repeat() shares names in the computed style. Charge every
// occurrence before allocating text for the expanded list, including names
// on either side of an auto repeat and the pattern of a subgrid.
fn names_fit(e: &TemplateExtra) -> bool {
    let mut budget = MAX_AREA_BYTES;
    let ordinary = e.names.iter().map(|(_, n, _)| n);
    let repeat = e.repeat.iter().flat_map(|r| r.names.iter().map(|(_, n)| n));
    for name in ordinary.chain(repeat).chain(e.auto_names.iter().flatten()) {
        let Some(left) = budget.checked_sub(name.len()) else {
            return false;
        };
        budget = left;
    }
    true
}
pub(super) fn template(tracks: &[TrackSize], extra: Option<&TemplateExtra>) -> String {
    let Some(e) = extra else {
        return track_list(tracks, &Names::new(), None, &[]);
    };
    if !names_fit(e) {
        return String::new();
    }
    if e.masonry {
        return "masonry".into();
    }
    if e.subgrid {
        return subgrid(e);
    }
    let repeat = e.repeat.as_ref().map(|r| {
        let mut names = Names::new();
        for (i, n) in &r.names {
            names.entry((false, *i)).or_default().push(ident(n))
        }
        let pattern = track_list(&r.tracks, &names, None, &[]);
        let kind = if r.fit { "auto-fit" } else { "auto-fill" };
        (r.at, format!("repeat({kind}, {pattern})"))
    });
    track_list(tracks, &names(e), repeat, &[])
}

/// The used sizes (CSS px) of the tracks of one axis of a grid container, with `lead` implicit ones
/// before the explicit ones and the auto repeat repeated `repeats` times: `[a] 100px [b] 50px`.
pub fn used(
    style: &ComputedStyle,
    columns: bool,
    sizes: &[f32],
    lead: usize,
    repeats: usize,
) -> String {
    let (len, extra) = if columns {
        (
            style.grid_template_columns.len(),
            style.grid_columns_extra.as_deref(),
        )
    } else {
        (
            style.grid_template_rows.len(),
            style.grid_rows_extra.as_deref(),
        )
    };
    let mut named: Vec<(usize, &str)> = Vec::new();
    if let Some(e) = extra.filter(|e| names_fit(e)) {
        let (at, each) = e
            .repeat
            .as_ref()
            .map_or((len, 0), |r| (r.at, r.tracks.len()));
        let after =
            |line: usize, after: bool| e.repeat.is_some() && (line > at || (line == at && after));
        named.extend(
            e.names
                .iter()
                .filter(|n| !after(n.0, n.2))
                .map(|n| (n.0, &*n.1)),
        );
        if let Some(r) = &e.repeat {
            for k in 0..repeats {
                named.extend(r.names.iter().map(|n| (at + k * each + n.0, &*n.1)));
            }
        }
        named.extend(
            e.names
                .iter()
                .filter(|n| after(n.0, n.2))
                .map(|n| (n.0 + each * repeats, &*n.1)),
        );
        // Within a line the order of the template holds.
        named.sort_by_key(|n| n.0);
    }
    let mut named = named.into_iter().peekable();
    let mut tokens = Vec::with_capacity(sizes.len());
    for i in 0..=sizes.len() {
        let mut list = Vec::new();
        while let Some(n) = named.next_if(|n| n.0 + lead <= i) {
            list.push(ident(n.1));
        }
        if !list.is_empty() {
            tokens.push(block(&list));
        }
        tokens.extend(sizes.get(i).map(|v| px(*v)));
    }
    if sizes.is_empty() {
        "none".into()
    } else {
        tokens.join(" ")
    }
}
pub(super) fn columns(s: &ComputedStyle) -> String {
    template(&s.grid_template_columns, s.grid_columns_extra.as_deref())
}
pub(super) fn rows(s: &ComputedStyle) -> String {
    template(&s.grid_template_rows, s.grid_rows_extra.as_deref())
}

// A small list of named rectangles can describe a much larger string matrix.
// Expand only one row at a time, checking its size before joining the cells.
const MAX_AREA_BYTES: usize = 1 << 20;
fn area_rows(a: &GridTemplateAreas) -> Option<Vec<String>> {
    if a.cols > crate::MAX_GRID_TEMPLATE_TRACKS || a.rows > crate::MAX_GRID_TEMPLATE_TRACKS {
        return None;
    }
    let mut result = Vec::new();
    let mut budget = MAX_AREA_BYTES;
    let mut cells = vec!["."; a.cols];
    for i in 0..a.rows {
        cells.fill(".");
        for area in &a.areas {
            if (area.row_start..area.row_end).contains(&i) {
                cells
                    .get_mut(area.col_start..area.col_end)?
                    .fill(area.name.as_ref());
            }
        }
        let bytes = cells
            .iter()
            .try_fold(a.cols.saturating_sub(1), |n, v| n.checked_add(v.len()))?;
        if bytes > budget {
            return None;
        }
        let row = string(&cells.join(" "));
        budget = budget.checked_sub(row.len() + usize::from(i > 0))?;
        result.push(row);
    }
    Some(result)
}
pub(super) fn areas(s: &ComputedStyle) -> String {
    match s.grid_template_areas.as_deref() {
        None => "none".into(),
        Some(a) => area_rows(a).map(|r| r.join(" ")).unwrap_or_default(),
    }
}
pub(super) fn template_shorthand(s: &ComputedStyle) -> String {
    let cols = columns(s);
    if cols.is_empty() || s.grid_rows_extra.as_deref().is_some_and(|e| !names_fit(e)) {
        return String::new();
    }
    if let Some(a) = &s.grid_template_areas {
        if s.grid_rows_extra
            .as_ref()
            .is_some_and(|e| e.subgrid || e.repeat.is_some())
            || s.grid_columns_extra
                .as_ref()
                .is_some_and(|e| e.subgrid || e.repeat.is_some())
            || s.grid_template_rows.len() > a.rows
        {
            return String::new();
        }
        let Some(areas) = area_rows(a) else {
            return String::new();
        };
        let names = s.grid_rows_extra.as_deref().map(names).unwrap_or_default();
        let list = track_list(&s.grid_template_rows, &names, None, &areas);
        if cols == "none" {
            list
        } else {
            format!("{list} / {cols}")
        }
    } else {
        let r = rows(s);
        if r == "none" && cols == "none" {
            "none".into()
        } else {
            format!("{r} / {cols}")
        }
    }
}
