//! The rows on screen: names on the left, bars under the heartbeat, and all about the selected row below them.

use std::rc::Rc;

use flatline_core::{Analysis, Finding, Kind, Layer, Work, shorten, texts};
use rune::{El, GrowthSpec, Icon, ScrollSpec, Shape, Span, TextStyle, Tx, col, el, rich, row, text};

use super::rows::{Line, Rows, What};
use super::{finding, stretch, toggle_text};
use crate::beat::Scale;
use crate::controls::{Look, button, edge_below, edge_right, icons, tile};
use crate::findings::in_group;
use crate::names;
use crate::state::{Pane, State};
use crate::theme::*;

const ROW: f32 = 26.0;
const TIME: f32 = 62.0;
const OWN: f32 = 66.0;
const SMALL: TextStyle = figures(12.0, 18.0, 400.0);

/// Under the tabs.
pub(crate) fn view(state: &State, analysis: &Analysis, layout: &Layout) -> El {
    let Some(rows) = state.rows() else { return el() };
    let selected = state.row(&rows);
    let list = col()
        .key("trace-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            rows.lines.len(),
            ROW,
            {
                let rows = rows.clone();
                move |_: &State, at| element_key(rows.lines[at].key).into()
            },
            {
                let (rows, layout) = (rows.clone(), *layout);
                move |state: &State, at| line(state, &rows, at, &layout)
            },
        )
        .virtual_rows_version(rows.stamp)
        .reveal_selected(true)
        .virtual_selected_row(
            Some(rows.lines[selected].key)
                .filter(|key| state.trace.clicked != Some(*key))
                .map(element_key)
                .as_deref(),
        );
    let (left, band) = (layout.left, layout.band);
    let timeline = col()
        .key("timeline")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(head(state, analysis, &rows.lines[selected], layout))
        .child(
            col()
                .key("trace")
                .role("listbox")
                .label("Trace")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec::default())
                .scroll_margin(3.0 * ROW)
                .child(list),
        )
        // Below the heartbeat, on the same axis.
        .on_pointer_move_local(move |state: &mut State, at, tx: &mut Tx| {
            tx.instant();
            state.pointer = (at.x >= left).then_some([at.x - left, band + at.y]);
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            if !inside {
                tx.instant();
                // Unless it is in the heartbeat already.
                state.pointer = state.pointer.filter(|[_, y]| *y < band);
                state.trace.over = None;
            }
        });
    col()
        .key("trace-pane")
        .w_full()
        .h_full()
        .child(timeline)
        .child(inspector(state, analysis, &rows, selected, layout))
}

pub(super) fn element_key(key: u64) -> String {
    format!("row-{key:x}")
}

fn head(state: &State, analysis: &Analysis, selected: &Line, layout: &Layout) -> El {
    let small = |words: String| text(words).font(SMALL).color(color(SOFT));
    let title = match finding(state) {
        Some(finding) => {
            let kind = finding.kind.label();
            let words = format!("Marked: {kind}{}", figures_of(analysis, finding));
            let start = "Marked: ".len();
            let strong = Span::new(start, start + kind.len()).weight(700.0).color(color(INK));
            rich(words, vec![strong]).font(SMALL).color(color(SOFT))
        }
        None => small("What ran".to_owned()),
    };
    let column = |words: &str, width: f32| small(words.to_owned()).w(width).align(rune::Align::End);
    let names = row()
        .w(layout.left)
        .h_full()
        .pl(20.0)
        .pr(12.0)
        .items_center()
        .child(title.truncate().grow(1.0).min_w(0.0))
        .child(column("Time", TIME))
        .children(shows_own(layout).then(|| column("Own time", OWN).help("Without what runs inside it")))
        .child(edge_right(HAIR));
    let when = match selected.what {
        What::Request => "The bars stand under the line, on the same scale".to_owned(),
        _ => stretch(selected),
    };
    row()
        .key("trace-head")
        .h(ROW)
        .pb(1.0)
        .items_center()
        .child(names)
        .child(small(when).pl(8.0))
        .child(edge_below(HAIR))
}

/// How often and how long, the same as beside the finding. Its rows add up to this.
fn figures_of(analysis: &Analysis, finding: &Finding) -> String {
    let (count, cost_ms) = if finding.kind == Kind::ManyFileLookups && in_group(analysis, finding) {
        (finding.count_in_place, finding.cost_in_place_ms)
    } else {
        (finding.count, finding.cost_ms)
    };
    let mut words = String::new();
    if count > 1 {
        words += &format!(", {}×", texts::count(count));
    }
    if finding.kind != Kind::Error {
        words += &format!(", {}", texts::time(cost_ms));
    }
    words
}

fn shows_own(layout: &Layout) -> bool {
    layout.size >= Size::Large
}

// ------------------------------------------------------------ one row

/// Levels that are deeper than this move less to the right, so that there is always room for the name.
const DEEP: usize = 6;

fn indent(depth: usize, layout: &Layout) -> f32 {
    let deeper = depth.saturating_sub(DEEP) as f32 * 2.0;
    depth.min(DEEP) as f32 * layout.pick(12.0, 14.0) + deeper.min(50.0)
}

fn line(state: &State, rows: &Rc<Rows>, at: usize, layout: &Layout) -> El {
    let Some(analysis) = state.analysis() else { return el() };
    let line = &rows.lines[at];
    let key = line.key;
    let on = state.row(rows) == at;
    let active = state.pane == Pane::Main;
    let over = state.trace.over == Some(key) || under_pointer(state, analysis, rows, layout) == Some(at);
    let soft = if on && active { SOFT_ON } else { SOFT };
    let weight = |weight: f32| if line.marked { 600.0 } else { weight };

    let fold = row()
        .size(18.0, 22.0)
        .radius(4.0)
        .center()
        .children(line.open.map(|open| {
            let icon = if open { &icons::DOWN } else { &icons::RIGHT };
            rune::icon(icon, 12.0).color(color(SOFT)).group_color(color(INK))
        }));
    let fold = match line.open {
        Some(open) => fold
            .hover_group()
            .hover_fill(color(GRID))
            .on_press(move |state: &mut State, tx: &mut Tx| {
                tx.instant();
                select(state, key);
                state.trace.fold(key, !open);
            }),
        None => fold,
    };
    let what = icon_of(analysis, line).map(|icon| {
        let ink = if on || line.marked { SECOND } else { ICON };
        rune::icon(icon, 13.0).color(color(ink))
    });
    let number = match line.nth {
        Some((first, last)) if first == last => Some(format!("{}.", texts::count(first))),
        Some((first, last)) => Some(format!("{}–{}.", texts::count(first), texts::count(last))),
        None => None,
    };
    let number = number.map(|number| text(number).font(figures(14.0, 18.0, 400.0)).color(color(SOFT)));
    let is_repeat = line.nth.is_none() && line.count > 1 && matches!(line.what, What::Work(_));
    let times = is_repeat.then(|| {
        text(format!("{}×", texts::count(line.count)))
            .font(figures(14.0, 18.0, 600.0))
            .color(color(INK))
    });
    let quiet = match line.what {
        What::Request => false,
        What::Work(work) => analysis.tree.works[work as usize].layer == Layer::Database,
        _ => true,
    };
    let (ink, name_ink) = match (line.marked, quiet) {
        (true, _) => (WHITE, WHITE),
        (false, true) => (INK, SOFT),
        (false, false) => (INK, INK),
    };
    let name = text(name_of(analysis, line))
        .font(mono(12.0, 18.0, weight(400.0)))
        .color(color(name_ink))
        .truncate()
        .grow(1.0)
        .min_w(0.0);
    let label = row()
        .grow(1.0)
        .min_w(0.0)
        .pl(indent(line.depth, layout))
        .gap(6.0)
        .items_center()
        .child(fold)
        .children(what)
        .children(badge(rows, line))
        .children(times)
        .children(number)
        .child(name);
    let time = |ms: f64, width: f32, ink: u32, weight: f32| {
        let words = text(texts::time(ms))
            .font(figures(14.0, 18.0, weight))
            .color(color(ink));
        words.w(width).align(rune::Align::End)
    };
    let names = row()
        .w(layout.left)
        .h_full()
        .pl(8.0)
        .pr(12.0)
        .items_center()
        .child(label)
        .child(time(line.ms, TIME, ink, weight(400.0)))
        .children(shows_own(layout).then(|| time(line.own_ms, OWN, soft, 400.0)));
    let bars = el().absolute(layout.left, 0.0).size(layout.right, ROW).shape(bars(
        analysis,
        line,
        Scale::of(analysis, layout),
        finding(state).is_some(),
        on || over,
    ));
    let mark = line
        .marked
        .then(|| el().absolute(0.0, 0.0).size(3.0, ROW).fill(color(ACCENT)));

    let shape = row()
        .role("option")
        .label(name_of(analysis, line))
        .a11y_selected(on)
        .w_full()
        .h(ROW)
        .child(names)
        .child(bars)
        .children(mark)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            select(state, key);
        })
        .on_double_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            let line = state.rows().and_then(|rows| rows.lines[rows.position(key)?].open);
            if let Some(open) = line {
                state.trace.fold(key, !open);
            }
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            tx.instant();
            if inside {
                state.trace.over = Some(key);
            } else if state.trace.over == Some(key) {
                state.trace.over = None;
            }
        });
    match (on, active) {
        (true, true) => shape.fill(color(SELECTED)),
        (true, false) => shape.fill(color(QUIET)),
        _ if over => shape.fill(color(ROW_HOVER)),
        _ => shape,
    }
}

fn select(state: &mut State, key: u64) {
    state.pane = Pane::Main;
    state.trace.row = Some(key);
    state.trace.clicked = Some(key);
}

/// The row of what ran at the moment that the pointer is at in the heartbeat.
fn under_pointer(state: &State, analysis: &Analysis, rows: &Rows, layout: &Layout) -> Option<usize> {
    let [x, _] = state.pointer.filter(|[_, y]| *y < layout.band)?;
    Some(rows.at(&analysis.tree, Scale::of(analysis, layout).ms(x)))
}

fn icon_of(analysis: &Analysis, line: &Line) -> Option<&'static Icon> {
    match line.what {
        What::Request | What::NothingMeasured => None,
        What::Lookups => Some(&icons::FILE),
        What::Work(work) | What::OneByOne(work) => Some(match analysis.tree.works[work as usize].layer {
            Layer::Database => &icons::DATABASE,
            Layer::Templates => &icons::TEMPLATE,
            Layer::Files => &icons::FILE,
            Layer::Http => &icons::CALL,
            Layer::Php => &icons::CODE,
        }),
    }
}

/// What went wrong in it, in red only when it needs attention.
fn badge(rows: &Rows, line: &Line) -> Option<El> {
    if !matches!(line.what, What::Work(_)) {
        return None;
    }
    let failures = || line.spans.iter().filter_map(|span| rows.failures.get(span));
    let first = failures().next()?;
    let words = match failures().count() {
        _ if line.spans.len() == 1 => first.word.to_owned(),
        failed => format!("{} failed", texts::count(failed)),
    };
    Some(if failures().any(|failure| failure.alarm) {
        tile(&words, ui(11.0, 16.0, 700.0), 5.0)
    } else {
        text(words).font(BODY).color(color(SECOND))
    })
}

fn name_of(analysis: &Analysis, line: &Line) -> String {
    let works = &analysis.tree.works;
    match line.what {
        What::Request => request_name(analysis),
        What::NothingMeasured => "nothing measured".to_owned(),
        What::Lookups if line.count == 1 => "1 file lookup".to_owned(),
        What::Lookups => format!("{} file lookups", texts::count(line.count)),
        What::OneByOne(work) => {
            let runs = match works[work as usize].layer {
                Layer::Templates => "renders",
                Layer::Http => "calls",
                _ => "runs",
            };
            format!("{} {runs}, one by one", texts::count(line.count))
        }
        What::Work(work) => {
            let work = &works[work as usize];
            if work.schema && line.spans.len() > 1 {
                "table columns".to_owned()
            } else {
                names::work(work)
            }
        }
    }
}

/// `GET /yarn`. Not every trace says that: not that of a command, and not one that is still coming in.
fn request_name(analysis: &Analysis) -> String {
    let request = &analysis.request;
    if request.path.is_empty() {
        "the request".to_owned()
    } else {
        format!("{} {}", request.method, request.path)
    }
}

// ------------------------------------------------------------ its bars

/// A bar for each time that it ran, or dots where only a total is known or nothing at all.
fn bars(analysis: &Analysis, line: &Line, scale: Scale, has_finding: bool, plain: bool) -> Shape {
    let mut shape = Shape::new();
    if !plain {
        for ms in scale.ticks().skip(1) {
            shape = shape.rect([scale.x(ms).round(), 0.0, 1.0, ROW], color(HAIR));
        }
    }
    let dotted = matches!(line.what, What::Lookups | What::NothingMeasured);
    let ink = color(match (dotted, has_finding && !line.marked) {
        (true, _) => SECOND,
        (false, true) => DIM,
        (false, false) => ACCENT,
    });
    // Up to here there are bars, or dots.
    let mut drawn = -9.0_f32;
    let mut next_dot = 0.0_f32;
    let spans = line.spans.iter().map(|span| {
        let span = &analysis.tree.spans[*span as usize];
        (span.start_ms, span.start_ms + span.ms)
    });
    let whole = line.spans.is_empty().then_some((line.from_ms, line.to_ms));
    for (start, end) in spans.chain(whole) {
        let x = scale.x(start).clamp(0.0, scale.width - 1.6);
        let end = scale.x(end).clamp(x + 1.6, scale.width);
        if end <= drawn + 0.4 {
            continue;
        }
        // Between two bars that touch there is a thin line, so that a repeat looks like one.
        let touches = !dotted && x - drawn < 0.5 && end - drawn > 2.0;
        let from = if touches { drawn + 0.5 } else { x.max(drawn) };
        if dotted {
            let mut dot = next_dot.max(from + 1.0);
            while dot < end.max(from + 3.0) {
                shape = shape.rect([dot, 11.75, 2.4, 2.5], ink);
                dot += 5.0;
            }
            next_dot = dot;
        } else {
            shape = shape.rect([from, 10.0, end - from, 6.0], ink);
        }
        drawn = end;
    }
    shape
}

// ------------------------------------------------------------ the selected row in full

/// What the selected row did, in one line and in full.
struct Told {
    short: String,
    full: String,
    sql: bool,
}

fn told(analysis: &Analysis, rows: &Rows, line: &Line) -> Told {
    let one_line = |words: &str| words.split_whitespace().collect::<Vec<_>>().join(" ");
    let same = |words: String| Told {
        short: one_line(&words),
        full: words,
        sql: false,
    };
    let work_of = |span: Option<&u32>| -> Option<&Work> {
        let span = &analysis.tree.spans[*span? as usize];
        Some(&analysis.tree.works[span.work as usize])
    };
    let failure = line.spans.first().filter(|_| line.spans.len() == 1);
    let failure = failure
        .and_then(|span| rows.failures.get(span))
        .map(|failure| failure.message.as_str());
    let failure = failure.filter(|message| !message.is_empty());
    match line.what {
        What::Request => same(request_name(analysis)),
        What::NothingMeasured => same("Nothing was measured here, so Flatline can’t tell what PHP did.".to_owned()),
        What::Lookups => {
            let place = work_of(line.spans.first()).filter(|work| work.layer == Layer::Templates);
            let place = place.map_or("outside templates".to_owned(), |work| format!("in {}", work.detail));
            same(format!("{} {place}", name_of(analysis, line)))
        }
        What::Work(work) | What::OneByOne(work) => {
            let work = &analysis.tree.works[work as usize];
            // Of other database work, such as connecting, only the name is known.
            let sql = work.layer == Layer::Database && work.detail != work.label;
            let more = work.schema && line.spans.len() > 1;
            let about = |detail: &str| {
                let mut words = one_line(detail);
                if more {
                    words += &format!(", and {} more about other tables", texts::count(line.spans.len() - 1));
                }
                match failure {
                    Some(message) => format!("{}: {words}", one_line(message).trim_end_matches('.')),
                    None => words,
                }
            };
            // One run says what itself did, and more of them what the first did.
            let own = line
                .spans
                .first()
                .and_then(|span| analysis.tree.spans[*span as usize].detail.as_ref());
            let own = own.unwrap_or(&work.detail);
            let detail = match work.layer {
                // The method is only in the label.
                Layer::Http => {
                    let method = work.label.split_once(' ').map_or("", |(method, _)| method);
                    format!("{method} {own}").trim().to_owned()
                }
                _ => own.clone(),
            };
            Told {
                short: about(&if sql { shorten(&detail) } else { detail.clone() }),
                full: match failure {
                    Some(message) => format!("{message}\n{detail}"),
                    None => detail,
                },
                sql: sql && !more,
            }
        }
    }
}

/// Whether one line isn't enough for it.
fn is_long(told: &Told, layout: &Layout) -> bool {
    const LETTER: f32 = 7.2;
    let buttons = 330.0;
    let room = layout.left + layout.right - buttons;
    told.short.chars().count() as f32 * LETTER > room || (told.sql && shorten(&told.full) != told.full)
}

/// The height of the part below the rows.
pub(crate) fn inspector_height(state: &State, layout: &Layout) -> f32 {
    let whole = || {
        let (rows, analysis) = (state.rows()?, state.analysis()?);
        let told = told(analysis, &rows, &rows.lines[state.row(&rows)]);
        Some(state.whole_sql && is_long(&told, layout))
    };
    if whole().unwrap_or(false) {
        layout.pick(150.0, 210.0)
    } else {
        layout.pick(56.0, 62.0)
    }
}

fn inspector(state: &State, analysis: &Analysis, rows: &Rows, at: usize, layout: &Layout) -> El {
    let line = &rows.lines[at];
    let told = told(analysis, rows, line);
    let long = is_long(&told, layout);
    let whole = long && state.whole_sql;
    let style = match line.what {
        What::NothingMeasured => BODY,
        _ => mono(12.0, 18.0, 400.0),
    };
    let words = |words: String| text(words).font(style).color(color(INK)).selectable(true);
    let about = if whole {
        // Another row starts at the top of its text.
        col()
            .key(format!("whole-{:x}", line.key))
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(words(told.full.clone()).wrap_anywhere())
    } else {
        words(told.short.clone()).truncate()
    };
    let is_total = matches!(line.what, What::Lookups | What::NothingMeasured);
    let mut facts = vec![
        ("starts at ", texts::time(line.from_ms), ""),
        ("took ", texts::time(line.ms), ""),
    ];
    if !is_total && (line.ms - line.own_ms).abs() >= 0.05 {
        facts.push(("own time ", texts::time(line.own_ms), ""));
    }
    if !is_total && line.count > 1 {
        facts.push(("", texts::time(line.ms / line.count as f64), " each"));
    }
    let facts = facts.into_iter().map(|(before, value, after)| {
        let strong = Span::new(before.len(), before.len() + value.len())
            .weight(700.0)
            .color(color(INK));
        rich(format!("{before}{value}{after}"), vec![strong])
            .font(SMALL)
            .color(color(SOFT))
    });
    let mut buttons = Vec::new();
    if long {
        let label = if whole { "Show less" } else { "Show all" };
        let help = "All of this text, or one line";
        buttons.push(button("whole-text", None, label, help, Look::Normal, toggle_text));
    }
    if told.sql {
        let copied = state.trace.copied == Some(line.key);
        let (sql, key) = (told.full, line.key);
        let label = if copied { "Copied" } else { "Copy SQL" };
        let help = "Copy the whole statement";
        buttons.push(button(
            "copy-sql",
            Some(&icons::COPY),
            label,
            help,
            Look::Normal,
            move |state, tx| {
                tx.copy(sql.clone());
                state.trace.copied = Some(key);
            },
        ));
    }
    if let Some(open) = line.open {
        let (label, help) = if open {
            ("Fold", "Fold this row")
        } else {
            ("Unfold", "Show what is inside")
        };
        let key = line.key;
        buttons.push(button("fold", None, label, help, Look::Normal, move |state, _| {
            state.trace.fold(key, !open);
        }));
    }
    row()
        .key("inspector")
        .role("region")
        .label("The selected row")
        .w_full()
        .h(inspector_height(state, layout))
        .pl(20.0)
        .pr(12.0)
        .pt(layout.pick(9.0, 10.0))
        .pb(layout.pick(8.0, 9.0))
        .gap(16.0)
        .items_center()
        .fill(color(PANEL))
        .child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(color(GRID)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .justify_center()
                .child(about)
                .child(row().gap(16.0).children(facts)),
        )
        .children(buttons)
}
