//! The nested timeline, with repeats folded into one row.
//!
//! The spans stay flat, so a trace of any depth or size can be sent and unfolded row by row:
//! `fold(&tree.tops())` gives the first rows, and `fold(&row.spans)` what is inside a row.

use serde::{Deserialize, Serialize};

use crate::analysis::Layer;
use crate::findings::since;
use crate::intervals::{Interval, covered, hull, ms};
use crate::model::{Model, Role, calls_of};
use crate::sql;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    /// Parents before children, and the children of one span next to each other.
    pub spans: Vec<TreeSpan>,
    pub works: Vec<Work>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeSpan {
    /// Index in `Tree::works`.
    pub work: u32,
    pub parent: Option<u32>,
    pub first_child: u32,
    pub children: u32,
    /// Renders of a template that share this span; otherwise 1.
    pub calls: u32,
    pub start_ms: f64,
    pub ms: f64,
    /// Without what runs inside it.
    pub own_ms: f64,
    pub lookups: u32,
    pub files_ms: f64,
    pub failed: bool,
}

/// What a span did. Spans with the same work fold into one row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub label: String,
    pub layer: Layer,
    /// The SQL, URL or template name in full.
    pub detail: String,
    pub schema: bool,
}

/// One row of the timeline: a span, or several that did the same.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub work: u32,
    pub count: usize,
    pub spans: Vec<u32>,
    pub start_ms: f64,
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
            row.start_ms = row.start_ms.min(span.start_ms);
            row.ms += span.ms;
            row.own_ms += span.own_ms;
        }
        rows.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        rows
    }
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
                    interval = hull(&model.queries[query].parts);
                    ms(model.queries[query].time())
                }
                Role::Template => {
                    span.amount("template.self_ms") - ms(covered(std::mem::take(&mut waits[*i]))) - files.1
                }
                _ => {
                    let inside = children[*i].iter().map(|child| spans[*child].interval());
                    ms(span.end - span.start) - ms(covered(crate::intervals::clip(inside, span.interval()))) - files.1
                }
            };
            TreeSpan {
                work: works.index(model, *i),
                parent,
                first_child,
                children: children[*i].len() as u32,
                calls: calls_of(span) as u32,
                start_ms: since(model, interval.0),
                ms: ms(interval.1 - interval.0),
                own_ms: own.max(0.0),
                lookups: files.0 as u32,
                files_ms: files.1,
                failed: span.failed || span.exception.is_some(),
            }
        });
    (
        Tree {
            spans: tree_spans.collect(),
            works: works.list,
        },
        index,
    )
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
    fn index(&mut self, model: &Model, i: usize) -> u32 {
        let span = &model.trace.spans[i];
        let (layer, key, detail) = match model.roles[i] {
            Role::Query(query) => {
                let statement = &model.statements[model.queries[query].statement];
                (Layer::Database, &statement.normalized, statement.text)
            }
            Role::Database => (
                Layer::Database,
                &span.name,
                span.first_text(&["db.query.text", "db.statement"])
                    .unwrap_or(&span.name),
            ),
            Role::Http => (
                Layer::Http,
                &span.name,
                span.first_text(&["url.full", "http.url"]).unwrap_or(&span.name),
            ),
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
            return *known;
        }
        let schema = matches!(model.roles[i], Role::Query(q) if model.statements[model.queries[q].statement].schema);
        let label = match model.roles[i] {
            Role::Query(_) => sql::brief(key),
            Role::Http => format!("{} {key}", span.text("http.request.method").unwrap_or_default())
                .trim()
                .to_owned(),
            Role::Template => detail.to_owned(),
            _ => span.name.clone(),
        };
        let index = self.list.len() as u32;
        self.known.insert((layer, key.to_owned()), index);
        self.list.push(Work {
            label,
            layer,
            detail: detail.to_owned(),
            schema,
        });
        index
    }
}
