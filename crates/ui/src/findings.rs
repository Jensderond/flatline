//! What makes the request slow, most expensive first.

use flatline_core::{Analysis, Finding, Group, Kind, ListItem, texts};
use rune::{El, ScrollSpec, Tx, col, el, row, text};

use crate::controls::{Pressed, edge_right, list, list_row, tile_in};
use crate::state::{Pane, State};
use crate::theme::*;
use crate::{menu, names, part};

pub fn view(state: &State, analysis: &Analysis, layout: &Layout) -> El {
    let selected = state.finding().map(|finding| &finding.id);
    let active = state.pane == Pane::Main;
    let reds = state.reds();
    let mut rows = Vec::new();
    // How many of the next findings belong to the group above them.
    let mut members = 0;
    let mut seen_dev = false;
    let mut after_group = false;
    let part = state.part();
    for item in part::listed(analysis, part.as_ref()) {
        let row = match item {
            ListItem::Group(group) => {
                let shown = group.findings.iter().map(|i| &analysis.findings[*i]);
                let shown: Vec<&Finding> = shown.filter(|finding| part::is_in(finding, part.as_ref())).collect();
                members = shown.len();
                head(group, &shown, reds)
            }
            ListItem::Finding(finding) => {
                if finding.dev && !seen_dev {
                    seen_dev = true;
                    let words = text("Only in development").font(ui(12.0, 18.0, 400.0));
                    rows.push(words.color(color(SOFT)).h(28.0).pt(9.0).px(12.0));
                    after_group = false;
                }
                let on = selected == Some(&finding.id);
                let look = Look { on, active, reds };
                if members > 0 {
                    members -= 1;
                    let row = child(finding, look);
                    rows.push(row);
                    after_group = members == 0;
                    continue;
                }
                single(finding, look)
            }
        };
        rows.push(if std::mem::take(&mut after_group) {
            row.mt(5.0)
        } else {
            row
        });
    }
    let (x, y) = layout.pick((6.0, 4.0), (8.0, 6.0));
    let list = list(
        col().key("findings"),
        Pane::Main,
        "Findings, most expensive first",
        state.finding.clone(),
    );
    let list = list
        .w(layout.left - 1.0)
        .h_full()
        .px(x)
        .py(y)
        .scroll(ScrollSpec::default())
        .scroll_margin(8.0)
        .children(rows);
    el().w(layout.left).h_full().child(list).child(edge_right(HAIR))
}

/// Whether the row is selected, and whether its list has the keyboard.
#[derive(Clone, Copy)]
struct Look {
    on: bool,
    active: bool,
    reds: Reds,
}

impl Look {
    fn soft(self) -> u32 {
        if self.on && self.active { SOFT_ON } else { SOFT }
    }

    fn track(self) -> u32 {
        if self.on && self.active { TRACK_ON } else { GRID }
    }
}

/// What every row of a finding does.
fn pressable(shape: El, finding: &Finding, look: Look) -> El {
    let (id, hovered) = (finding.id.clone(), finding.id.clone());
    let selected = finding.id.clone();
    let shape = menu::on_row(shape, move |state, _| state.select_finding(&selected))
        .key(finding.id.clone())
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            state.select_finding(&id);
        })
        .on_double_press(|state: &mut State, tx: &mut Tx| {
            tx.instant();
            crate::trace::open(state);
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            tx.instant();
            if inside {
                state.peek = Some(hovered.clone());
            } else if state.peek.as_ref() == Some(&hovered) {
                state.peek = None;
            }
        });
    list_row(shape, "findings", look.on, look.active, ROW_HOVER)
}

/// Shown in red when it needs attention.
fn cost(finding: &Finding, cost_ms: f64, look: Look) -> El {
    let words = match finding.kind {
        Kind::Error => "Error".to_owned(),
        Kind::LargePage => texts::cost(finding),
        _ => texts::time(cost_ms),
    };
    if finding.alarm {
        return tile_in(look.reds, &words, ui(14.0, 18.0, 700.0), 6.0);
    }
    let (ink, weight) = if finding.dev { (SECOND, 500.0) } else { (INK, 700.0) };
    text(words).font(figures(14.0, 18.0, weight)).color(color(ink))
}

fn share(share: f64, ink: u32, look: Look) -> El {
    let part = (share as f32).min(1.0);
    let bar = el()
        .grow(1.0)
        .h(3.0)
        .radius(1.5)
        .fill(color(look.track()))
        .child(el().w_frac(part).min_w(2.0).h(3.0).radius(1.5).fill(color(ink)));
    let percent = text(texts::percent(share))
        .font(figures(13.0, 17.0, 400.0))
        .color(color(look.soft()))
        .align(rune::Align::End)
        .min_w(27.0);
    row().h(17.0).gap(7.0).items_center().child(bar).child(percent)
}

fn words(first: El, second: String, ink: u32) -> El {
    let second = text(second).font(ui(13.0, 17.0, 400.0)).color(color(ink)).truncate();
    col().grow(1.0).min_w(0.0).child(first).child(second)
}

fn times(count: usize, look: Look) -> Option<El> {
    (count > 1).then(|| {
        text(format!("{}×", texts::count(count)))
            .font(figures(14.0, 18.0, 400.0))
            .color(color(look.soft()))
    })
}

fn single(finding: &Finding, look: Look) -> El {
    let ink = if finding.dev { SECOND } else { INK };
    let weight = if finding.dev { 500.0 } else { 650.0 };
    let more = if finding.kind == Kind::Error {
        let subject = text(finding.subject.clone()).font(BODY).color(color(look.soft()));
        Some(subject.truncate().grow(1.0))
    } else {
        times(finding.count, look)
    };
    let title = row()
        .gap(7.0)
        .child(
            text(finding.kind.label())
                .font(ui(14.0, 18.0, weight))
                .color(color(ink)),
        )
        .children(more);
    let share = (!matches!(finding.kind, Kind::Error | Kind::LargePage)).then(|| {
        let bar = if finding.dev { look.reds.dim } else { look.reds.bar };
        share(finding.share, bar, look)
    });
    let cost = row()
        .justify_end()
        .mr(if finding.alarm { -6.0 } else { 0.0 })
        .child(cost(finding, finding.cost_ms, look));
    let shape = row()
        .h(46.0)
        .pl(12.0)
        .pr(10.0)
        .gap(12.0)
        .items_center()
        .radius(7.0)
        .child(words(title, names::about(finding), look.soft()))
        .child(col().w(88.0).min_h(35.0).child(cost).children(share));
    pressable(shape, finding, look)
}

/// A finding of the template that stands above it: with what is in that template, so that the rows add up.
fn child(finding: &Finding, look: Look) -> El {
    let subject = (!finding.subject.is_empty()).then(|| {
        let subject = text(finding.subject.clone()).font(BODY).color(color(look.soft()));
        subject.truncate()
    });
    let shape = row()
        .h(29.0)
        .ml(14.0)
        .pl(12.0)
        .pr(10.0)
        .gap(7.0)
        .items_center()
        .corners([0.0, 7.0, 7.0, 0.0])
        .child(text(finding.kind.label()).font(ui(14.0, 18.0, 550.0)).color(color(INK)))
        .children(times(finding.count_in_place, look))
        .child(el().grow(1.0).min_w(0.0).children(subject))
        .child(
            row()
                .min_w(58.0)
                .justify_end()
                .mr(if finding.alarm { -6.0 } else { 0.0 })
                .child(cost(finding, finding.cost_in_place_ms, look)),
        )
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(1.0).fill(color(EDGE)));
    pressable(shape, finding, look)
}

/// The template that its findings stand under, with what they cost together. `shown`: those in the list.
fn head(group: &Group, shown: &[&Finding], reds: Reds) -> El {
    let look = Look {
        on: false,
        active: false,
        reds,
    };
    let title = text(names::short(&group.template).to_owned())
        .font(ui(14.0, 18.0, 650.0))
        .color(color(INK))
        .truncate();
    let under = format!(
        "{} renders, {}",
        texts::count(group.renders),
        texts::counted(shown.len(), "finding", "findings")
    );
    let cost = text(texts::time(group.cost_ms))
        .font(figures(14.0, 18.0, 700.0))
        .color(color(INK));
    let first = shown.first().map(|finding| finding.id.clone());
    row()
        .key(format!("group-{}", group.template))
        .h(44.0)
        .pl(12.0)
        .pr(10.0)
        .gap(12.0)
        .items_center()
        .radius(7.0)
        .hover_fill(color(ROW_HOVER))
        .pressed(SELECTED)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            if let Some(id) = &first {
                state.select_finding(id);
            }
        })
        .child(words(title, under, SOFT))
        .child(
            col()
                .w(88.0)
                .child(row().justify_end().child(cost))
                .child(share(group.share, reds.bar, look)),
        )
}

/// Whether it stands under the name of its template.
pub fn in_group(analysis: &Analysis, finding: &Finding) -> bool {
    let mut members = analysis.groups.iter().flat_map(|group| &group.findings);
    members.any(|i| analysis.findings[*i].id == finding.id)
}
