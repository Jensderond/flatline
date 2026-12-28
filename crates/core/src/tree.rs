//! The nested timeline, with repeats folded into one row.
//!
//! The spans stay flat, so a trace of any depth or size can be sent and unfolded row by row:
//! `fold(&tree.tops())` gives the first rows, and `fold(&row.spans)` what is inside a row.

use std::hash::{DefaultHasher, Hash, Hasher};

use serde::{Deserialize, Serialize};

use crate::analysis::Layer;
use crate::finding::Range;
use crate::findings::since;
use crate::intervals::{Interval, burst_intervals, clip, covered, hull, merge, ms};
use crate::limits::REPEATED_QUERY;
use crate::model::{Model, NOT_RECORDED, Role, calls_of};
use crate::sql;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    /// Parents before children, and the children of one span next to each other.
    pub spans: Vec<TreeSpan>,
    pub works: Vec<Work>,
    /// The request's own span. `None` while the trace is still coming in, because that span ends last.
    pub request: Option<u32>,
    /// Of the request. A span can run on after it.
    pub duration_ms: f64,
    /// Templates that have no span, because there were too many. A `shared_ms` can miss their time.
    pub templates_without_span: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeSpan {
    /// Index in `Tree::works`.
    pub work: u32,
    /// Its own SQL or URL, when that differs from the one in `Work`: other values in the same statement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub parent: Option<u32>,
    pub first_child: u32,
    pub children: u32,
    /// Renders of a template that share this span; otherwise 1.
    pub calls: u32,
    pub start_ms: f64,
    /// From its start to its end. Of a shared span that is from the first render to the last, see `shared_ms`.
    pub ms: f64,
    /// Several renders share this span, with other work in between. This is how long they took together: the self
    /// times that the add-on recorded for them and for the templates in them, which never overlap. What a page puts in
    /// the blocks of its layout belongs to the page, so it isn't in the time of a layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_ms: Option<f64>,
    /// Without what runs inside it.
    pub own_ms: f64,
    pub lookups: u32,
    pub files_ms: f64,
    pub failed: bool,
    /// Whether its start is in the heartbeat.
    #[serde(default, skip_serializing_if = "Beat::is_loud")]
    pub beat: Beat,
}

/// How the start of a query, template or call shows in the heartbeat. Other work never does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Beat {
    #[default]
    Loud,
    /// Only happens in development.
    Dev,
    /// Not at all, such as connecting to the database.
    Silent,
}

impl Beat {
    fn is_loud(&self) -> bool {
        *self == Self::Loud
    }
}

/// What a span did. Spans with the same work fold into one row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    /// The same in another request that did the same, whatever the values in its text.
    pub id: u64,
    pub label: String,
    pub layer: Layer,
    /// The SQL, URL or template name in full, of the first span that did it.
    pub detail: String,
    pub schema: bool,
}

/// One row of the timeline: a span, or several that did the same.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub work: u32,
    pub count: usize,
    /// In order of their start.
    pub spans: Vec<u32>,
    pub start_ms: f64,
    /// How long at least one of them ran within the request, as findings count it. Of queries only the time that the
    /// database worked, without the PHP work between executing and fetching.
    pub ms: f64,
    pub own_ms: f64,
}

impl Tree {
    pub fn tops(&self) -> Vec<u32> {
        (0..)
            .zip(&self.spans)
            .take_while(|(_, span)| span.parent.is_none())
            .map(|(i, _)| i)
            .collect()
    }

    /// The children of all these spans together, repeats folded, in order of their first start.
    pub fn fold(&self, parents: &[u32]) -> Vec<Row> {
        self.fold_spans(parents.iter().flat_map(|parent| {
            let parent = &self.spans[*parent as usize];
            parent.first_child..parent.first_child + parent.children
        }))
    }

    /// These spans themselves, repeats folded.
    pub fn fold_spans(&self, spans: impl IntoIterator<Item = u32>) -> Vec<Row> {
        // Schema lookups differ in their table only, so they fold together.
        let schema = self.works.iter().position(|work| work.schema).unwrap_or(0) as u32;
        let mut row_of = vec![usize::MAX; self.works.len()];
        let mut rows: Vec<Row> = Vec::new();
        for i in spans {
            let span = &self.spans[i as usize];
            let work = if self.works[span.work as usize].schema {
                schema
            } else {
                span.work
            };
            let slot = &mut row_of[work as usize];
            if *slot == usize::MAX {
                *slot = rows.len();
                rows.push(Row {
                    work,
                    count: 0,
                    spans: Vec::new(),
                    start_ms: span.start_ms,
                    ms: 0.0,
                    own_ms: 0.0,
                });
            }
            let row = &mut rows[*slot];
            row.count += span.calls as usize;
            row.spans.push(i);
            row.own_ms += span.own_ms;
        }
        let start = |i: &u32| self.spans[*i as usize].start_ms;
        for row in &mut rows {
            row.spans.sort_by(|a, b| start(a).total_cmp(&start(b)));
            row.start_ms = start(&row.spans[0]);
            row.ms = self.time(&row.spans);
            // What ran at the same time counts once.
            row.own_ms = row.own_ms.min(row.ms);
        }
        rows.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        rows
    }

    /// How long at least one of these spans ran within the request: `Row::ms`.
    pub fn time(&self, spans: &[u32]) -> f64 {
        let (mut runs, mut idle, mut longest, mut shared) = (Vec::new(), 0.0, 0.0_f64, 0.0);
        for span in spans.iter().map(|i| &self.spans[*i as usize]) {
            if let Some(ms) = span.shared_ms {
                shared += ms;
                continue;
            }
            let run = clip([span.interval()], self.window());
            if self.works[span.work as usize].layer == Layer::Database {
                idle += (ms(covered(run.clone())) - span.own_ms).max(0.0);
            }
            longest = longest.max(span.own_ms);
            runs.extend(run);
        }
        let once = ms(covered(runs));
        (shared + (once - idle).max(longest.min(once))).min(self.duration_ms)
    }

    /// What surely ran at this moment, from the outside in. Of a shared span that is only known when something in it
    /// ran.
    pub fn running(&self, ms: f64) -> Vec<u32> {
        let mut inside = vec![false; self.spans.len()];
        let mut innermost = None;
        for (i, span) in self.spans.iter().enumerate() {
            let covers = span.start_ms <= ms && ms <= span.start_ms + span.ms;
            inside[i] = covers && span.parent.is_none_or(|parent| inside[parent as usize]);
            if inside[i] && span.shared_ms.is_none() {
                innermost = Some(i as u32);
            }
        }
        let parent = |i: &u32| self.spans[*i as usize].parent;
        let mut chain: Vec<u32> = std::iter::successors(innermost, parent).collect();
        chain.reverse();
        chain
    }

    /// The stretches of the request in which these spans ran. Those of a loop are joined where it went on.
    pub fn stretches(&self, spans: &[u32]) -> Vec<Range> {
        let spans = spans.iter().map(|i| &self.spans[*i as usize]);
        let mut runs: Vec<Interval> = spans.map(TreeSpan::interval).collect();
        runs.sort_unstable();
        let stretches = if runs.len() < REPEATED_QUERY {
            merge(runs)
        } else {
            burst_intervals(&runs)
        };
        let stretches = stretches.into_iter();
        let range = |(start, end): Interval| Range {
            start_ms: ms(start),
            end_ms: ms(end),
        };
        stretches.map(range).collect()
    }

    fn window(&self) -> Interval {
        (0, nanoseconds(self.duration_ms))
    }
}

impl TreeSpan {
    /// Since the start of the request. What a clock that is behind puts before it starts with it.
    fn interval(&self) -> Interval {
        (nanoseconds(self.start_ms), nanoseconds(self.start_ms + self.ms))
    }
}

fn nanoseconds(ms: f64) -> u64 {
    (ms.max(0.0) * 1e6).round() as u64
}

/// The tree, and per span of the trace its index in there.
pub(crate) fn build(model: &Model) -> (Tree, Vec<u32>) {
    let spans = &model.trace.spans;
    let shown = |i: &usize| model.shown_by[*i].is_none();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); spans.len()];
    let mut order: Vec<usize> = Vec::new();
    for i in (0..spans.len()).filter(shown) {
        let mut parent = spans[i].parent;
        while let Some(hidden) = parent.filter(|p| !shown(p)) {
            parent = spans[hidden].parent;
        }
        match parent {
            Some(parent) => children[parent].push(i),
            None => order.push(i),
        }
    }

    let mut index = vec![0; spans.len()];
    let mut parents: Vec<Option<u32>> = vec![None; order.len()];
    let mut first_child = Vec::new();
    let mut next = 0;
    while let Some(span) = order.get(next).copied() {
        index[span] = next as u32;
        first_child.push(order.len() as u32);
        order.extend(&children[span]);
        parents.resize(order.len(), Some(next as u32));
        next += 1;
    }
    for i in 0..spans.len() {
        if let Some(shown) = model.shown_by[i] {
            index[i] = index[shown];
        }
    }

    // Per template span: its own queries and calls.
    let mut waits: Vec<Vec<Interval>> = vec![Vec::new(); spans.len()];
    for (i, interval) in model.database().chain(model.http()) {
        if let Some(template) = model.inside[i] {
            waits[template].push(interval);
        }
    }

    let shared = shared_times(model, &order, &children);
    let beats = beats(model);
    let mut works = Works::default();
    let tree_spans = order
        .iter()
        .zip(parents)
        .zip(first_child)
        .map(|((i, parent), first_child)| {
            let span = &spans[*i];
            let mut interval = span.interval();
            let files = if model.roles[*i] == Role::Request {
                files_outside_templates(model, *i)
            } else {
                lookups(span)
            };
            let own = match model.roles[*i] {
                Role::Query(query) => {
                    // A query of no time at all, or outside the request, has no parts.
                    if !model.queries[query].parts.is_empty() {
                        interval = hull(&model.queries[query].parts);
                    }
                    ms(model.queries[query].time())
                }
                Role::Template => {
                    span.amount("template.self_ms") - ms(covered(std::mem::take(&mut waits[*i]))) - files.1
                }
                _ => {
                    let alone = children[*i].iter().filter(|child| shared[**child].is_none());
                    let inside = clip(alone.map(|child| spans[*child].interval()), span.interval());
                    let together: f64 = children[*i].iter().filter_map(|child| shared[*child]).sum();
                    ms(span.end - span.start) - ms(covered(inside)) - together - files.1
                }
            };
            let (work, detail) = works.index(model, *i);
            TreeSpan {
                work,
                detail: (detail != works.list[work as usize].detail).then(|| detail.to_owned()),
                parent,
                first_child,
                children: children[*i].len() as u32,
                calls: calls_of(span) as u32,
                start_ms: since(model, interval.0),
                ms: ms(interval.1 - interval.0),
                shared_ms: shared[*i],
                own_ms: own.max(0.0),
                lookups: files.0 as u32,
                files_ms: files.1,
                failed: span.failed || span.exception.is_some(),
                beat: beats[*i],
            }
        });
    (
        Tree {
            spans: tree_spans.collect(),
            works: works.list,
            request: model.trace.root.map(|root| index[root]),
            duration_ms: ms(model.duration()),
            templates_without_span: model
                .trace
                .root
                .map_or(0, |root| spans[root].amount("template.spans_dropped") as usize),
        },
        index,
    )
}

/// Per span of the trace how it shows in the heartbeat.
fn beats(model: &Model) -> Vec<Beat> {
    let of = |dev: bool| if dev { Beat::Dev } else { Beat::Loud };
    let mut beats: Vec<Beat> = (0..model.trace.spans.len())
        .map(|i| match model.roles[i] {
            Role::Request | Role::Php => Beat::Loud,
            Role::Template if model.inside[i] == Some(i) => Beat::Loud,
            _ => Beat::Silent,
        })
        .collect();
    for query in &model.queries {
        beats[query.span] = of(model.statements[query.statement].schema);
    }
    for call in &model.calls {
        beats[call.span] = of(call.is_local());
    }
    beats
}

/// Per span of the trace that stands for several renders: how long those took together.
///
/// The add-on records from when until when, and the self time of each template without the templates in it. Self times
/// never overlap, so the ones in a span add up to the time in it. `order`: parents before children.
fn shared_times(model: &Model, order: &[usize], children: &[Vec<usize>]) -> Vec<Option<f64>> {
    let mut inside = vec![0.0; model.trace.spans.len()];
    let mut shared = vec![None; model.trace.spans.len()];
    for i in order.iter().rev() {
        let span = &model.trace.spans[*i];
        // Templates of a called site ran in another process, while this one waited.
        let below = children[*i].iter().filter(|child| model.roles[**child] != Role::Http);
        let below: f64 = below.map(|child| inside[*child]).sum();
        inside[*i] = below
            + if model.roles[*i] == Role::Template {
                span.amount("template.self_ms")
            } else {
                0.0
            };
        if model.roles[*i] == Role::Template && calls_of(span) > 1 {
            shared[*i] = Some(inside[*i].min(ms(span.end - span.start)));
        }
    }
    shared
}

fn lookups(span: &crate::trace::Span) -> (usize, f64) {
    (span.amount("file.count") as usize, span.amount("file.ms"))
}

/// The request's own span has the totals of the page, those of its templates included.
fn files_outside_templates(model: &Model, span: usize) -> (usize, f64) {
    let (count, time) = lookups(&model.trace.spans[span]);
    if Some(span) != model.trace.root {
        return (count, time);
    }
    let inside: usize = model.templates.iter().flatten().map(|template| template.lookups).sum();
    let inside_ms = model.template_time().map_or(0.0, |(_, files)| files);
    (count.saturating_sub(inside), (time - inside_ms).max(0.0))
}

#[derive(Default)]
struct Works {
    list: Vec<Work>,
    known: std::collections::HashMap<(Layer, String), u32>,
}

impl Works {
    /// The index of what this span did, and that in full.
    fn index<'a>(&mut self, model: &Model<'a>, i: usize) -> (u32, &'a str) {
        let span = &model.trace.spans[i];
        let (layer, key, detail) = match model.roles[i] {
            Role::Query(query) => {
                let statement = &model.statements[model.queries[query].statement];
                let text = span.sql();
                (Layer::Database, &statement.normalized, text.unwrap_or(statement.text))
            }
            Role::Database => (Layer::Database, &span.name, span.sql().unwrap_or(&span.name)),
            Role::Http => (Layer::Http, &span.name, span.url().unwrap_or(&span.name)),
            Role::Template => (
                Layer::Templates,
                &span.name,
                span.text("template.name").unwrap_or(&span.name),
            ),
            Role::Request | Role::Php => (Layer::Php, &span.name, span.name.as_str()),
        };
        // Calls are the same work when they go to the same address.
        let key = if layer == Layer::Http {
            detail.split('?').next().unwrap_or(detail)
        } else {
            key.as_str()
        };
        if let Some(known) = self.known.get(&(layer, key.to_owned())) {
            return (*known, detail);
        }
        let schema = matches!(model.roles[i], Role::Query(q) if model.statements[model.queries[q].statement].schema);
        let label = match model.roles[i] {
            Role::Query(_) if key == NOT_RECORDED => key.trim_matches(['(', ')']).to_owned(),
            Role::Query(_) => sql::brief(key),
            Role::Http => format!("{} {key}", span.text("http.request.method").unwrap_or_default())
                .trim()
                .to_owned(),
            Role::Template => detail.to_owned(),
            _ => span.name.clone(),
        };
        let index = self.list.len() as u32;
        let mut id = DefaultHasher::new();
        (layer, key).hash(&mut id);
        self.known.insert((layer, key.to_owned()), index);
        self.list.push(Work {
            id: id.finish(),
            label,
            layer,
            detail: detail.to_owned(),
            schema,
        });
        (index, detail)
    }
}
