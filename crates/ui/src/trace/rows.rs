//! From the tree of spans to the rows of the timeline: repeats folded, unfolded as far as asked for.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use flatline_core::{Analysis, Evidence, Finding, Kind, Layer, Range, Tree};

use crate::findings::in_group;

static MADE: AtomicU64 = AtomicU64::new(0);

/// Up to this depth everything that ran once is unfolded.
const UNFOLDED: usize = 4;

/// The row of the request itself.
pub(super) const REQUEST: u64 = 0;

#[derive(Clone)]
pub(super) struct Line {
    /// The same for the same work in another load of the page.
    pub key: u64,
    pub depth: usize,
    pub what: What,
    /// In order of their start. Of file lookups the spans that did them, and none when nothing was measured.
    pub spans: Vec<u32>,
    pub count: usize,
    /// Of an unfolded repeat: the first and the last run that this is.
    pub nth: Option<(usize, usize)>,
    pub from_ms: f64,
    pub to_ms: f64,
    pub ms: f64,
    pub own_ms: f64,
    /// `None` when nothing is inside.
    pub open: Option<bool>,
    /// Part of the finding that the trace was opened from.
    pub marked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum What {
    Request,
    /// Index in `Tree::works`.
    Work(u32),
    /// Unfolds a repeat into its runs. What is in them stands above it, added up.
    OneByOne(u32),
    Lookups,
    NothingMeasured,
}

/// Which row of a span this is: it can be in several.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    Folded,
    Run,
    OneByOne,
    Lookups,
    Other,
}

impl Line {
    fn part(&self) -> Part {
        match self.what {
            What::Work(_) if self.nth.is_some() => Part::Run,
            What::Work(_) => Part::Folded,
            What::OneByOne(_) => Part::OneByOne,
            What::Lookups => Part::Lookups,
            _ => Part::Other,
        }
    }

    /// The figures of its spans.
    fn add_up(&mut self, tree: &Tree) {
        let all = || self.spans.iter().map(|span| &tree.spans[*span as usize]);
        let end = tree.duration_ms;
        let from_ms = all().map(|span| span.start_ms).fold(end, f64::min).max(0.0);
        let to_ms = all().map(|span| span.start_ms + span.ms).fold(0.0, f64::max).min(end);
        let (count, ms, own_ms) = if self.what == What::Lookups {
            let ms = all().map(|span| span.files_ms).sum();
            (all().map(|span| span.lookups as usize).sum(), ms, ms)
        } else {
            let ms = tree.time(&self.spans);
            // What ran at the same time counts once.
            let own_ms = all().map(|span| span.own_ms).sum::<f64>().min(ms);
            (all().map(|span| span.calls as usize).sum(), ms, own_ms)
        };
        (self.count, self.from_ms, self.to_ms) = (count, from_ms, to_ms);
        (self.ms, self.own_ms) = (ms, own_ms);
    }
}

/// The spans that did the same work, in order of their start.
fn by_work(tree: &Tree) -> HashMap<u64, Vec<u32>> {
    let mut spans: HashMap<u64, Vec<u32>> = HashMap::new();
    for (i, span) in (0..).zip(&tree.spans) {
        spans.entry(tree.works[span.work as usize].id).or_default().push(i);
    }
    let start = |i: &u32| tree.spans[*i as usize].start_ms;
    for spans in spans.values_mut() {
        spans.sort_by(|a, b| start(a).total_cmp(&start(b)));
    }
    spans
}

/// Something that went wrong in a span.
pub(super) struct Failure {
    pub word: &'static str,
    /// Asks for attention.
    pub alarm: bool,
    pub message: String,
}

pub(super) struct Rows {
    pub lines: Vec<Line>,
    /// Per span the innermost row that shows it.
    row_of: Vec<Option<u32>>,
    pub failures: Rc<HashMap<u32, Failure>>,
    /// Another number each time that rows are made.
    pub stamp: u64,
}

impl Rows {
    pub fn new(analysis: &Analysis, finding: Option<&Finding>, open: &HashMap<u64, bool>) -> Self {
        let tree = &analysis.tree;
        let builder = Builder::new(analysis, finding, open);
        let mut lines = Vec::new();
        // Not recursive, because a trace can be thousands of levels deep.
        let mut next = vec![builder.request()];
        while let Some(line) = next.pop() {
            if line.what == What::Request || line.open == Some(true) {
                next.extend(builder.inside(&line).into_iter().rev());
            }
            lines.push(line);
        }
        Self::of(lines, tree, Rc::new(failures(analysis)))
    }

    fn of(lines: Vec<Line>, tree: &Tree, failures: Rc<HashMap<u32, Failure>>) -> Self {
        let mut row_of = vec![None; tree.spans.len()];
        for (at, line) in (0..).zip(&lines) {
            if matches!(line.what, What::Request | What::Work(_)) {
                for span in &line.spans {
                    row_of[*span as usize] = Some(at);
                }
            }
        }
        Self {
            lines,
            row_of,
            failures,
            stamp: MADE.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Only what ran in this part of the request, and what that is in. A repeat counts the runs that are left, and
    /// every row keeps its key and its number.
    pub fn within(&self, tree: &Tree, part: &Range) -> Self {
        let spans = tree.spans.iter();
        let mut is_in: Vec<bool> = spans
            .map(|span| part.touches(span.start_ms, span.start_ms + span.ms))
            .collect();
        for (i, span) in tree.spans.iter().enumerate().rev() {
            if let Some(parent) = span.parent.filter(|_| is_in[i]) {
                is_in[parent as usize] = true;
            }
        }
        let lines = self.lines.iter().filter_map(|line| match line.what {
            What::Request => Some(line.clone()),
            What::NothingMeasured => part.touches(line.from_ms, line.to_ms).then(|| line.clone()),
            _ => {
                let left = line.spans.iter().copied().filter(|span| is_in[*span as usize]);
                let left: Vec<u32> = left.collect();
                match left.len() {
                    0 => None,
                    all if all == line.spans.len() => Some(line.clone()),
                    _ => {
                        let mut line = line.clone();
                        line.spans = left;
                        line.add_up(tree);
                        Some(line)
                    }
                }
            }
        });
        Self::of(lines.collect(), tree, self.failures.clone())
    }

    pub fn position(&self, key: u64) -> Option<usize> {
        self.lines.iter().position(|line| line.key == key)
    }

    /// More spans of the same trace came in. Those around others come last, so rows hang elsewhere now. What was selected
    /// and unfolded by hand is found again by its spans: the first of each row still is the n-th that did that work.
    pub fn found_again(
        &self,
        before: &Analysis,
        now: &Analysis,
        finding: Option<&Finding>,
        open: &HashMap<u64, bool>,
        selected: Option<usize>,
    ) -> (HashMap<u64, bool>, Option<u64>) {
        let (old, new) = (by_work(&before.tree), by_work(&now.tree));
        let moved = |span: u32| {
            let id = before.tree.works[before.tree.spans[span as usize].work as usize].id;
            let nth = old.get(&id)?.iter().position(|other| *other == span)?;
            new.get(&id)?.get(nth).copied()
        };
        let first = |line: &Line| line.spans.first().and_then(|span| moved(*span));
        let by_hand = self
            .lines
            .iter()
            .filter_map(|line| Some((line.part(), first(line)?, *open.get(&line.key)?)));
        let by_hand: Vec<(Part, u32, bool)> = by_hand.collect();
        let selected = selected.map(|at| &self.lines[at]);
        let target = selected.and_then(|line| Some((line.part(), first(line)?)));
        let parent = |span: &u32| now.tree.spans[*span as usize].parent;
        let around: Vec<u32> = target.map_or(Vec::new(), |(_, span)| {
            std::iter::successors(parent(&span), parent).collect()
        });

        let mut open = HashMap::new();
        loop {
            let rows = Self::new(now, finding, &open);
            let known = open.len();
            for line in &rows.lines {
                let (Some(is_open), false) = (line.open, open.contains_key(&line.key)) else {
                    continue;
                };
                let has = |span: &u32| line.spans.contains(span);
                let hides_target = target.is_some_and(|(part, span)| {
                    let within = match line.part() {
                        Part::Folded => part != Part::Folded,
                        Part::OneByOne => part == Part::Run,
                        _ => false,
                    };
                    (within && has(&span)) || (line.part() == Part::Folded && around.iter().any(has))
                });
                let wish = by_hand.iter().find(|(part, span, _)| *part == line.part() && has(span));
                let wish = hides_target || wish.map_or(is_open, |(.., open)| *open);
                if wish != is_open {
                    open.insert(line.key, wish);
                }
            }
            if open.len() == known {
                let row = target.and_then(|(part, span)| {
                    let same = rows
                        .lines
                        .iter()
                        .find(|line| line.part() == part && line.spans.contains(&span));
                    same.or_else(|| rows.lines.get(rows.row_of[span as usize]? as usize))
                });
                return (open, row.map(|line| line.key));
            }
        }
    }

    /// The row to start on: the first of the finding, in the place where it takes most time. Of an error the innermost.
    pub fn first_marked(&self, kind: Kind) -> Option<usize> {
        let marked = || (0..self.lines.len()).filter(|at| self.lines[*at].marked);
        if kind == Kind::Error {
            return marked().next_back();
        }
        // Rows of one depth without a higher one in between are in the same place.
        let mut places: Vec<(usize, f64)> = Vec::new();
        let mut last = 0;
        for at in marked() {
            let depth = self.lines[at].depth;
            let is_same = !places.is_empty()
                && self.lines[last].depth == depth
                && self.lines[last..at].iter().all(|line| line.depth >= depth);
            match places.last_mut().filter(|_| is_same) {
                Some((_, ms)) => *ms += self.lines[at].ms,
                None => places.push((at, self.lines[at].ms)),
            }
            last = at;
        }
        let most = places.into_iter().rev().max_by(|a, b| a.1.total_cmp(&b.1));
        most.map(|(at, _)| at)
    }

    /// The innermost row of what ran at this moment.
    pub fn at(&self, tree: &Tree, ms: f64) -> usize {
        let covers = |line: &Line| line.from_ms <= ms && ms <= line.to_ms;
        let mut gaps = self.lines.iter().enumerate();
        if let Some((gap, _)) = gaps.find(|(_, line)| line.what == What::NothingMeasured && covers(line)) {
            return gap;
        }
        let running = tree.running(ms);
        let row = running.iter().rev().find_map(|span| self.row_of[*span as usize]);
        row.map_or(0, |at| at as usize)
    }
}

/// What a span failed with, as the findings tell it.
fn failures(analysis: &Analysis) -> HashMap<u32, Failure> {
    let mut failures = HashMap::new();
    for finding in &analysis.findings {
        let (word, message) = match &finding.evidence {
            Evidence::Error(error) => ("Error", error.message.clone()),
            Evidence::Http(call) if finding.kind == Kind::FailedHttpCall => {
                ("Failed", call.error.clone().unwrap_or_default())
            }
            _ => continue,
        };
        for span in &finding.spans {
            failures.entry(*span).or_insert(Failure {
                word,
                alarm: finding.alarm,
                message: message.clone(),
            });
        }
    }
    for (i, _) in (0..).zip(&analysis.tree.spans).filter(|(_, span)| span.failed) {
        failures.entry(i).or_insert(Failure {
            word: "Failed",
            alarm: false,
            message: String::new(),
        });
    }
    failures
}

struct Builder<'a> {
    analysis: &'a Analysis,
    tree: &'a Tree,
    finding: Option<&'a Finding>,
    /// What was folded and unfolded by hand.
    open: &'a HashMap<u64, bool>,
    /// The spans of the finding.
    marked: Vec<bool>,
    /// The spans around those, which have to be unfolded to see them.
    around: Vec<bool>,
    /// Where nothing was measured, with the span in which that is.
    gaps: Vec<(Option<u32>, Range)>,
}

impl<'a> Builder<'a> {
    fn new(analysis: &'a Analysis, finding: Option<&'a Finding>, open: &'a HashMap<u64, bool>) -> Self {
        let tree = &analysis.tree;
        let mut builder = Self {
            analysis,
            tree,
            finding,
            open,
            marked: vec![false; tree.spans.len()],
            around: vec![false; tree.spans.len()],
            gaps: analysis
                .heartbeat
                .gaps
                .iter()
                .map(|gap| (around_gap(tree, gap), *gap))
                .collect(),
        };
        let Some(finding) = finding else { return builder };
        for span in &finding.spans {
            builder.marked[*span as usize] = true;
        }
        match finding.kind {
            Kind::ManyFileLookups => {
                for (i, _) in (0..).zip(&tree.spans).filter(|(_, span)| span.lookups > 0) {
                    if builder.marks_lookups(&[i]) {
                        builder.unfold(Some(i));
                    }
                }
            }
            Kind::UnexplainedPhpTime => {
                let gap = builder.gaps.iter().find(|(_, gap)| finding.ranges.contains(gap));
                builder.unfold(gap.and_then(|(around, _)| *around));
            }
            _ => {
                for span in &finding.spans {
                    builder.unfold(tree.spans[*span as usize].parent);
                }
            }
        }
        builder
    }

    /// This span and those around it.
    fn unfold(&mut self, mut at: Option<u32>) {
        while let Some(span) = at.filter(|span| !std::mem::replace(&mut self.around[*span as usize], true)) {
            at = self.tree.spans[span as usize].parent;
        }
    }

    /// The finding is about the lookups of the whole page, but in a group about those of that template only.
    fn marks_lookups(&self, spans: &[u32]) -> bool {
        self.finding.is_some_and(|finding| {
            finding.kind == Kind::ManyFileLookups
                && if in_group(self.analysis, finding) {
                    spans.iter().all(|span| self.marked[*span as usize])
                } else {
                    !spans.iter().any(|span| self.is_in_called_site(*span))
                }
        })
    }

    /// Another site did this, when the page called it.
    fn is_in_called_site(&self, span: u32) -> bool {
        let parent = |span: &u32| self.tree.spans[*span as usize].parent;
        let layer = |span: u32| self.tree.works[self.tree.spans[span as usize].work as usize].layer;
        std::iter::successors(parent(&span), parent).any(|around| layer(around) == Layer::Http)
    }

    fn marks(&self, spans: &[u32]) -> bool {
        let is_about_spans = self
            .finding
            .is_some_and(|finding| finding.kind != Kind::ManyFileLookups);
        is_about_spans && spans.iter().all(|span| self.marked[*span as usize])
    }

    fn request(&self) -> Line {
        let spans: Vec<u32> = self.tree.request.into_iter().collect();
        let ms = self.analysis.totals.duration_ms;
        Line {
            key: REQUEST,
            depth: 0,
            what: What::Request,
            marked: !spans.is_empty() && self.marks(&spans),
            count: 1,
            nth: None,
            from_ms: 0.0,
            to_ms: ms,
            ms,
            own_ms: spans.first().map_or(ms, |root| self.tree.spans[*root as usize].own_ms),
            spans,
            open: None,
        }
    }

    /// The rows in an unfolded one.
    fn inside(&self, line: &Line) -> Vec<Line> {
        match line.what {
            What::Lookups | What::NothingMeasured => Vec::new(),
            What::OneByOne(_) => self.one_by_one(line),
            What::Request if line.spans.is_empty() => self.children(line, self.tree.tops()),
            What::Work(_) if line.spans.len() > 1 && !self.has_content(&line.spans) => self.one_by_one(line),
            What::Request | What::Work(_) => {
                let children = line.spans.iter().flat_map(|span| {
                    let span = &self.tree.spans[*span as usize];
                    span.first_child..span.first_child + span.children
                });
                let mut inside = self.children(line, children.collect());
                if let (What::Work(work), true) = (line.what, line.spans.len() > 1) {
                    inside.push(self.line(line, What::OneByOne(work), line.spans.clone(), &mut HashMap::new()));
                }
                inside
            }
        }
    }

    fn has_content(&self, spans: &[u32]) -> bool {
        let mut spans = spans.iter().map(|span| &self.tree.spans[*span as usize]);
        spans.any(|span| span.children > 0 || span.lookups > 0)
    }

    /// These spans folded, with where nothing was measured in between, and the file lookups of `parent` itself.
    fn children(&self, parent: &Line, children: Vec<u32>) -> Vec<Line> {
        // What belongs to the finding gets rows of its own, so that those add up to its figures.
        let (marked, others): (Vec<u32>, Vec<u32>) = children.into_iter().partition(|span| self.marks(&[*span]));
        let mut seen = HashMap::new();
        let mut lines: Vec<Line> = Vec::new();
        for row in [marked, others]
            .into_iter()
            .flat_map(|spans| self.tree.fold_spans(spans))
        {
            lines.push(self.line(parent, What::Work(row.work), row.spans, &mut seen));
        }
        let is_here = |around: &Option<u32>| match around {
            Some(span) => parent.spans.contains(span),
            None => parent.what == What::Request && parent.spans.is_empty(),
        };
        for (_, gap) in self.gaps.iter().filter(|(around, _)| is_here(around)) {
            let mut line = self.line(parent, What::NothingMeasured, Vec::new(), &mut seen);
            let finding = self.finding.filter(|finding| finding.kind == Kind::UnexplainedPhpTime);
            line.marked = finding.is_some_and(|finding| finding.ranges.contains(gap));
            (line.from_ms, line.to_ms) = (gap.start_ms, gap.end_ms);
            line.ms = gap.end_ms - gap.start_ms;
            line.own_ms = line.ms;
            line.count = 1;
            lines.push(line);
        }
        lines.sort_by(|a, b| a.from_ms.total_cmp(&b.from_ms));
        let with_lookups = parent.spans.iter().copied();
        let with_lookups: Vec<u32> = with_lookups
            .filter(|span| self.tree.spans[*span as usize].lookups > 0)
            .collect();
        if !with_lookups.is_empty() {
            lines.push(self.line(parent, What::Lookups, with_lookups, &mut seen));
        }
        lines
    }

    fn one_by_one(&self, parent: &Line) -> Vec<Line> {
        let (mut before, mut seen) = (0, HashMap::new());
        let runs = parent.spans.iter().map(|span| {
            let work = self.tree.spans[*span as usize].work;
            let mut line = self.line(parent, What::Work(work), vec![*span], &mut seen);
            line.nth = Some((before + 1, before + line.count));
            // Of a long list only what is asked for unfolds.
            line.open = line.open.map(|_| self.is_open(line.key, false));
            before += line.count;
            line
        });
        runs.collect()
    }

    /// `seen`: how many rows there are already with the same name in the same parent.
    fn line(&self, parent: &Line, what: What, spans: Vec<u32>, seen: &mut HashMap<u64, usize>) -> Line {
        let name = match what {
            // Which of the tables comes first says nothing about lookups of the schema.
            What::Work(work) if self.tree.works[work as usize].schema => under(parent.key, &"schema"),
            What::Work(work) => under(parent.key, &self.tree.works[work as usize].id),
            What::OneByOne(_) => under(parent.key, &"one by one"),
            What::Lookups => under(parent.key, &"lookups"),
            What::Request | What::NothingMeasured => under(parent.key, &"nothing"),
        };
        let nth = seen.entry(name).or_default();
        *nth += 1;
        let key = under(name, nth);

        let lookups = what == What::Lookups;
        let content = self.has_content(&spans) || spans.len() > 1;
        let marked = if lookups {
            self.marks_lookups(&spans)
        } else {
            matches!(what, What::Work(_)) && self.marks(&spans)
        };
        let hides_marked = matches!(what, What::Work(_)) && spans.iter().any(|span| self.around[*span as usize]);
        let once = spans.len() == 1 && parent.depth + 1 < UNFOLDED;
        let mut line = Line {
            key,
            depth: parent.depth + 1,
            what,
            count: 0,
            nth: None,
            from_ms: 0.0,
            to_ms: 0.0,
            ms: 0.0,
            own_ms: 0.0,
            open: (content && !lookups).then(|| self.is_open(key, once || hides_marked)),
            marked,
            spans,
        };
        line.add_up(self.tree);
        line
    }

    fn is_open(&self, key: u64, normally: bool) -> bool {
        self.open.get(&key).copied().unwrap_or(normally)
    }
}

/// The innermost span that covers a stretch in which nothing was measured. That is the request, or a second span
/// that some frameworks make for it.
fn around_gap(tree: &Tree, gap: &Range) -> Option<u32> {
    let mut around = None;
    let mut candidates = 0..tree.tops().len() as u32;
    // Times are rounded to nanoseconds.
    let slack = 1e-5;
    while let Some(i) = candidates.clone().find(|i| {
        let span = &tree.spans[*i as usize];
        span.start_ms <= gap.start_ms + slack && span.start_ms + span.ms >= gap.end_ms - slack
    }) {
        around = Some(i);
        let span = &tree.spans[i as usize];
        candidates = span.first_child..span.first_child + span.children;
    }
    around
}

fn under(parent: u64, name: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    (parent, name).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use flatline_core::{Framework, Site, Trace};
    use serde_json::{Value, json};

    use super::*;

    /// Any numbers, the same every time.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % n
        }
    }

    /// A trace that nobody would write by hand: spans in any order and of any length, parents that are missing,
    /// a second request inside the first, failures, and file lookups everywhere.
    fn nonsense(dice: &mut Dice) -> Analysis {
        let spans = 1 + dice.below(120);
        let with_request = dice.below(5) > 0;
        let spans: Vec<Value> = (0..spans)
            .map(|i| {
                let is_request = i == 0 && with_request;
                let start = if is_request { 0 } else { dice.below(900) };
                let end = if is_request {
                    1000
                } else {
                    start + dice.below(400) * dice.below(2)
                };
                let text = |key: &str, value: String| json!({ "key": key, "value": { "stringValue": value } });
                let number = |key: &str, value: u64| json!({ "key": key, "value": { "doubleValue": value } });
                let some = dice.below(4);
                let (name, kind, attributes) = match dice.below(4) {
                    _ if is_request => (
                        "GET /".to_owned(),
                        2,
                        vec![
                            text("insights.parts", "templates,files".into()),
                            number("file.count", 3000),
                            number("file.ms", 40),
                        ],
                    ),
                    0 => (
                        "PDO::query".to_owned(),
                        3,
                        vec![
                            text("db.system.name", "mysql".into()),
                            text(
                                "db.query.text",
                                format!("select * from t{some} where id = {}", dice.below(3)),
                            ),
                        ],
                    ),
                    1 => (
                        "GET".to_owned(),
                        3,
                        vec![text("url.full", format!("https://a.test/{some}?{}", dice.below(3)))],
                    ),
                    2 => (
                        format!("twig {some}"),
                        1,
                        vec![
                            text("template.name", some.to_string()),
                            text("template.kind", ["render", "macro"][dice.below(2) as usize].into()),
                            number("template.self_ms", dice.below(60)),
                            number("template.calls", dice.below(4)),
                            number("file.count", dice.below(9)),
                            number("file.ms", dice.below(3)),
                        ],
                    ),
                    _ => (
                        format!("php {some}"),
                        if dice.below(9) == 0 { 2 } else { 1 },
                        Vec::new(),
                    ),
                };
                let parent = 1 + dice.below(i + 3);
                let parent = if is_request {
                    String::new()
                } else {
                    format!("{parent:016x}")
                };
                json!({
                    "traceId": "0dd", "spanId": format!("{:016x}", i + 1), "parentSpanId": parent,
                    "flags": 0x100, "name": name, "kind": kind, "attributes": attributes,
                    "startTimeUnixNano": (1_790_000_000_000 + start) * 1_000_000,
                    "endTimeUnixNano": (1_790_000_000_000 + end) * 1_000_000,
                    "status": { "code": if dice.below(15) == 0 { 2 } else { 0 }, "message": "" },
                })
            })
            .collect();
        let answer = json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": spans }] }] } });
        let site = Site {
            name: "shop".into(),
            framework: Framework::Craft,
        };
        Analysis::new(&Trace::from_json(answer.to_string().as_bytes()).unwrap(), &site)
    }

    #[test]
    fn every_span_of_any_trace_can_be_unfolded() {
        let mut dice = Dice(4);
        for _ in 0..400 {
            let analysis = nonsense(&mut dice);
            let mut open = HashMap::new();
            // Unfold until nothing is folded.
            let rows = loop {
                let rows = Rows::new(&analysis, None, &open);
                let folded: Vec<u64> = rows
                    .lines
                    .iter()
                    .filter(|line| line.open == Some(false))
                    .map(|line| line.key)
                    .collect();
                if folded.is_empty() {
                    break rows;
                }
                open.extend(folded.into_iter().map(|key| (key, true)));
            };
            let keys: HashSet<u64> = rows.lines.iter().map(|line| line.key).collect();
            assert_eq!(keys.len(), rows.lines.len(), "each row has a key of its own");
            let alone = rows.lines.iter().filter(|line| line.spans.len() == 1);
            let shown: HashSet<u32> = alone.flat_map(|line| line.spans.clone()).collect();
            assert_eq!(shown.len(), analysis.tree.spans.len());
            // Runs are counted on from one row to the next, also when a span stands for several.
            let mut before: HashMap<usize, usize> = HashMap::new();
            for line in &rows.lines {
                if let Some((first, last)) = line.nth {
                    assert_eq!(last + 1 - first, line.count);
                    assert!(first == 1 || first == before[&line.depth] + 1, "{first}");
                    before.insert(line.depth, last);
                }
            }
            let end = analysis.totals.duration_ms;
            for line in &rows.lines {
                assert!(
                    line.ms <= end + 1e-6 && line.from_ms >= 0.0 && line.to_ms <= end,
                    "{} {}",
                    line.ms,
                    end
                );
            }
        }
    }

    #[test]
    fn the_rows_of_any_finding_are_unfolded_and_add_up() {
        let mut dice = Dice(5);
        let mut checked = 0;
        for _ in 0..400 {
            let analysis = nonsense(&mut dice);
            for finding in &analysis.findings {
                let rows = Rows::new(&analysis, Some(finding), &HashMap::new());
                let marked: Vec<&Line> = rows.lines.iter().filter(|line| line.marked).collect();
                let about = format!("{:?} {}", finding.kind, finding.subject);
                assert!(rows.first_marked(finding.kind).is_some(), "{about}");
                match finding.evidence {
                    Evidence::Queries(_) | Evidence::Http(_) => {
                        let spans: usize = marked.iter().map(|line| line.count).sum();
                        assert_eq!(spans, finding.count, "{about}");
                        // In several places at the same time it counts once in the finding, and in each of the rows.
                        let sum: f64 = marked.iter().map(|line| line.ms).sum();
                        assert!(sum >= finding.cost_ms - 1e-3, "{about}: {sum} {}", finding.cost_ms);
                        if marked.len() == 1 {
                            assert!(
                                (sum - finding.cost_ms).abs() < 1e-3,
                                "{about}: {sum} {}",
                                finding.cost_ms
                            );
                        }
                        checked += 1;
                    }
                    Evidence::Files(_) => {
                        let lookups: usize = marked.iter().map(|line| line.count).sum();
                        let is_grouped = in_group(&analysis, finding);
                        let whole = if is_grouped {
                            finding.count_in_place
                        } else {
                            finding.count
                        };
                        assert_eq!(lookups, whole, "{about}");
                    }
                    _ => {}
                }
            }
        }
        assert!(checked > 500, "{checked}");
    }
}
