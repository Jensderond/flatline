//! How long the request took, and which layers that time went to.

use flatline_core::{Analysis, Layer, LayerTime, SpanCount, texts};
use rune::{El, col, el, row, text};

use crate::compare;
use crate::controls::edge_right;
use crate::names;
use crate::state::State;
use crate::theme::*;

pub fn view(state: &State, analysis: &Analysis, layout: &Layout) -> El {
    let reds = state.reds();
    let coming_in = names::is_coming_in(analysis, state.window.now_ms.get());
    let pinned = compare::beside(state).map(AsRef::as_ref);
    let (side, top) = layout.pick((18.0, 12.0), (20.0, 18.0));
    el().w(layout.left)
        .h(layout.band - 1.0)
        .child(
            row()
                .absolute(side, top)
                .w(layout.left - 1.0 - 2.0 * side)
                .justify_between()
                .child(figure(analysis, layout, reds, coming_in))
                .child(counts(analysis, pinned, layout)),
        )
        .child(match pinned {
            Some(pinned) => pairs(state, analysis, pinned, layout),
            None => layers(analysis, layout, reds, coming_in),
        })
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
                .color(ink)
                .a11y_hidden(),
        )
        .child(
            text(unit)
                .font(ui(unit_size, unit_line, 600.0))
                .color(ink)
                .ml(5.0)
                .a11y_hidden(),
        )
        .children(so_far)
}

fn counts(analysis: &Analysis, pinned: Option<&Analysis>, layout: &Layout) -> El {
    let totals = &analysis.totals;
    // One figure more has to fit above the bar too.
    let (height, size, line) = match (layout.size, totals.answer) {
        (Size::Small, None) => (56.0, 13.0, 15.0),
        (Size::Small, Some(_)) => (56.0, 12.5, 13.0),
        (Size::Medium | Size::Large, None) => (66.0, 13.5, 17.0),
        (Size::Medium | Size::Large, Some(_)) => (66.0, 13.0, 15.0),
        (Size::Huge, None) => (78.0, 13.5, 19.0),
        (Size::Huge, Some(_)) => (78.0, 13.5, 17.0),
    };
    let mut rows = vec![(totals.queries, "query", "queries")];
    if analysis.too_large.is_some() {
        // What it did isn't known, and maybe not even how many spans it has.
        rows.clear();
    }
    if pinned.is_none() && analysis.too_large != Some(SpanCount::Unknown) {
        rows.push((totals.spans, "span", "spans"));
    }
    rows.extend(totals.templates.as_ref().map(|t| (t.renders, "template", "templates")));
    rows.extend(
        totals
            .files
            .as_ref()
            .map(|f| (f.lookups, "file lookup", "file lookups")),
    );
    let mut said: Vec<String> = rows
        .iter()
        .map(|(n, one, many)| texts::counted(*n, one, many))
        .collect();
    let size_of_answer = totals.answer.map(|answer| texts::size_parts(answer.bytes));
    said.extend(totals.answer.map(|answer| texts::size(answer.bytes)));
    if analysis.too_large.is_some() {
        said = vec![texts::spans(analysis)];
    }
    said.extend(pinned.map(|pinned| format!("pinned {}", texts::time(pinned.totals.duration_ms))));
    let number = |words: String, ink: u32| text(words).font(figures(size, line, 700.0)).color(color(ink));
    let word = |words: &'static str| text(words).font(ui(size, line, 400.0)).color(color(SOFT));
    let before = pinned.map(|pinned| number(texts::time(pinned.totals.duration_ms), SECOND));
    let more = if analysis.too_large == Some(SpanCount::AtLeast) {
        "+"
    } else {
        ""
    };
    let numbers = rows
        .iter()
        .map(|(n, ..)| number(format!("{}{more}", texts::count(*n)), INK));
    let bytes = size_of_answer.iter().map(|(bytes, _)| number(bytes.clone(), INK));
    let numbers: Vec<El> = before.into_iter().chain(numbers).chain(bytes).collect();
    let words = rows.iter().map(|(n, one, many)| word(if *n == 1 { one } else { many }));
    let words = words.chain(size_of_answer.iter().map(|(_, unit)| word(unit)));
    let words: Vec<El> = pinned.map(|_| word("pinned")).into_iter().chain(words).collect();
    row()
        .key("counts")
        .label(said.join(", "))
        .min_h(height)
        .items_center()
        .gap(7.0)
        .child(col().items_end().children(numbers).a11y_hidden())
        .child(col().children(words).a11y_hidden())
}

/// A bar with a drip for every layer, as long as its share of the time.
fn layers(analysis: &Analysis, layout: &Layout, reds: Reds, coming_in: bool) -> El {
    let times = analysis.layers.iter().filter_map(|layer| layer.time);
    let most = times.map(|time| time.ms).fold(0.0, f64::max);
    let measured = analysis.layers.iter().all(|layer| layer.time.is_some());
    let layers = analysis.layers.iter().map(|row| {
        let long = drip_length(row.time.map_or(0.0, |time| time.ms), most, layout);
        layer(row, long, measured, analysis, layout, reds, coming_in)
    });
    bar(layers, layout, reds)
}

/// `most`: the time of the longest drip.
fn drip_length(ms: f64, most: f64, layout: &Layout) -> f32 {
    let (_, top, bottom) = room(layout);
    let long = layout.band - top - bottom - 4.0;
    if ms > 0.0 {
        ((ms / most) as f32 * long).round().max(3.0)
    } else {
        0.0
    }
}

/// Around the layers: at both sides, above and below.
fn room(layout: &Layout) -> (f32, f32, f32) {
    match layout.size {
        Size::Small => (18.0, 80.0, 8.0),
        Size::Medium | Size::Large => (20.0, 102.0, 14.0),
        Size::Huge => (20.0, 116.0, 14.0),
    }
}

fn bar(layers: impl Iterator<Item = El>, layout: &Layout, reds: Reds) -> El {
    let (side, top, _) = room(layout);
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

/// Starts behind the bar, so that a short drip has a round end too.
fn drip(x: f32, width: f32, long: f32, ink: u32) -> Option<El> {
    let drip = el()
        .absolute(x, -3.0)
        .size(width, long + 3.0)
        .corners([0.0, 0.0, 3.0, 3.0])
        .fill(color(ink));
    (long > 0.0).then_some(drip)
}

fn ms_or_none(ms: f64) -> String {
    if ms > 0.0 { texts::time(ms) } else { "none".to_owned() }
}

/// Two drips for every layer, this request and the pinned one. Their length is time, on one scale for all.
fn pairs(state: &State, now: &Analysis, pinned: &Analysis, layout: &Layout) -> El {
    // A layer that one of the two didn't measure is part of its PHP time there, so it has to be in both.
    let both = |i: usize| Some([now.layers[i].time?.ms, pinned.layers[i].time?.ms]);
    let all = |analysis: &Analysis| -> f64 { analysis.layers.iter().filter_map(|row| row.time).map(|t| t.ms).sum() };
    let shown: Vec<Option<[f64; 2]>> = (0..now.layers.len()).map(both).collect();
    let complete = shown.iter().all(Option::is_some);
    let other = |i: usize| now.layers[i].layer != Layer::Php;
    let times = |i: usize| {
        if complete || other(i) {
            return shown[i];
        }
        let apart = (0..shown.len()).filter(|i| other(*i)).filter_map(|i| shown[i]);
        let rest = [all(now), all(pinned)];
        Some(apart.fold(rest, |rest, ms| [rest[0] - ms[0], rest[1] - ms[1]]))
    };
    let times: Vec<Option<[f64; 2]>> = (0..shown.len()).map(times).collect();
    let most = times.iter().flatten().flatten().copied().fold(0.0, f64::max);
    let look = Pair {
        most,
        complete,
        reds: state.reds(),
    };
    let columns = now.layers.iter().zip(times).map(|(row, times)| {
        let name = match row.layer {
            Layer::Php if complete && layout.left < 440.0 => "PHP",
            layer => name_of(layer, complete, layout),
        };
        pair(row.layer, name, times, look, layout)
    });
    bar(columns, layout, look.reds)
}

/// What all pairs of drips have in common.
#[derive(Clone, Copy)]
struct Pair {
    /// The time of the longest drip.
    most: f64,
    /// Whether both requests measured all layers.
    complete: bool,
    reds: Reds,
}

fn pair(layer: Layer, name: &'static str, times: Option<[f64; 2]>, look: Pair, layout: &Layout) -> El {
    let (small, big) = match layout.size {
        Size::Small => (ui(11.2, 14.0, 400.0), ui(12.0, 16.0, 700.0)),
        Size::Medium => (ui(11.5, 15.0, 400.0), ui(12.5, 19.0, 700.0)),
        _ => (ui(11.5, 15.0, 400.0), ui(13.5, 19.0, 700.0)),
    };
    let (width, second) = if layout.size < Size::Large {
        (5.0, 7.0)
    } else {
        (6.0, 8.0)
    };
    // The tip of the column says all of it.
    let soft = |words: String, style| text(words).font(style).color(color(SOFT)).a11y_hidden();
    let column = col()
        .key(name)
        .pt(layout.pick(6.0, 7.0))
        .pl(if layout.left < 440.0 { 17.0 } else { 20.0 });
    let Some([now, pinned]) = times else {
        let style = ui(11.0, 14.0, 400.0);
        return column
            .help(format!("{name}: not measured in both requests"))
            .child(soft(name.to_owned(), style))
            .child(soft("not".to_owned(), style))
            .child(soft("measured".to_owned(), style));
    };
    column
        .help(format!(
            "{name}: {}, pinned {}.{} Each moment counts only once.",
            ms_or_none(now),
            ms_or_none(pinned),
            about(layer, look.complete)
        ))
        .children(drip(0.0, width, drip_length(now, look.most, layout), look.reds.bar))
        .children(drip(second, width, drip_length(pinned, look.most, layout), SECOND_DIM))
        .child(soft(name.to_owned(), small))
        .child(text(ms_or_none(now)).font(big).color(color(INK)).a11y_hidden())
        .child(soft(ms_or_none(pinned), small.features("'tnum' 1")))
}

/// `measured`: whether all layers are.
fn name_of(layer: Layer, measured: bool, layout: &Layout) -> &'static str {
    match layer {
        Layer::Php if !measured => layout.pick("Rest", "The rest"),
        Layer::Php if layout.left < 400.0 => "PHP",
        layer => layer.name(),
    }
}

fn about(layer: Layer, measured: bool) -> &'static str {
    match layer {
        Layer::Php if measured => " PHP outside the other four.",
        Layer::Php => " Everything else, templates and files included.",
        _ => "",
    }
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
    let name = name_of(row.layer, measured, layout);
    let (indent, top, width) = layout.pick((11.0, 6.0, 5.0), (13.0, 7.0, 6.0));
    let small = layout.pick(ui(12.0, 14.0, 400.0), ui(13.0, 15.0, 400.0));
    let big = match layout.size {
        Size::Small => ui(14.0, 17.0, 700.0),
        Size::Huge => ui(18.0, 24.0, 700.0),
        _ => ui(16.0, 21.0, 700.0),
    };
    // The tip of the column says all of it.
    let soft = |words: &str, style| text(words).font(style).color(color(SOFT)).a11y_hidden();
    let column = col().key(name).pt(top).pl(indent);
    let Some(time) = row.time else {
        let style = ui(11.0, 14.0, 400.0);
        // The totals come with the last span.
        let missing = match (analysis.request.partial, coming_in) {
            _ if analysis.too_large.is_some() => "read",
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
    let (ms, what) = (ms_or_none(time.ms), about(row.layer, measured));
    column
        .help(format!(
            "{name}: {ms}, {share} of the request.{what} Each moment counts only once."
        ))
        .children(drip(0.0, width, long, reds.bar))
        .child(soft(name, small))
        .child(text(share).font(big).color(color(INK)).a11y_hidden())
        .child(soft(&ms, small.features("'tnum' 1")))
}
