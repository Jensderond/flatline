//! What is under the heartbeat: the findings, the trace or the comparison.

use flatline_core::{Analysis, Finding, Range, texts};
use rune::{El, row, spacer};

use crate::controls::{Choice, choices, edge_below};
use crate::state::State;
use crate::theme::*;
use crate::{compare, detail, findings, states, trace};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Findings,
    Trace,
    Compare,
}

pub(crate) fn bar(state: &State, analysis: &Analysis, layout: &Layout) -> El {
    let findings = analysis.findings.iter().filter(|finding| !finding.dev).count();
    let choice = |tab: Tab, name: &'static str, ready: bool, press: fn(&mut State)| Choice {
        name,
        count: (tab == Tab::Findings).then(|| texts::count(findings)),
        on: state.tab == tab,
        press: ready.then_some(press),
    };
    let measuring = (state.tab != Tab::Compare).then(|| states::measuring(state, analysis));
    let measuring = measuring.flatten();
    row()
        .key("under-band")
        .h(layout.pick(40.0, 44.0))
        .pb(1.0)
        .pl(20.0)
        .pr(12.0)
        .gap(10.0)
        .items_center()
        .child(choices(
            "tabs",
            [
                choice(Tab::Findings, "Findings", true, |state| open(state, Tab::Findings)),
                choice(Tab::Trace, "Trace", true, trace::open),
                choice(Tab::Compare, "Compare", compare::READY, |state| {
                    open(state, Tab::Compare)
                }),
            ],
        ))
        .children(trace::back_button(state, layout).or_else(|| compare::back_button(state, layout)))
        .child(spacer())
        .children(measuring.into_iter().flatten())
        .children(compare::unpin_button(state))
        .child(edge_below(HAIR))
}

pub(crate) fn open(state: &mut State, tab: Tab) {
    state.tab = tab;
    state.compare.leave();
    state.go_to_main();
}

pub(crate) fn pane(state: &State, analysis: &Analysis, layout: &Layout) -> El {
    let pane = row().key("pane").grow(1.0).min_h(0.0);
    match (state.tab, state.finding()) {
        (Tab::Trace, _) => pane.child(trace::view(state, analysis, layout)),
        (Tab::Compare, _) => pane.child(compare::view(state, analysis, layout)),
        (Tab::Findings, Some(finding)) => pane
            .child(findings::view(state, analysis, layout))
            .child(detail::view(state, analysis, finding, layout)),
        (Tab::Findings, None) => pane.child(states::without_findings(analysis, layout)),
    }
}

/// The finding that has its name above the heartbeat.
pub(crate) fn finding(state: &State) -> Option<&Finding> {
    match state.tab {
        Tab::Findings => state.finding(),
        Tab::Trace => trace::named(state),
        Tab::Compare => None,
    }
}

/// What is marked in the heartbeat.
pub(crate) fn marked(state: &State, analysis: &Analysis) -> Vec<Range> {
    match state.tab {
        Tab::Findings => state
            .finding()
            .map(|finding| finding.ranges.clone())
            .unwrap_or_default(),
        Tab::Trace => trace::marked(state, analysis),
        Tab::Compare => Vec::new(),
    }
}
