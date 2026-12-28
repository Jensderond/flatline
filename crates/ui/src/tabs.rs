//! What is under the heartbeat: the findings, the trace or the comparison.

use flatline_core::{Analysis, Finding, Range, texts};
use rune::{El, Tx, row, spacer};

use crate::controls::{Choice, choices, edge_below};
use crate::state::State;
use crate::theme::*;
use crate::{compare, copy, detail, findings, part, states, trace};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Findings,
    Trace,
    Compare,
}

pub(crate) fn bar(state: &State, analysis: &Analysis, layout: &Layout) -> El {
    let part = state.part();
    let findings = analysis.findings.iter();
    let findings = findings
        .filter(|finding| !finding.dev && part::is_in(finding, part.as_ref()))
        .count();
    let choice = |tab: Tab, name, key, help, press: fn(&mut State, &mut Tx)| Choice {
        name,
        count: (tab == Tab::Findings && analysis.too_large.is_none()).then(|| texts::count(findings)),
        on: state.tab == tab,
        help,
        key,
        press,
    };
    // In a small window there is no room for it beside the name of a part.
    let says_so = state.tab != Tab::Compare && !(layout.small() && part.is_some());
    let measuring = says_so.then(|| states::measuring(state, analysis)).flatten();
    // What isn't measured has to fit too.
    let short = layout.small() && measuring.is_some();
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
            "What to show of this request",
            [
                choice(
                    Tab::Findings,
                    "Findings",
                    "F",
                    "What makes this request slow",
                    |state, _| {
                        open(state, Tab::Findings);
                    },
                ),
                choice(Tab::Trace, "Trace", "T", "Everything that ran", |state, _| {
                    trace::open(state)
                }),
                choice(
                    Tab::Compare,
                    "Compare",
                    "D",
                    "Next to the pinned request",
                    |state, _| {
                        open(state, Tab::Compare);
                    },
                ),
            ],
        ))
        .children(trace::back_button(state, layout).or_else(|| compare::back_button(state, layout)))
        .children(part::whole_button(state))
        .child(spacer())
        .children(measuring.into_iter().flatten())
        .children(copy::small_button(state, short))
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
    if analysis.too_large.is_some() {
        return pane.child(states::too_large(analysis));
    }
    match (state.tab, state.finding()) {
        (Tab::Trace, _) => pane.child(trace::view(state, analysis, layout)),
        (Tab::Compare, _) => pane.child(compare::view(state, analysis, layout)),
        (Tab::Findings, Some(finding)) => pane
            .child(findings::view(state, analysis, layout))
            .child(detail::view(state, analysis, finding, layout)),
        (Tab::Findings, None) if state.part().is_some() && !analysis.findings.is_empty() => {
            pane.child(part::without_findings())
        }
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
