//! The requests of a project, with the project itself above them.

use flatline_core::{Analysis, Problem, Project, texts};
use rune::{Color, Cx, El, ScrollSpec, Shape, Tx, col, el, memo, row, spacer, text, text_input};

use crate::controls::{Look, Pressed, button, edge_right, icons, keycap, list, list_row, tile_in};
use crate::gather::{Entry, Gathered};
use crate::state::{Pane, State};
use crate::theme::*;
use crate::{menu, names};

pub fn view(state: &State, layout: &Layout, cx: &Cx<State>) -> El {
    let width = if layout.docked() { layout.side } else { DRAWER };
    let line = if layout.docked() { HAIR } else { GRID };
    let mut side = col()
        .key("side")
        .role("complementary")
        .label("Requests")
        .w(width)
        .h_full()
        .fill(color(SIDE))
        .pr(1.0)
        .child(
            row()
                .window_drag()
                .h(BAR)
                .items_center()
                .pr(10.0)
                .children(state.address.as_ref().map(|_| brand()))
                .child(spacer())
                .child(side_button("Hide the requests")),
        )
        .child(row().px(10.0).child(project_button(state, layout, false)));
    if !state.snapshot.requests.is_empty() {
        side = side.child(filter(state)).child(requests(state, layout, width, cx));
    } else if state.snapshot.project().is_some() && state.snapshot.problem.is_some() {
        let words = text("No requests").font(BODY).color(color(SOFT));
        side = side.child(words.px(12.0).py(10.0));
    }
    side.child(edge_right(line))
}

/// In a browser, where the window has its buttons on the Mac.
fn brand() -> El {
    let name = text("Flatline").font(BOLD).color(color(INK));
    row().pl(16.0).gap(8.0).items_center().child(mark()).child(name)
}

/// The face of the app icon, drawn as `assets/icon/README.md` says: in cells of one point.
pub fn mark() -> El {
    let cells = [
        ([2.0, 0.0, 12.0, 16.0], MARK_TILE),
        ([1.0, 1.0, 14.0, 14.0], MARK_TILE),
        ([0.0, 2.0, 16.0, 12.0], MARK_TILE),
        ([1.0, 4.0, 6.0, 2.0], MARK_LID),
        ([9.0, 4.0, 6.0, 2.0], MARK_LID),
        ([0.0, 6.0, 16.0, 2.0], ACCENT),
        ([1.0, 8.0, 6.0, 3.0], MARK_EYE),
        ([9.0, 8.0, 6.0, 3.0], MARK_EYE),
        ([5.0, 8.0, 2.0, 2.0], MARK_PUPIL),
        ([13.0, 8.0, 2.0, 2.0], MARK_PUPIL),
    ];
    let face = cells
        .into_iter()
        .fold(Shape::new(), |face, (cell, ink)| face.rect(cell, color(ink)));
    el().key("mark").size(16.0, 16.0).shape(face)
}

pub fn side_button(help: &'static str) -> El {
    button(
        "side-button",
        Some(&icons::SIDE),
        "",
        help,
        Look::Plain,
        State::toggle_side,
    )
    .help_keys(["B"])
}

/// `small`: in the toolbar, when the requests aren't beside it.
pub fn project_button(state: &State, layout: &Layout, small: bool) -> El {
    let shape = row().items_center().gap(8.0);
    let shape = if small {
        shape.h(28.0).pl(10.0).pr(8.0).radius(6.0).max_w(170.0).shrink()
    } else {
        shape.h(40.0).px(10.0).radius(8.0).grow(1.0)
    };
    let shape = shape.fill(color(CONTROL)).key("project");
    let Some(project) = state.snapshot.project() else {
        return shape.child(text("No project").font(ui(13.0, 18.0, 400.0)).color(color(SOFT)));
    };
    let name = if small { BOLD } else { ui(15.0, 18.0, 700.0) };
    let kind = kind_of(project);
    let width = |words: &str, style| rune::text::measure(words, &[], style, None).0;
    let room = if layout.docked() { layout.side } else { DRAWER } - 74.0;
    let kind_style = ui(13.0, 18.0, 400.0);
    let fits = !small && width(&project.name, name) + width(&kind, kind_style) < room;
    shape
        .role("button")
        .label(format!("Switch project: {} {kind}", project.name))
        .help("Switch project")
        .help_keys(["S"])
        .focusable(true)
        .border(1.0, color(GRID))
        .hover_fill(color(CONTROL_HOVER))
        .pressed(SELECTED)
        .on_press(|state: &mut State, tx: &mut Tx| {
            tx.instant();
            state.toggle_projects();
        })
        .child(text(project.name.clone()).font(name).color(color(INK)).truncate())
        .children(fits.then(|| text(kind).font(kind_style).color(color(SOFT))))
        .children((!small).then(spacer))
        .child(rune::icon(&icons::DOWN, 16.0).color(color(INK)))
}

fn kind_of(project: &Project) -> String {
    // Of a project that isn't there nothing is known.
    if project.project_type.is_empty() {
        return String::new();
    }
    project.site().framework.name().to_owned()
}

/// The running projects, under the button that shows the open one.
pub fn menu(state: &State, cx: &Cx<State>) -> Option<El> {
    let menu = state.menu.as_ref().filter(|_| !state.holds_still())?;
    let now = cx.unix_ms();
    let numbered = state.snapshot.projects.len() > 1;
    let items = state.snapshot.projects.iter().map(|listed| {
        let project = &listed.project;
        let on = menu.marked.as_ref() == Some(&project.name);
        let soft = color(if on { SOFT_ON } else { SOFT });
        let stopped = matches!(
            state.snapshot.problem,
            Some(Problem::ProjectStopped | Problem::UnknownProject)
        );
        let news = match (project.problem(), listed.newest_ms) {
            _ if stopped && state.snapshot.open.as_ref() == Some(&project.name) => "not running".to_owned(),
            (Some(Problem::NoAddon), _) => "no add-on".to_owned(),
            (Some(Problem::PhpTooOld), _) => format!("PHP {}", project.php),
            (Some(Problem::JaegerOff), _) => "Jaeger isn’t running".to_owned(),
            (Some(Problem::TracingOff), _) => "tracing is off".to_owned(),
            (_, None) => "no requests yet".to_owned(),
            (_, Some(newest)) => {
                let (age, next) = names::age(newest, now);
                cx.wake_at_unix(next);
                format!("newest {age}")
            }
        };
        menu.entry(&project.name, false)
            .child(text(project.name.clone()).font(BOLD).color(color(INK)).truncate())
            .child(text(kind_of(project)).font(BODY).color(soft))
            .child(spacer())
            .child(text(news).font(BODY).color(soft).pl(16.0))
            .children(numbered.then(|| {
                let key = menu.number_of(&project.name).map(|number| match state.address {
                    // There ⌘ and a number belong to the tabs of the browser.
                    Some(_) => number.to_string(),
                    None => format!("⌘{number}"),
                });
                row().w(34.0).justify_end().children(key.map(|key| keycap(&key)))
            }))
    });
    let list = menu::list("Projects", menu, items.collect()).min_w(380.0);
    Some(list.anchored_fit("project", rune::Side::Bottom, rune::Align::Start, 5.0))
}

/// `/`: to the filter, with what is in it selected.
pub(crate) fn go_to_filter(state: &mut State, tx: &mut Tx) {
    state.go_to_requests();
    state.filter.set_selection(0, state.filter.text.len());
    tx.focus("filter", false);
}

fn filter(state: &State) -> El {
    let style = BODY;
    let input = text_input(&state.filter, style)
        .key("filter")
        .label("Filter by path")
        .placeholder("Filter by path", color(SOFT))
        .color(color(INK))
        .caret_color(color(ACCENT))
        .selection_color(color(GRID))
        .single_line()
        .py(5.0)
        .no_focus_ring()
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|state: &mut State| &mut state.filter)
        .on_focus_change(|state: &mut State, focused, _: &mut Tx| {
            if focused {
                state.pane = Pane::Requests;
            }
        })
        .on_input_key(|state: &mut State, event, tx: &mut Tx| state.key_in_filter(event, tx));
    let end = if state.filter.text.is_empty() {
        keycap("/")
    } else {
        let clear = |state: &mut State, tx: &mut Tx| {
            state.clear_filter();
            tx.focus("filter", false);
        };
        button("clear", Some(&icons::CLOSE), "", "Clear the filter", Look::Plain, clear)
            .size(24.0, 24.0)
            .help_keys(["Esc"])
    };
    row()
        .key("field")
        .h(28.0)
        .mx(10.0)
        .mt(10.0)
        .mb(8.0)
        .pl(8.0)
        .pr(5.0)
        .gap(7.0)
        .items_center()
        .radius(6.0)
        .fill(color(GROUND))
        .border(1.0, color(HAIR))
        .focus_within_ring(1.5, -1.5, color(SECOND))
        .child(rune::icon(&icons::FIND, 16.0).color(color(SOFT)))
        .child(input)
        .child(end)
}

fn requests(state: &State, layout: &Layout, width: f32, cx: &Cx<State>) -> El {
    // Next to minutes of a queue, every page would have the same bar. So that one is just full.
    let read = state.snapshot.requests.iter().filter(|a| a.too_large.is_none());
    let durations = read.map(|a| a.totals.duration_ms);
    let slowest = durations.fold(1.0, f64::max);
    let one = |analysis, inset| request(state, analysis, slowest, layout, width, inset, cx);
    let mut rows: Vec<El> = Vec::new();
    let several = state.snapshot.has_several_sites();
    let mut site = None;
    for entry in state.entries() {
        let newest = match &entry {
            Entry::One(analysis) => Some(*analysis),
            Entry::Media(group) => group.requests.first().copied(),
        };
        let host = newest.and_then(|analysis| analysis.request.host.as_deref());
        if several && host.is_some() && host != site {
            site = host;
            rows.push(heading(host.unwrap_or_default(), rows.len()));
        }
        match entry {
            Entry::One(analysis) => rows.push(one(analysis, 0.0)),
            Entry::Media(group) => {
                rows.push(media(state, &group, slowest, layout, width, cx));
                if group.open {
                    rows.extend(group.requests.iter().map(|analysis| one(analysis, INSET)));
                }
            }
        }
    }
    let height = state.window.heights[0].clone();
    let list = list(
        col().key("requests"),
        Pane::Requests,
        "Requests, newest first",
        state.request_row(),
    );
    let list = list
        .on_scroll_offset(move |place| height.set(place.viewport[1]))
        .grow(1.0)
        .min_h(0.0)
        .px(8.0)
        .pb(8.0)
        .gap(1.0)
        .scroll(ScrollSpec::default())
        .scroll_margin(8.0);
    if rows.is_empty() {
        let words = format!("No request has “{}” in its path.", state.filter.text.trim());
        return list.child(text(words).font(BODY).color(color(SOFT)).wrap().px(4.0).py(10.0));
    }
    list.children(rows)
}

/// The site of the requests below it, until the next one.
fn heading(host: &str, at: usize) -> El {
    let name = text(host.to_owned())
        .font(ui(12.0, 16.0, 500.0))
        .color(color(SOFT))
        .truncate_middle()
        .help_when_truncated(host);
    row()
        .key(format!("site-{at}"))
        .h(if at == 0 { 22.0 } else { 30.0 })
        .px(10.0)
        .pb(3.0)
        .items_end()
        .child(name)
}

/// How far the requests of an open group stand in: under its name.
const INSET: f32 = 20.0;

/// The images and files that came after a page.
fn media(state: &State, group: &Gathered, slowest: f64, layout: &Layout, width: f32, cx: &Cx<State>) -> El {
    let reds = state.reds();
    // The request on screen is one of them, and can't be seen.
    let on = !group.open && state.request.as_ref().is_some_and(|id| group.has(id));
    let active = on && state.pane == Pane::Requests;
    let soft = color(if active { SOFT_ON } else { SOFT });
    let meta = figures(meta_size(layout), 18.0, 400.0);
    let small = |words: String| text(words).font(meta).color(soft);

    let failed = group.failed();
    let count: usize = failed.values().sum();
    let tile = |words: String| tile_in(reds, &words, ui(11.0, 15.0, 700.0), 5.0);
    // Two of them fit.
    let tiles = match failed.len() {
        0 => vec![small("no errors".to_owned())],
        1 | 2 => failed
            .iter()
            .map(|(status, n)| tile(format!("{n}× {status}")))
            .collect(),
        _ => vec![tile(format!("{count} failed"))],
    };
    let longest = group.requests.iter().map(|one| one.totals.duration_ms);
    let longest = longest.fold(0.0, f64::max);
    let newest = group.requests.iter().map(|one| one.request.started_at_ms).max();
    let (age, next) = names::age(newest.unwrap_or_default(), cx.unix_ms());
    cx.wake_at_unix(next);

    let name = group.name();
    let what = if group.open { "Hide" } else { "Show" };
    let help = match count {
        0 => format!("{what} the images and files that were asked for after this page"),
        _ => format!(
            "{what} the images and files that were asked for after this page. {count} failed: usually the original isn’t on this Mac"
        ),
    };
    let failures = match count {
        0 => String::new(),
        _ => format!(", {count} failed"),
    };
    let icon = if group.open { &icons::DOWN } else { &icons::RIGHT };
    let key = group.key.clone();
    let row_ = col()
        .key(group.key.clone())
        .label(format!("{what} {name}, in the background{failures}"))
        .help(help)
        .focusable(true)
        .hover_group()
        .h(52.0)
        .px(10.0)
        .pt(7.0)
        .radius(7.0)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            state.toggle_group(&key);
        })
        .child(
            row()
                .h(18.0)
                .items_center()
                .child(
                    row()
                        .w(INSET)
                        .ml(-2.0)
                        .mr(2.0)
                        .child(rune::icon(icon, 14.0).color(soft).group_color(color(INK))),
                )
                .child(text(name).font(MEDIUM).color(color(INK)).truncate())
                .child(spacer())
                .child(small(format!("up to {}", texts::time(longest)))),
        )
        .child(
            row()
                .h(18.0)
                .mt(1.0)
                .pl(INSET)
                .gap(6.0)
                .items_center()
                .child(tag("background", soft))
                .children(tiles)
                .child(spacer())
                .child(small(names::short_age(&age)).a11y_hidden()),
        )
        .child(bar(
            longest / slowest,
            width,
            INSET,
            if on { reds.bar } else { reds.dim },
        ));
    list_row(row_, "requests", on, active, SIDE_ROW_HOVER)
}

/// Not filled: it says what kind of request it is, and not that something is wrong.
fn tag(words: &'static str, ink: Color) -> El {
    let words = text(words).font(ui(11.0, 15.0, 500.0)).color(ink);
    row().px(4.0).radius(4.0).border(1.0, color(EDGE)).child(words)
}

fn meta_size(layout: &Layout) -> f32 {
    if is_roomy(layout) { 12.0 } else { 11.5 }
}

fn is_roomy(layout: &Layout) -> bool {
    !layout.docked() || layout.size >= Size::Large
}

/// How long a request took, next to the slowest one.
fn bar(part: f64, width: f32, inset: f32, ink: u32) -> El {
    el().absolute(10.0 + inset, 45.0)
        .size(((width - 37.0 - inset) * part.min(1.0) as f32).max(2.0), 2.0)
        .radius(1.0)
        .fill(color(ink))
}

/// `inset`: how far it stands in, as one of a group.
fn request(
    state: &State,
    analysis: &Analysis,
    slowest: f64,
    layout: &Layout,
    width: f32,
    inset: f32,
    cx: &Cx<State>,
) -> El {
    let (request, totals) = (&analysis.request, &analysis.totals);
    let now = cx.unix_ms();
    let (age, next) = names::age(request.started_at_ms, now);
    cx.wake_at_unix(next);
    let is = |other: Option<&String>| other == Some(&request.trace_id);
    let on = is(state.request.as_ref());
    let row = Row {
        analysis,
        reds: state.reds(),
        on,
        active: on && state.pane == Pane::Requests,
        pinned: is(state.snapshot.pinned.as_ref().map(|pinned| &pinned.request.trace_id)),
        coming_in: names::is_coming_in(analysis, now),
        findings: analysis.findings.iter().filter(|finding| !finding.dev).count(),
        age,
        part: totals.duration_ms / slowest,
        meta: meta_size(layout),
        roomy: is_roomy(layout) && inset == 0.0,
        width,
        inset,
    };
    // Everything that the row shows. While an arrow key is held only two of a hundred rows change with each step.
    let shown = (
        (&request.method, &request.path, &request.query, request.status),
        (
            request.partial,
            totals.duration_ms.to_bits(),
            totals.queries,
            totals.spans,
        ),
        (analysis.too_large.map(|count| count as u8), row.coming_in, row.findings),
        (row.reds == Reds::LIVE, on, row.active, row.pinned, row.roomy),
        ([row.meta, width, inset].map(f32::to_bits), row.part.to_bits()),
        row.age.clone(),
    );
    memo(request.trace_id.clone(), shown, || row.view())
}

/// What there is to know for one row.
struct Row<'a> {
    analysis: &'a Analysis,
    reds: Reds,
    /// It is on screen, and the arrow keys are for this list.
    on: bool,
    active: bool,
    pinned: bool,
    coming_in: bool,
    findings: usize,
    age: String,
    /// How long it took, next to the slowest one.
    part: f64,
    /// The size of its second line.
    meta: f32,
    roomy: bool,
    width: f32,
    inset: f32,
}

impl Row<'_> {
    fn view(self) -> El {
        let Self {
            analysis,
            reds,
            on,
            active,
            pinned,
            width,
            inset,
            ..
        } = self;
        let (request, totals) = (&analysis.request, &analysis.totals);
        let soft = color(if active { SOFT_ON } else { SOFT });
        let meta = figures(self.meta, 18.0, 400.0);
        let small = |words: String| text(words).font(meta).color(soft);

        let time = texts::time(totals.duration_ms);
        let time_style = figures(14.0, 18.0, 700.0);
        let path_style = mono(12.5, 18.0, 400.0);
        let room =
            width - inset - if pinned { 77.0 } else { 55.0 } - rune::text::measure(&time, &[], time_style, None).0;
        let page = names::page(request);
        // In a group they all start the same.
        let shown = if inset > 0.0 { names::media(request) } else { &page };
        let path = names::middle(shown, |path| rune::text::measure(path, &[], path_style, None).0 <= room);
        let cut = path != page;
        let path = text(path).font(path_style).color(color(INK));
        let path = if cut { path.help(&page).label(&page) } else { path };
        let pin = pinned.then(|| {
            rune::icon(&icons::PIN, 13.0)
                .color(color(SECOND))
                .help("Pinned")
                .label("Pinned")
        });
        let status = match request.status {
            _ if request.partial => small("…".to_owned()),
            Some(status) if status >= 400 => tile_in(reds, &status.to_string(), ui(11.0, 15.0, 700.0), 5.0),
            Some(status) => small(status.to_string()),
            None => el(),
        };
        let queries = match totals.queries {
            _ if analysis.too_large.is_some() => texts::spans(analysis),
            1 => "1 query".to_owned(),
            n => format!("{} queries", texts::count(n)),
        };
        let findings = match self.findings {
            _ if analysis.too_large.is_some() => "too large".to_owned(),
            _ if self.coming_in => "coming in".to_owned(),
            _ if request.partial => "incomplete".to_owned(),
            0 => "no findings".to_owned(),
            1 => "1 finding".to_owned(),
            n => format!("{n} findings"),
        };
        let (id, with_menu) = (request.trace_id.clone(), request.trace_id.clone());
        let row_ = menu::on_row(col(), move |state, tx| state.select_request(&with_menu, tx))
            .h(52.0)
            .pl(10.0 + inset)
            .pr(10.0)
            .pt(7.0)
            .radius(7.0)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                tx.instant();
                state.select_request(&id, tx);
                if state.window.small.get() {
                    state.go_to_main();
                }
            })
            .child(
                row()
                    .h(18.0)
                    .gap(8.0)
                    .items_center()
                    .child(path)
                    .children(pin)
                    .child(spacer())
                    .child(
                        text(time)
                            .font(time_style)
                            .color(color(if request.partial { SECOND } else { INK })),
                    ),
            )
            .child(
                row()
                    .h(18.0)
                    .mt(1.0)
                    .gap(if self.roomy { 8.0 } else { 6.0 })
                    .items_center()
                    .children((!request.method.is_empty()).then(|| small(request.method.clone())))
                    .child(status)
                    .child(small(queries))
                    .child(small(findings))
                    .child(spacer())
                    .child(small(names::short_age(&self.age)).a11y_hidden()),
            )
            .child(bar(self.part, width, inset, if on { reds.bar } else { reds.dim }));
        list_row(row_, "requests", on, active, SIDE_ROW_HOVER)
    }
}
