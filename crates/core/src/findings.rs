//! From what ran to a ranked list of findings.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::finding::{
    Caller, ErrorEvidence, Evidence, FileEvidence, Finding, HttpEvidence, Kind, PathLookups, Place, Queries, Range,
    StatementRuns, TemplateEvidence, TemplateLookups,
};
use crate::intervals::{Interval, burst_intervals, clip, covered, gaps, merge, ms};
use crate::limits;
use crate::loops;
use crate::model::{Call, Model, NOT_RECORDED, Query, Role, Statement, Template, are_identical, calls_of};
use crate::samples::is_sample;
use crate::sql;
use crate::texts;

pub(crate) struct Found {
    pub finding: Finding,
    /// When its queries or calls ran in the template of its place. Empty for other kinds.
    pub time_in_place: Vec<Interval>,
    /// Whether other queries or calls ran at the same time.
    pub has_company: bool,
}

/// Errors first, then by cost, and what only happens in development last. Texts are still empty. The second list is
/// what stayed just under the limits.
pub(crate) fn find(model: &Model, tree_index: &[u32]) -> (Vec<Found>, Vec<Finding>) {
    let mut finder = Finder {
        model,
        tree_index,
        found: Vec::new(),
        identities: HashMap::new(),
        near: false,
    };
    finder.errors();
    finder.queries();
    finder.templates();
    finder.files();
    finder.http();
    finder.unexplained_time();
    finder.page();
    finder.missing_file();
    let mut found = std::mem::take(&mut finder.found);
    found.sort_by(|a, b| rank(&a.finding, &b.finding));

    finder.near = true;
    finder.near_queries(&found);
    finder.templates();
    finder.files();
    finder.http();
    let near = finder.found.into_iter().map(|found| found.finding).collect();
    (found, near)
}

pub(crate) fn rank(a: &Finding, b: &Finding) -> Ordering {
    (b.kind == Kind::Error)
        .cmp(&(a.kind == Kind::Error))
        .then(a.dev.cmp(&b.dev))
        .then(b.cost_ms.total_cmp(&a.cost_ms))
}

struct Finder<'a> {
    model: &'a Model<'a>,
    /// Per span of the trace: its index in the tree.
    tree_index: &'a [u32],
    found: Vec<Found>,
    /// How many findings there are with this identity, so that each gets an id of its own.
    identities: HashMap<(Kind, String), usize>,
    /// Looking for what stayed just under the limits, instead of what is over them.
    near: bool,
}

/// What differs per finding; the rest follows from it. Start with `Draft::new` and fill in what there is.
struct Draft {
    kind: Kind,
    /// What makes it the same finding in another request.
    identity: String,
    subject: String,
    place: Place,
    count: usize,
    cost_ms: f64,
    /// The part in the template of `place`.
    count_in_place: usize,
    cost_in_place_ms: f64,
    time_in_place: Vec<Interval>,
    max_gain_ms: f64,
    has_company: bool,
    dev: bool,
    ranges: Vec<Interval>,
    spans: Vec<usize>,
    evidence: Evidence,
}

impl Draft {
    /// Happened once, costs nothing, and is nowhere in particular.
    fn new(kind: Kind, place: Place, evidence: Evidence) -> Self {
        Self {
            kind,
            identity: String::new(),
            subject: String::new(),
            place,
            count: 1,
            cost_ms: 0.0,
            count_in_place: 0,
            cost_in_place_ms: 0.0,
            time_in_place: Vec::new(),
            max_gain_ms: 0.0,
            has_company: false,
            dev: false,
            ranges: Vec::new(),
            spans: Vec::new(),
            evidence,
        }
    }
}

impl Finder<'_> {
    /// Whether something under the limits is worth remembering: half of a finding can be left in it. `limit`: of how often
    /// it may happen.
    fn is_near(&self, count: usize, limit: usize, time: f64) -> bool {
        count as f64 >= limit as f64 * limits::STILL_THERE || time >= limits::CHANGED_MS
    }

    fn add(&mut self, draft: Draft) {
        let Draft {
            kind,
            identity,
            subject,
            place,
            count,
            cost_ms,
            count_in_place,
            cost_in_place_ms,
            time_in_place,
            max_gain_ms,
            has_company,
            dev,
            ranges,
            spans,
            evidence,
        } = draft;
        // Totals of the add-on can be a fraction more than there is, because clocks round.
        let whole = ms(self.model.duration());
        let [cost_ms, cost_in_place_ms, max_gain_ms] = [cost_ms, cost_in_place_ms, max_gain_ms].map(|ms| ms.min(whole));
        let share = cost_ms / whole;
        let costly = share >= limits::ALARM_SHARE && cost_ms >= limits::ALARM_MS;
        let mut spans: Vec<u32> = spans.into_iter().map(|span| self.tree_index[span]).collect();
        spans.sort_unstable();
        spans.dedup();
        // Only has to be the same within one build: pinned requests are analysed again when they are read.
        let nth = self.identities.entry((kind, identity.clone())).or_default();
        *nth += 1;
        let mut hasher = DefaultHasher::new();
        (kind, identity, *nth).hash(&mut hasher);
        let finding = Finding {
            id: format!("{:016x}", hasher.finish()),
            kind,
            subject: texts::one_line(&subject),
            place,
            count,
            cost_ms,
            count_in_place,
            cost_in_place_ms,
            share,
            max_gain_ms: if dev { 0.0 } else { max_gain_ms },
            dev,
            alarm: !dev && (costly || matches!(kind, Kind::Error | Kind::FailedHttpCall)),
            ranges: ranges.into_iter().map(|range| relative(self.model, range)).collect(),
            spans,
            evidence,
            why: String::new(),
            gain: String::new(),
            fixes: Vec::new(),
            prompt: String::new(),
        };
        self.found.push(Found {
            finding,
            time_in_place,
            has_company,
        });
    }

    fn place(&self, spans: impl IntoIterator<Item = usize>) -> Place {
        let mut counts: Vec<(Option<&str>, usize)> = Vec::new();
        for span in spans {
            let name = self.model.template_of(span).map(|template| template.name.as_str());
            match counts.iter_mut().find(|(known, _)| *known == name) {
                Some((_, count)) => *count += 1,
                None => counts.push((name, 1)),
            }
        }
        self.place_of(&counts)
    }

    /// `counts`: how often it happens in each template, `None` for outside templates.
    fn place_of(&self, counts: &[(Option<&str>, usize)]) -> Place {
        if self.model.templates.is_none() {
            return Place::Unknown;
        }
        let total: usize = counts.iter().map(|(_, count)| count).sum();
        let is_most = |count: usize| count as f64 >= total as f64 * limits::MOSTLY;
        let first_of_most = |a: &&(Option<&str>, usize), b: &&(Option<&str>, usize)| a.1.cmp(&b.1);
        let most = |in_template: bool| {
            let rows = counts.iter().rev().filter(|(name, _)| name.is_some() == in_template);
            rows.max_by(first_of_most)
        };
        match (most(true), most(false)) {
            (_, Some((_, outside))) if is_most(*outside) => Place::OutsideTemplates,
            (Some((Some(name), count)), _) => Place::Template {
                name: (*name).to_owned(),
                others: if is_most(*count) { 0 } else { counts.len() - 1 },
                mostly: is_most(*count) && counts.len() > 1,
            },
            _ => Place::OutsideTemplates,
        }
    }

    fn errors(&mut self) {
        let model = self.model;
        let spans = &model.trace.spans;
        // What goes wrong inside a call belongs to the finding about that call.
        let mut in_call = vec![false; spans.len()];
        for i in model.trace.top_down() {
            in_call[i] = model.roles[i] == Role::Http || spans[i].parent.is_some_and(|parent| in_call[parent]);
        }
        let mut wrong: Vec<(usize, String)> = (0..spans.len())
            .filter(|i| !in_call[*i] && (spans[*i].failed || spans[*i].exception.is_some()))
            .map(|i| {
                let exception = spans[i]
                    .exception
                    .as_ref()
                    .map(|e| e.message.as_str())
                    .filter(|text| !text.is_empty());
                (i, exception.unwrap_or(&spans[i].message).trim().to_owned())
            })
            .collect();
        // One failure marks every span it passes through. The longest message says the most.
        wrong.sort_by_key(|(i, message)| (spans[*i].exception.is_none(), usize::MAX - message.len(), *i));
        let mut kept: Vec<(Vec<usize>, String)> = Vec::new();
        for (i, message) in wrong {
            let overlaps = |other: &usize| spans[*other].start <= spans[i].end && spans[i].start <= spans[*other].end;
            let same = |(members, known): &&mut (Vec<usize>, String)| {
                known.contains(&message) && (!message.is_empty() || members.iter().any(overlaps))
            };
            match kept.iter_mut().find(same) {
                Some((members, _)) => members.push(i),
                None => kept.push((vec![i], message)),
            }
        }

        let status = model
            .trace
            .root
            .and_then(|root| spans[root].number("http.response.status_code"));
        if kept.is_empty()
            && let (Some(root), Some(status)) = (model.trace.root, status.filter(|status| *status >= 500.0))
        {
            kept.push((vec![root], format!("The page answers with status {status}")));
        }
        for (members, message) in kept {
            // Each failure starts in a span that has no other one of them inside it.
            let interval = |i: &usize| spans[*i].interval();
            let around = |i: &usize| {
                let (start, end) = interval(i);
                let inside = |other: &usize| start <= interval(other).0 && interval(other).1 <= end;
                members
                    .iter()
                    .any(|other| interval(other) != (start, end) && inside(other))
            };
            let innermost = members.iter().filter(|i| !around(i)).map(interval).collect();
            self.error(&members, message, merge(innermost));
        }
    }

    /// `members`: the spans of these failures, the one that says the most first.
    fn error(&mut self, members: &[usize], message: String, failures: Vec<Interval>) {
        let i = members[0];
        let span = &self.model.trace.spans[i];
        let exception = span.exception.as_ref();
        let stack = exception.map(|e| stack_lines(&e.stack)).unwrap_or_default();
        let statement_of = |i: usize| match self.model.roles[self.model.shown_by[i].unwrap_or(i)] {
            Role::Query(query) => Some(
                self.model.statements[self.model.queries[query].statement]
                    .text
                    .to_owned(),
            ),
            _ => self.model.trace.spans[i].sql().map(str::to_owned),
        };
        let sql = members.iter().find_map(|i| statement_of(*i));
        let origin = exception.and_then(|e| origin(&e.stack));
        let place = match stack.iter().find_map(|line| location(line)) {
            Some(location) => Place::Code {
                location: texts::one_line(&location),
            },
            None => self.place([i]),
        };
        let at = exception.map_or(span.end, |e| if e.at == 0 { span.end } else { e.at });
        let subject = if message.is_empty() {
            format!("{} failed", span.name)
        } else {
            message
        };
        let evidence = Evidence::Error(ErrorEvidence {
            exception: exception.map(|e| e.kind.clone()).unwrap_or_default(),
            message: subject.clone(),
            stack,
            origin,
            sql,
        });
        self.add(Draft {
            identity: subject.clone(),
            subject,
            count: failures.len().max(1),
            count_in_place: failures.len().max(1),
            ranges: match failures.as_slice() {
                [] | [_] => vec![(at, at)],
                several => several.iter().map(|(_, end)| (*end, *end)).collect(),
            },
            spans: members.to_vec(),
            ..Draft::new(Kind::Error, place, evidence)
        });
    }

    fn queries(&mut self) {
        let model = self.model;
        let runs = |statement: usize| -> Vec<&Query> {
            let runs = model.statements[statement].runs.iter();
            runs.map(|q| &model.queries[*q]).collect()
        };
        let schema = (0..model.statements.len()).filter(|s| model.statements[*s].schema);
        let schema: Vec<(usize, Vec<&Query>)> = schema.map(|s| (s, runs(s))).collect();
        if !schema.is_empty() {
            self.query_finding(Kind::SchemaLookups, &schema, None);
        }
        let checks = (0..model.statements.len()).filter(|s| model.statements[*s].table_check);
        let checks: Vec<(usize, Vec<&Query>)> = checks.map(|s| (s, runs(s))).collect();
        if !checks.is_empty() {
            self.query_finding(Kind::TableCheck, &checks, None);
        }
        let known = |statement: &Statement| statement.schema || statement.table_check;
        let mut done: Vec<bool> = model.statements.iter().map(known).collect();
        for found in loops::find(model) {
            for statement in &found.statements {
                done[*statement] = true;
            }
            // Queries of which the statement is lost don't have to be the same one, so nothing says that they are a loop.
            let is_lost = |s: &usize| model.statements[*s].text == NOT_RECORDED;
            if found.statements.iter().all(is_lost) {
                let runs = found.statements.iter().map(|s| (*s, runs(*s))).collect::<Vec<_>>();
                self.query_finding(Kind::RepeatedQuery, &runs, None);
                continue;
            }
            let kind = if found.in_a_row {
                Kind::NPlusOne
            } else {
                Kind::RepeatedQuery
            };
            let bursts = found.statements.iter().flat_map(|s| burst_intervals(&self.runs(*s)));
            let bursts = merge(clip(bursts, model.window));
            let rows: Vec<(usize, Vec<&Query>)> = found.statements.iter().map(|s| (*s, runs(*s))).collect();
            self.query_finding(kind, &rows, Some((found.rounds, bursts)));
        }
        for i in (0..model.statements.len()).filter(|i| !done[*i]) {
            // Taking the same lock again after it was released is no question that has an answer to keep.
            let is_lock = sql::is_lock(&model.statements[i].normalized);
            let mut duplicates = if is_lock { Vec::new() } else { model.same_queries(i) };
            duplicates.retain(|same| same.len() >= limits::DUPLICATE_QUERY);
            let in_duplicate: HashSet<usize> = duplicates.iter().flatten().map(|query| query.span).collect();
            for same in duplicates {
                self.query_finding(Kind::DuplicateQuery, &[(i, same)], None);
            }
            // Several slow runs of one statement are one problem, but a called site has its own.
            let mut slow: BTreeMap<Option<usize>, Vec<&Query>> = BTreeMap::new();
            for query in runs(i) {
                if ms(query.time()) >= limits::SLOW_QUERY_MS && !in_duplicate.contains(&query.span) {
                    slow.entry(model.site[query.span]).or_default().push(query);
                }
            }
            for runs in slow.into_values() {
                self.query_finding(Kind::SlowQuery, &[(i, runs)], None);
            }
        }
    }

    /// Statements without a finding of which half a finding can be left.
    fn near_queries(&mut self, found: &[Found]) {
        let model = self.model;
        let mut seen: HashSet<(&str, bool)> = HashSet::new();
        for Found { finding, .. } in found {
            if let Evidence::Queries(queries) = &finding.evidence {
                let rows = queries.statements.iter();
                seen.extend(rows.map(|row| (row.normalized.as_str(), queries.in_called_site)));
            }
        }
        for (i, statement) in model
            .statements
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.schema && !s.table_check)
        {
            for in_called_site in [false, true] {
                if seen.contains(&(statement.normalized.as_str(), in_called_site)) || sql::is_session(statement.text) {
                    continue;
                }
                let runs = statement.runs.iter().map(|q| &model.queries[*q]);
                let runs: Vec<&Query> = runs
                    .filter(|q| model.site[q.span].is_some() == in_called_site)
                    .collect();
                let time = ms(runs.iter().map(|query| query.time()).sum());
                let is_loop = self.is_near(runs.len(), limits::REPEATED_QUERY, 0.0);
                if self.is_near(runs.len(), limits::REPEATED_QUERY, time) {
                    let kind = if is_loop { Kind::RepeatedQuery } else { Kind::SlowQuery };
                    self.query_finding(kind, &[(i, runs)], None);
                }
            }
        }
    }

    fn runs(&self, statement: usize) -> Vec<Interval> {
        let runs = self.model.statements[statement].runs.iter();
        runs.map(|q| (self.model.queries[*q].start, self.model.queries[*q].end))
            .collect()
    }

    /// `found`: statements with the runs that the finding is about. `looped`: the rounds and the stretches of a loop.
    fn query_finding(&mut self, kind: Kind, found: &[(usize, Vec<&Query>)], looped: Option<(usize, Vec<Interval>)>) {
        let model = self.model;
        let queries: Vec<&Query> = found.iter().flat_map(|(_, runs)| runs.iter().copied()).collect();
        let row = |(statement, runs): &(usize, Vec<&Query>)| {
            let statement = &model.statements[*statement];
            let times: Vec<u64> = runs.iter().map(|q| q.time()).collect();
            StatementRuns {
                sql: runs.first().map_or(statement.text, |query| query.text).to_owned(),
                normalized: statement.normalized.clone(),
                table: sql::main_table(&statement.normalized).map(str::to_owned),
                count: times.len(),
                total_ms: ms(times.iter().sum()),
                slowest_ms: ms(times.iter().copied().max().unwrap_or(0)),
                identical: are_identical(runs),
                literal: runs.iter().all(|query| query.literal),
            }
        };
        let mut rows: Vec<StatementRuns> = found.iter().map(row).collect();
        rows.sort_by(|a, b| b.total_ms.total_cmp(&a.total_ms));

        let place = self.place(queries.iter().map(|q| q.span));
        let own: HashSet<usize> = queries.iter().map(|q| q.span).collect();
        let parts = |q: &&Query| q.parts.clone();
        let time: Vec<Interval> = queries.iter().flat_map(parts).collect();
        let cost = covered(time.clone());
        let in_place = || queries.iter().filter(|q| self.is_in(&place, q.span));
        let time_in_place: Vec<Interval> = in_place().flat_map(parts).collect();
        let count_in_place = in_place().count();
        let has_company = has_company(model.time_alone(&own, time.clone()), cost);
        let elsewhere = queries.iter().filter(|q| model.site[q.span].is_some()).count();
        let max_gain = match &looped {
            // Also the PHP work of the loop, but not the other queries and calls in it.
            Some((_, bursts)) => model.time_alone(&own, bursts.iter().chain(&time).copied().collect()),
            None if kind == Kind::DuplicateQuery => {
                // One run always stays. At best that is the quickest.
                let quickest = queries.iter().min_by_key(|q| q.time()).map(|q| q.span);
                let dropped = || queries.iter().filter(|q| Some(q.span) != quickest);
                model.time_alone(
                    &dropped().map(|q| q.span).collect(),
                    dropped().flat_map(parts).collect(),
                )
            }
            None => model.time_alone(&own, time.clone()),
        };
        let ranges = match &looped {
            Some((_, bursts)) => bursts.clone(),
            None if matches!(kind, Kind::SchemaLookups | Kind::TableCheck) => {
                let mut runs = time;
                runs.sort_unstable();
                burst_intervals(&runs)
            }
            None => merge(time),
        };
        let identity = match kind {
            Kind::SchemaLookups | Kind::TableCheck => String::new(),
            _ => rows
                .iter()
                .map(|row| row.normalized.as_str())
                .min()
                .unwrap_or_default()
                .to_owned(),
        };
        self.add(Draft {
            kind,
            identity,
            subject: subject_of(&rows),
            count: queries.len(),
            cost_ms: ms(cost),
            count_in_place,
            cost_in_place_ms: ms(covered(time_in_place.clone())),
            time_in_place,
            max_gain_ms: ms(max_gain),
            has_company,
            dev: kind == Kind::SchemaLookups,
            spans: queries.iter().map(|q| q.span).collect(),
            evidence: Evidence::Queries(Queries {
                rounds: looped.as_ref().map_or(queries.len(), |(rounds, _)| *rounds),
                loop_ms: looped.map(|(_, bursts)| ms(covered(bursts))),
                in_called_site: elsewhere == queries.len(),
                runs_in_called_site: elsewhere,
                statements: rows,
            }),
            place,
            ranges,
        });
    }

    /// Whether a span is in the template that this place names.
    fn is_in(&self, place: &Place, span: usize) -> bool {
        let template = self.model.template_of(span).map(|template| &template.name);
        matches!(place, Place::Template { name, .. } if Some(name) == template)
    }

    fn templates(&mut self) {
        let model = self.model;
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, inside) in model.inside.iter().enumerate() {
            let parent = model.trace.spans[i].parent.and_then(|parent| model.inside[parent]);
            if let (Some(parent), true) = (parent, *inside == Some(i)) {
                children.entry(parent).or_default().push(i);
            }
        }
        for template in model.templates.iter().flatten() {
            let Some(kind) = self.template_problem(template) else {
                continue;
            };
            let intervals: Vec<Interval> = template
                .spans
                .iter()
                .map(|i| model.trace.spans[*i].interval())
                .collect();
            let names = |spans: Vec<usize>| {
                let mut names: Vec<String> = Vec::new();
                for name in spans.into_iter().filter_map(|i| model.template_of(i)).map(|t| &t.name) {
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
                names
            };
            let parents = template.spans.iter().filter_map(|i| model.trace.spans[*i].parent);
            let mut callers: Vec<Caller> = Vec::new();
            for i in &template.spans {
                let span = &model.trace.spans[*i];
                let Some(caller) = span.parent.and_then(|parent| model.template_of(parent)) else {
                    continue;
                };
                match callers.iter_mut().find(|known| known.template == caller.name) {
                    Some(known) => known.count += calls_of(span),
                    None => callers.push(Caller {
                        template: caller.name.clone(),
                        count: calls_of(span),
                    }),
                }
            }
            callers.sort_by_key(|caller| std::cmp::Reverse(caller.count));
            let children = template.spans.iter().filter_map(|i| children.get(i)).flatten();
            let evidence = Evidence::Template(TemplateEvidence {
                path: template.path.clone(),
                engine: template.engine.clone(),
                part: template.kind.clone(),
                query_ms: template.query_ms,
                slowest_ms: template.slowest_ms,
                self_ms: template.self_ms,
                rendered_by: names(parents.collect()),
                renders: names(children.copied().collect()),
                mostly_by: callers.into_iter().next(),
            });
            let place = Place::Template {
                name: template.name.clone(),
                others: 0,
                mostly: false,
            };
            self.add(Draft {
                identity: [template.engine.as_str(), &template.kind, &template.name].join(" "),
                count: template.count,
                cost_ms: template.own_ms,
                count_in_place: template.count,
                cost_in_place_ms: template.own_ms,
                max_gain_ms: template.own_ms,
                ranges: burst_intervals(&intervals),
                spans: template.spans.clone(),
                ..Draft::new(kind, place, evidence)
            });
        }
    }

    /// One finding for each template, so that its time isn't counted twice. One slow render is a slow template, also when
    /// there are many quick ones.
    fn template_problem(&self, template: &Template) -> Option<Kind> {
        let is_loop = template.is_render() && template.count >= limits::TEMPLATE_RENDERS;
        let average = template.own_ms / template.count.max(1) as f64;
        let slow = if is_loop {
            average.max(template.slowest_ms)
        } else {
            template.own_ms
        };
        let problem = if slow >= limits::SLOW_TEMPLATE_MS {
            Some(Kind::SlowTemplate)
        } else {
            is_loop.then_some(Kind::TemplateRenderedOften)
        };
        if self.near {
            let is_near = self.is_near(template.count, limits::TEMPLATE_RENDERS, template.own_ms);
            (problem.is_none() && is_near).then_some(Kind::TemplateRenderedOften)
        } else {
            problem
        }
    }

    fn files(&mut self) {
        let model = self.model;
        let Some(files) = &model.files else { return };
        let most = files.top_paths.iter().map(|path| path.count).max().unwrap_or(0);
        let many = files.count >= limits::FILE_LOOKUPS || most >= limits::LOOKUPS_OF_ONE_PATH;
        if many == self.near || self.near && files.count == 0 {
            return;
        }
        let mut by: Vec<TemplateLookups> = Vec::new();
        for template in model.templates.iter().flatten().filter(|template| template.lookups > 0) {
            // A template and its blocks and macros are one file.
            match by
                .iter_mut()
                .find(|row| row.template.as_deref() == Some(&template.name))
            {
                Some(row) => {
                    row.count += template.lookups;
                    row.ms += template.files_ms;
                }
                None => by.push(TemplateLookups {
                    template: Some(template.name.clone()),
                    count: template.lookups,
                    ms: template.files_ms,
                }),
            }
        }
        let inside = by.iter().map(|row| row.count).sum::<usize>();
        if model.templates.is_some() && files.count > inside {
            let ms = (files.ms - by.iter().map(|row| row.ms).sum::<f64>()).max(0.0);
            by.push(TemplateLookups {
                template: None,
                count: files.count - inside,
                ms,
            });
        }
        by.sort_by_key(|row| std::cmp::Reverse(row.count));

        let counts: Vec<(Option<&str>, usize)> = by.iter().map(|row| (row.template.as_deref(), row.count)).collect();
        let place = self.place_of(&counts);
        let ((count_in_place, in_place), spans): ((usize, f64), Vec<usize>) = match &place {
            Place::Template { name, others, .. } => {
                let row = by.iter().find(|row| row.template.as_ref() == Some(name));
                let rows = model.templates.iter().flatten().filter(|t| t.lookups > 0);
                let rows = rows.filter(|t| t.name == *name || *others > 0);
                (
                    row.map_or((0, 0.0), |row| (row.count, row.ms)),
                    rows.flat_map(|t| t.spans.clone()).collect(),
                )
            }
            _ => ((0, 0.0), model.trace.root.into_iter().collect()),
        };
        let mut intervals: Vec<Interval> = spans.iter().map(|i| model.trace.spans[*i].interval()).collect();
        intervals.sort_unstable();
        let top_paths = files.top_paths.iter().map(|row| PathLookups {
            path: row.path.clone(),
            count: row.count,
            reads: row.reads(),
            ms: row.ms,
            template: row.template.clone(),
        });
        let evidence = Evidence::Files(FileEvidence {
            distinct_paths: files.distinct_paths,
            top_paths: top_paths.collect(),
            by_template: by,
        });
        self.add(Draft {
            count: files.count,
            cost_ms: files.ms,
            count_in_place,
            cost_in_place_ms: in_place,
            max_gain_ms: files.ms,
            ranges: burst_intervals(&intervals),
            spans,
            ..Draft::new(Kind::ManyFileLookups, place, evidence)
        });
    }

    /// A page with menu and footer for a browser or scanner that asks for a file: nobody sees it.
    fn missing_file(&mut self) {
        let trace = self.model.trace;
        let request = trace.request();
        let renders: usize = self
            .model
            .templates
            .iter()
            .flatten()
            .map(|template| template.count)
            .sum();
        if request.status != Some(404) || !request.is_by_itself() || renders < limits::TEMPLATE_RENDERS {
            return;
        }
        let evidence = Evidence::MissingFile {
            path: request.path,
            renders,
        };
        self.add(Draft {
            cost_ms: ms(self.model.duration()),
            spans: trace.root.into_iter().collect(),
            ..Draft::new(Kind::MissingFilePage, Place::WholePage, evidence)
        });
    }

    /// Not for an error: what a debug page weighs is no problem of the site. It happens at no moment, so it has no ranges.
    fn page(&mut self) {
        let trace = self.model.trace;
        let made = trace
            .request()
            .status
            .is_some_and(|status| (200..300).contains(&status));
        let answer = trace.answer().filter(|answer| answer.html && made);
        let Some(answer) = answer.filter(|answer| answer.bytes >= limits::LARGE_PAGE_BYTES) else {
            return;
        };
        self.add(Draft {
            spans: trace.root.into_iter().collect(),
            ..Draft::new(
                Kind::LargePage,
                Place::WholePage,
                Evidence::Page { bytes: answer.bytes },
            )
        });
    }

    fn http(&mut self) {
        // Calls to one address that all failed, or were all slow, are one problem.
        let mut groups: Vec<Vec<&Call>> = Vec::new();
        for call in &self.model.calls {
            let is_slow = ms(call.end - call.start) >= limits::SLOW_HTTP_MS;
            if !self.near && !is_slow && call.error.is_none() {
                continue;
            }
            let key = |c: &Call| (c.error.is_some(), c.method.clone(), c.host.clone(), c.path.clone());
            match groups.iter_mut().find(|group| key(group[0]) == key(call)) {
                Some(group) => group.push(call),
                None => groups.push(vec![call]),
            }
        }
        if self.near {
            groups.retain(|calls| {
                let time = |call: &&Call| ms(call.end - call.start);
                let slowest = calls.iter().map(time).fold(0.0, f64::max);
                let total = calls.iter().map(time).sum::<f64>();
                calls[0].error.is_none() && slowest < limits::SLOW_HTTP_MS && total >= limits::CHANGED_MS
            });
        }
        for calls in groups {
            let first = calls[0];
            let place = self.place(calls.iter().map(|call| call.span));
            let intervals: Vec<Interval> = calls.iter().map(|call| (call.start, call.end)).collect();
            let time = clip(intervals.iter().copied(), self.model.window);
            let in_place = || calls.iter().filter(|call| self.is_in(&place, call.span));
            let time_in_place = clip(in_place().map(|call| (call.start, call.end)), self.model.window);
            let count_in_place = in_place().count();
            let own: HashSet<usize> = calls.iter().map(|call| call.span).collect();
            let alone = self.model.time_alone(&own, time.clone());
            let kind = if first.error.is_some() {
                Kind::FailedHttpCall
            } else {
                Kind::SlowHttpCall
            };
            let evidence = Evidence::Http(HttpEvidence {
                method: first.method.clone(),
                url: first.url.clone(),
                status: first.status,
                error: first.error.clone(),
                slowest_ms: intervals.iter().map(|(start, end)| ms(end - start)).fold(0.0, f64::max),
            });
            self.add(Draft {
                identity: format!("{} {}{}", first.method, first.host, first.path),
                subject: if first.host.is_empty() {
                    first.url.clone()
                } else {
                    first.host.clone()
                },
                count: calls.len(),
                cost_ms: ms(covered(time.clone())),
                count_in_place,
                cost_in_place_ms: ms(covered(time_in_place.clone())),
                time_in_place,
                max_gain_ms: ms(alone),
                has_company: has_company(alone, covered(time.clone())),
                dev: first.is_local(),
                spans: calls.iter().map(|call| call.span).collect(),
                ranges: merge(time),
                ..Draft::new(kind, place, evidence)
            });
        }
    }

    fn unexplained_time(&mut self) {
        // While spans are still coming in, a gap says nothing.
        if !self.model.trace.is_complete() {
            return;
        }
        for (start, end) in unmeasured(self.model)
            .into_iter()
            .filter(|(a, b)| ms(b - a) >= limits::UNEXPLAINED_MS)
        {
            let work = || {
                self.model
                    .trace
                    .spans
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| explains(self.model, *i))
            };
            let before = work()
                .filter(|(_, span)| span.end <= start)
                .max_by_key(|(_, span)| span.end);
            let after = work().find(|(_, span)| span.start >= end);
            let before = before.map_or("the start".to_owned(), |(i, _)| texts::one_line(&self.describe(i)));
            let after = after.map_or("the end of the request".to_owned(), |(i, _)| {
                texts::one_line(&self.describe(i))
            });
            let place = Place::After { what: before.clone() };
            self.add(Draft {
                identity: format!("{before} / {after}"),
                cost_ms: ms(end - start),
                max_gain_ms: ms(end - start),
                ranges: vec![(start, end)],
                ..Draft::new(Kind::UnexplainedPhpTime, place, Evidence::Gap { before, after })
            });
        }
    }

    fn describe(&self, span: usize) -> String {
        let shown = self.model.shown_by[span].unwrap_or(span);
        match self.model.roles[shown] {
            Role::Query(query) => {
                let statement = &self.model.statements[self.model.queries[query].statement];
                match sql::main_table(&statement.normalized) {
                    Some(table) => format!("the query on {table}"),
                    None => format!("the query {}", sql::brief(&statement.normalized)),
                }
            }
            Role::Http => match self.model.calls.iter().find(|call| call.span == shown) {
                Some(call) => format!("the call to {}", call.host),
                None => "an HTTP call".to_owned(),
            },
            Role::Template => match self.model.template_of(shown) {
                Some(template) => format!("the template {}", template.name),
                None => "a template".to_owned(),
            },
            _ => self.model.trace.spans[shown].name.clone(),
        }
    }
}

/// `alone`: how much of the time no other query or call covers.
fn has_company(alone: u64, cost: u64) -> bool {
    (alone as f64) < cost as f64 * (1.0 - limits::COMPANY)
}

/// Whether a span says what PHP was doing. The request's own spans only say that it ran, and a sample is one moment of
/// it: with those the finding has to stay the same as without.
fn explains(model: &Model, span: usize) -> bool {
    match model.roles[span] {
        Role::Request => false,
        Role::Php => !is_sample(&model.trace.spans[span]),
        _ => true,
    }
}

/// Stretches of the request without any span.
pub(crate) fn unmeasured(model: &Model) -> Vec<Interval> {
    let work = model
        .trace
        .spans
        .iter()
        .enumerate()
        .filter(|(i, _)| explains(model, *i));
    gaps(work.map(|(_, span)| span.interval()).collect(), model.window)
}

pub(crate) fn relative(model: &Model, (start, end): Interval) -> Range {
    Range {
        start_ms: since(model, start),
        end_ms: since(model, end),
    }
}

/// Milliseconds since the start of the request; below zero for a clock that is behind.
pub(crate) fn since(model: &Model, at: u64) -> f64 {
    (at as i64 - model.window.0 as i64) as f64 / 1e6
}

fn subject_of(rows: &[StatementRuns]) -> String {
    if !rows.iter().any(StatementRuns::is_recorded) {
        return "unknown SQL".to_owned();
    }
    let mut tables: Vec<&str> = Vec::new();
    for table in rows.iter().filter_map(|row| row.table.as_deref()) {
        if !tables.contains(&table) {
            tables.push(table);
        }
    }
    match tables.as_slice() {
        [] if rows.iter().all(|row| sql::is_lock(&row.normalized)) => "locks".to_owned(),
        [] => "database".to_owned(),
        [one] => (*one).to_owned(),
        [first, others @ ..] => format!("{first} and {} more", others.len()),
    }
}

/// The frames of a stack trace, without the message above them.
fn frames(stack: &str) -> impl Iterator<Item = &str> {
    let lines = stack.lines().map(str::trim);
    lines.filter_map(|line| line.strip_prefix("at ").or_else(|| line.strip_prefix('#')))
}

fn stack_lines(stack: &str) -> Vec<String> {
    const SHOWN: usize = 12;
    frames(stack).take(SHOWN).map(str::to_owned).collect()
}

/// The file of the first frame that isn't code of others. Without its line, which moves with every edit above it.
fn origin(stack: &str) -> Option<String> {
    /// Frames name a class and the last part of a path, so a package can only be told by its name.
    const OTHERS: [&str; 16] = [
        "Illuminate",
        "Laravel",
        "Livewire",
        "Symfony",
        "craft",
        "yii",
        "Twig",
        "Doctrine",
        "GuzzleHttp",
        "Psr",
        "Monolog",
        "Composer",
        "Carbon",
        "PDO",
        "PDOStatement",
        "{main}",
    ];
    let is_own = |frame: &&str| {
        // A closure has the whole path of its file in its name.
        match frame.split_once("{closure:/") {
            Some((_, path)) => !path.contains("/vendor/"),
            None => {
                !frame.contains("/vendor/") && !OTHERS.contains(&frame.split(['.', '(']).next().unwrap_or_default())
            }
        }
    };
    let place = frames(stack).filter(is_own).find_map(location)?;
    Some(
        place
            .rsplit_once(':')
            .map_or(place.clone(), |(file, _)| file.to_owned()),
    )
}

/// `web.php:135` from `Some\Class.method(web.php:135)`, or from PHP's own `0 /path/web.php(135): method()`.
fn location(frame: &str) -> Option<String> {
    let is_line = |text: &str| text.parse::<u32>().is_ok();
    if let Some((place, _)) = frame.split_once("): ") {
        let (file, line) = place.rsplit_once('(')?;
        let file = file.split_once(' ').map_or(file, |(_, file)| file);
        return is_line(line).then(|| format!("{file}:{line}"));
    }
    let (_, place) = frame.strip_suffix(')')?.rsplit_once('(')?;
    let (file, line) = place.rsplit_once(':')?;
    (!file.is_empty() && is_line(line)).then(|| place.to_owned())
}

/// Renders of the template with this name, for the group it may head.
pub(crate) fn renders(model: &Model, name: &str) -> usize {
    let rows = model
        .templates
        .iter()
        .flatten()
        .filter(|t| t.name == name && t.is_render());
    rows.map(|t| {
        t.count
            .max(t.spans.iter().map(|i| calls_of(&model.trace.spans[*i])).sum())
    })
    .sum()
}

#[cfg(test)]
mod tests {
    use super::{location, origin};

    #[test]
    fn an_error_starts_in_the_first_file_that_is_not_of_a_package() {
        let origin = |frames: &[&str]| origin(&format!("Error: at home\n\tat {}", frames.join("\n\tat ")));
        let connection = "Illuminate.Database.Connection.run(Connection.php:829)";
        let own = "App.Http.Controllers.Blog.show(Blog.php:31)";
        assert_eq!(
            origin(&[connection, own, "App.Kernel.handle(Kernel.php:3)"]).as_deref(),
            Some("Blog.php")
        );
        assert_eq!(origin(&[connection, "{main}(index.php:3)"]), None);
        let closure = "Illuminate.Routing.Files.{closure:/var/www/html/routes/web.php:138}(web.php:138)";
        assert_eq!(origin(&[connection, closure]).as_deref(), Some("web.php"));
        let package = "Illuminate.Pipeline.{closure:/var/www/html/vendor/laravel/src/Pipeline.php:9}(Pipeline.php:9)";
        assert_eq!(origin(&[package]), None);
        let template = "__TwigTemplate_4f1c.doDisplay(blog/_entry.twig:38)";
        assert_eq!(
            origin(&["craft.web.View.render(View.php:512)", template]).as_deref(),
            Some("blog/_entry.twig")
        );
    }

    #[test]
    fn reads_file_and_line_from_a_stack_frame() {
        assert_eq!(
            location("App.Http.Kernel.handle(web.php:135)").as_deref(),
            Some("web.php:135")
        );
        assert_eq!(
            location("0 /var/www/html/index.php(12): run()").as_deref(),
            Some("/var/www/html/index.php:12")
        );
        assert_eq!(location("Unknown.main(Unknown Source)"), None);
        assert_eq!(location("{main}"), None);
    }
}
