//! How long the request took, and which layers that time went to.

use flatline_core::{Analysis, Layer, LayerTime, texts};
use rune::{El, col, el, row, text};

use crate::controls::edge_right;
use crate::names;
use crate::state::State;
use crate::theme::*;

pub fn view(state: &State, analysis: &Analysis, layout: &Layout) -> El {
    let reds = state.reds();
    let coming_in = names::is_coming_in(analysis, state.window.now_ms.get());
    let (side, top) = layout.pick((18.0, 12.0), (20.0, 18.0));
    el().w(layout.left)
        .h(layout.band - 1.0)
        .child(
            row()
                .absolute(side, top)
                .w(layout.left - 1.0 - 2.0 * side)
                .justify_between()
                .child(figure(analysis, layout, reds, coming_in))
                .child(counts(analysis, layout)),
        )
        .child(layers(analysis, layout, reds, coming_in))
        .child(edge_right(HAIR))
}

fn figure(analysis: &Analysis, layout: &Layout, reds: Reds, coming_in: bool) -> El {
    let ms = analysis.totals.duration_ms;
    let (number, unit) = match ms {
        ms if ms >= 9995.0 => (format!("{:.1}", ms / 1000.0), "s"),
        ms if ms >= 999.5 => (format!("{:.2}", ms / 1000.0), "s"),
        ms => (format!("{ms:.0}"), "ms"),
    };
    let (size, line, unit_size, unit_line) = match layout.size {
        Size::Small => (60.0, 56.0, 18.0, 20.0),
        Size::Medium | Size::Large => (72.0, 66.0, 22.0, 22.0),
        Size::Huge => (86.0, 78.0, 22.0, 22.0),
    };
    let partial = analysis.request.partial;
    let ink = color(if partial && reds == Reds::LIVE {
        SECOND
    } else {
        reds.ink
    });
    let so_far = coming_in.then(|| text("so far").font(ui(13.0, 18.0, 500.0)).color(ink).ml(8.0));
    row()
        .key("figure")
        .label(texts::time(ms))
        .items_baseline()
        .ml(-4.0)
        .child(
            text(number)
                .font(ui(size, line, 800.0).tracking(size * -0.035))
                .color(ink),
        )
        .child(text(unit).font(ui(unit_size, unit_line, 600.0)).color(ink).ml(5.0))
        .children(so_far)
}

fn counts(analysis: &Analysis, layout: &Layout) -> El {
    let (height, size, line) = match layout.size {
        Size::Small => (56.0, 13.0, 15.0),
        Size::Medium | Size::Large => (66.0, 13.5, 17.0),
        Size::Huge => (78.0, 13.5, 19.0),
    };
    let totals = &analysis.totals;
    let mut rows = vec![(totals.queries, "query", "queries"), (totals.spans, "span", "spans")];
    rows.extend(totals.templates.as_ref().map(|t| (t.renders, "template", "templates")));
    rows.extend(
        totals
            .files
            .as_ref()
            .map(|f| (f.lookups, "file lookup", "file lookups")),
    );
    let numbers = rows.iter().map(|(n, ..)| {
        text(texts::count(*n))
            .font(figures(size, line, 700.0))
            .color(color(INK))
    });
    let words = rows.iter().map(|(n, one, many)| {
        text(if *n == 1 { *one } else { *many })
            .font(ui(size, line, 400.0))
            .color(color(SOFT))
    });
    row()
        .key("counts")
        .min_h(height)
        .items_center()
        .gap(7.0)
        .child(col().items_end().children(numbers))
        .child(col().children(words))
}

/// A bar with a drip for every layer, as long as its share of the time.
fn layers(analysis: &Analysis, layout: &Layout, reds: Reds, coming_in: bool) -> El {
    let (side, top, bottom) = match layout.size {
        Size::Small => (18.0, 80.0, 8.0),
        Size::Medium | Size::Large => (20.0, 102.0, 14.0),
        Size::Huge => (20.0, 116.0, 14.0),
    };
    let room = layout.band - top - bottom - 4.0;
    let times = analysis.layers.iter().filter_map(|layer| layer.time);
    let most = times.map(|time| time.ms).fold(0.0, f64::max);
    let measured = analysis.layers.iter().all(|layer| layer.time.is_some());
    let layers = analysis.layers.iter().map(|row| {
        let ms = row.time.map_or(0.0, |time| time.ms);
        let long = if ms > 0.0 {
            ((ms / most) as f32 * room).round().max(3.0)
        } else {
            0.0
        };
        layer(row, long, measured, analysis, layout, reds, coming_in)
    });
    el().key("layers")
        .absolute(side, top)
        .w(layout.left - 1.0 - 2.0 * side)
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), None)
                .h(3.0)
                .fill(color(reds.bar)),
        )
        .child(row().w_full().pt(3.0).justify_between().children(layers))
}

/// `long`: the drip. `measured`: whether all layers are.
fn layer(
    row: &LayerTime,
    long: f32,
    measured: bool,
    analysis: &Analysis,
    layout: &Layout,
    reds: Reds,
    coming_in: bool,
) -> El {
    let name = match row.layer {
        Layer::Database => "Database",
        Layer::Templates => "Templates",
        Layer::Files => "Files",
        Layer::Http => "HTTP",
        Layer::Php if !measured => layout.pick("Rest", "The rest"),
        Layer::Php if layout.left < 400.0 => "PHP",
        Layer::Php => "PHP/other",
    };
    let (indent, top, width) = layout.pick((11.0, 6.0, 5.0), (13.0, 7.0, 6.0));
    let small = layout.pick(ui(12.0, 14.0, 400.0), ui(13.0, 15.0, 400.0));
    let big = match layout.size {
        Size::Small => ui(14.0, 17.0, 700.0),
        Size::Huge => ui(18.0, 24.0, 700.0),
        _ => ui(16.0, 21.0, 700.0),
    };
    let soft = |words: &str, style| text(words).font(style).color(color(SOFT));
    let column = col().key(name).pt(top).pl(indent);
    let Some(time) = row.time else {
        let style = ui(11.0, 14.0, 400.0);
        // The totals come with the last span.
        let missing = match (analysis.request.partial, coming_in) {
            (_, true) => "in yet",
            (true, false) => "received",
            (false, false) => "measured",
        };
        return column
            .help(format!("{name}: not {}", missing.to_lowercase()))
            .child(soft(name, style))
            .child(soft("not", style))
            .child(soft(missing, style));
    };
    let share = match time.percent {
        _ if time.ms > 0.0 && time.ms < analysis.totals.duration_ms * 0.01 => "<1%".to_owned(),
        percent => format!("{percent}%"),
    };
    let ms = if time.ms > 0.0 {
        texts::time(time.ms)
    } else {
        "none".to_owned()
    };
    let what = match row.layer {
        Layer::Php if measured => " PHP code outside the other four.",
        Layer::Php => " Everything else, templates and files included.",
        _ => "",
    };
    // Starts behind the bar, so that a short drip has a round end too.
    let drip = el()
        .absolute(0.0, -3.0)
        .size(width, long + 3.0)
        .corners([0.0, 0.0, 3.0, 3.0])
        .fill(color(reds.bar));
    column
        .help(format!(
            "{name}: {ms}, {share} of the request.{what} Each moment counts for one layer only."
        ))
        .children((long > 0.0).then_some(drip))
        .child(soft(name, small))
        .child(text(share).font(big).color(color(INK)))
        .child(soft(&ms, small.features("'tnum' 1")))
}
