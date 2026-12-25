//! An optional step on top of the ranked list: findings of one template that renders in a loop stand together.
//! Switched with `limits::GROUP_BY_TEMPLATE`.

use crate::finding::{Finding, Group, Kind};
use crate::findings::{Found, relative, renders};
use crate::intervals::{Interval, burst_intervals, covered, ms};
use crate::limits;
use crate::model::Model;

pub(crate) fn find(model: &Model, found: &[Found]) -> Vec<Group> {
    if !limits::GROUP_BY_TEMPLATE {
        return Vec::new();
    }
    let mut groups: Vec<Group> = Vec::new();
    for (i, Found { finding, .. }) in found.iter().enumerate() {
        let Some(name) = finding.place.single_template() else {
            continue;
        };
        if finding.dev || finding.kind == Kind::Error || !is_in_place(finding) {
            continue;
        }
        match groups.iter_mut().find(|group| group.template == name) {
            Some(group) => group.findings.push(i),
            None => groups.push(Group {
                template: name.to_owned(),
                renders: renders(model, name),
                cost_ms: 0.0,
                share: 0.0,
                ranges: Vec::new(),
                findings: vec![i],
            }),
        }
    }
    groups.retain(|group| group.findings.len() > 1 && group.renders >= limits::GROUP_RENDERS);
    for group in &mut groups {
        // The loop of queries first, because that one usually has a real fix.
        group.findings.sort_by_key(|i| found[*i].finding.kind != Kind::NPlusOne);
        // Queries and calls can run at the same time. The other costs leave those out already.
        let members = || group.findings.iter().map(|i| &found[*i]);
        let work: Vec<Interval> = members().flat_map(|member| &member.time_in_place).copied().collect();
        let rest = members().filter(|member| member.time_in_place.is_empty());
        let rest: f64 = rest.map(|member| member.finding.cost_in_place_ms).sum();
        group.cost_ms = (ms(covered(work)) + rest).min(ms(model.duration()));
        group.share = group.cost_ms / ms(model.duration());
        let rows = model
            .templates
            .iter()
            .flatten()
            .filter(|template| template.name == group.template);
        let mut spans: Vec<Interval> = rows
            .flat_map(|t| &t.spans)
            .map(|i| model.trace.spans[*i].interval())
            .collect();
        spans.sort_unstable();
        group.ranges = burst_intervals(&spans)
            .into_iter()
            .map(|range| relative(model, range))
            .collect();
    }
    groups.sort_by(|a, b| b.cost_ms.total_cmp(&a.cost_ms));
    groups
}

/// Not when too much of its cost is elsewhere.
fn is_in_place(finding: &Finding) -> bool {
    finding.cost_in_place_ms >= finding.cost_ms * limits::MOSTLY
}
