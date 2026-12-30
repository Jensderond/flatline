//! Which PHP functions take the time of a page, from samples: now and then the add-on writes down what PHP was doing,
//! with all the functions that led to it. One load has few of them, so those of many loads are added up.
//!
//! The samples are counted, and the lengths of their spans are not added up: those are the time between two samples that
//! look alike, so a function that is called often and is quick each time has almost none.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::limits;
use crate::model::{Model, Role};
use crate::texts::one_line;
use crate::trace::{Span, Trace};

/// The functions of several loads, of one page or more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Functions {
    /// Only those with samples.
    pub loads: usize,
    /// How many pages those are of.
    #[serde(default)]
    pub pages: usize,
    /// Loads that aren't in these figures: they have no samples, or a part of their data is missing.
    pub lost: usize,
    /// How long a load takes on average.
    pub duration_ms: f64,
    pub samples: usize,
    /// About how much time lies between two samples.
    pub interval_ms: f64,
    /// Not in these figures: PHP waited for the database or another server.
    pub waiting_ms: f64,
    /// With all that they call. The most expensive first, each with what it calls right after it.
    pub functions: Vec<Function>,
    /// What PHP itself was busy with, without what that calls. The most expensive first.
    pub own: Vec<OwnTime>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    /// What it nearly always leads to, and where its time goes: the last function of that kind.
    pub through: Option<String>,
    /// How many of the functions above it in the list it belongs to.
    pub depth: usize,
    /// In one load, on average. An estimate, as is all of this.
    pub ms: f64,
    /// Two times out of three the real time is no further away than this.
    pub margin_ms: f64,
    /// Part of the load, from 0 to 1.
    pub share: f64,
    pub samples: usize,
    /// On how many pages it was seen. A quick one can be on more.
    #[serde(default)]
    pub pages: usize,
    /// The template in which it runs most, if templates are measured.
    pub template: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnTime {
    pub name: String,
    pub ms: f64,
    pub samples: usize,
}

/// What PHP did at one moment, or at several after each other.
struct Sample {
    /// From the start of the request to what ran at that moment, each function once: where it is called first.
    stack: Vec<usize>,
    /// What ran.
    last: usize,
    count: usize,
    template: Option<String>,
    /// PHP did nothing itself.
    waits: bool,
    page: usize,
}

/// Whether the span is a sample, and not something that was measured from start to end.
pub(crate) fn is_sample(span: &Span) -> bool {
    span.has("code.stacktrace")
}

/// `None` when nothing was sampled. Of several pages every load counts as much, so they need about as many loads each. Loads
/// that miss a part of their data are left out: what is missing would make the rest look more expensive.
pub fn functions(loads: &[Trace]) -> Option<Functions> {
    let whole = loads.iter().filter(|load| load.is_complete());
    let models: Vec<Model> = whole.map(Model::new).collect();
    let interval = interval(&models)?;
    let mut names = Names::default();
    let mut samples: Vec<Sample> = Vec::new();
    let mut duration = 0;
    let mut sampled = 0;
    let mut pages: Vec<(String, String)> = Vec::new();
    for model in &models {
        let before = samples.len();
        samples.extend(read(model, interval, &mut names));
        if samples.len() > before {
            let request = model.trace.request();
            let address = (request.method.clone(), request.full_address());
            let page = pages.iter().position(|known| *known == address).unwrap_or_else(|| {
                pages.push(address);
                pages.len() - 1
            });
            samples[before..].iter_mut().for_each(|sample| sample.page = page);
            sampled += 1;
            duration += model.duration();
        }
    }
    let all: usize = samples.iter().map(|sample| sample.count).sum();
    let duration_ms = duration as f64 / 1e6 / sampled as f64;
    // Moments that weren't sampled, such as the very start of a request, are taken to be like the others.
    let each = duration_ms / all as f64;
    let waiting: usize = samples.iter().filter(|one| one.waits).map(|one| one.count).sum();
    samples.retain(|sample| !sample.waits);

    let mut own: HashMap<usize, usize> = HashMap::new();
    for sample in &samples {
        *own.entry(sample.last).or_default() += sample.count;
    }
    let own = own.into_iter().filter(|(_, count)| *count >= limits::FEWEST_SAMPLES);
    let own = own.map(|(function, count)| OwnTime {
        name: names.list[function].clone(),
        ms: count as f64 * each,
        samples: count,
    });
    let mut own: Vec<OwnTime> = own.collect();
    own.sort_by(|a, b| b.samples.cmp(&a.samples).then_with(|| a.name.cmp(&b.name)));

    let templates = Templates::new(&samples);
    let mut seen_on: HashMap<usize, HashSet<usize>> = HashMap::new();
    for sample in &samples {
        for function in &sample.stack {
            seen_on.entry(*function).or_default().insert(sample.page);
        }
    }
    let found = tree(&samples, &names, all).into_iter().map(|(node, depth)| Function {
        name: names.list[node.function].clone(),
        through: node.through.map(|function| names.list[function].clone()),
        depth,
        ms: node.count as f64 * each,
        margin_ms: (node.count as f64).sqrt() * each,
        share: node.count as f64 / all as f64,
        samples: node.count,
        pages: seen_on.get(&node.function).map_or(0, HashSet::len),
        template: templates.most_of(node.function),
    });
    Some(Functions {
        loads: sampled,
        pages: pages.len(),
        lost: loads.len() - sampled,
        duration_ms,
        samples: all,
        interval_ms: interval / 1e6,
        waiting_ms: waiting as f64 * each,
        functions: found.collect(),
        own,
    })
}

#[derive(Default)]
struct Names {
    list: Vec<String>,
    known: HashMap<String, usize>,
}

impl Names {
    fn index(&mut self, name: &str) -> usize {
        let name = one_line(&name.replace("->", "::"));
        if let Some(known) = self.known.get(&name) {
            return *known;
        }
        self.known.insert(name.clone(), self.list.len());
        self.list.push(name);
        self.list.len() - 1
    }
}

/// The samples of a request by time. Each is the innermost function of one moment. What called it has a span that starts
/// at that moment too when it wasn't there at the sample before.
fn moments(model: &Model) -> Vec<usize> {
    let spans = &model.trace.spans;
    let is_one = |i: usize| model.roles[i] == Role::Php && is_sample(&spans[i]);
    let mut together: HashSet<usize> = HashSet::new();
    for i in (0..spans.len()).filter(|i| is_one(*i)) {
        let above = std::iter::successors(spans[i].parent, |parent| spans[*parent].parent);
        for parent in above {
            if spans[i].start.saturating_sub(spans[parent].start) >= SAME_MOMENT || !together.insert(parent) {
                break;
            }
        }
    }
    let mut found: Vec<usize> = (0..spans.len())
        .filter(|i| is_one(*i) && !together.contains(i))
        .collect();
    found.sort_by_key(|i| (spans[*i].start, *i));
    found
}

/// The spans of one sample start this close to each other, in nanoseconds.
const SAME_MOMENT: u64 = 500_000;

/// The time between two samples, in nanoseconds. The trace doesn't say it. Where PHP did the same for longer, samples are
/// missing in between, so it is one of the shortest times.
fn interval(models: &[Model]) -> Option<f64> {
    let mut between: Vec<u64> = Vec::new();
    let mut is_sampled = false;
    for model in models {
        let moments = moments(model);
        is_sampled |= !moments.is_empty();
        let start = |i: usize| model.trace.spans[i].start;
        let times = moments.windows(2).map(|pair| start(pair[1]) - start(pair[0]));
        between.extend(times.filter(|time| *time >= SAME_MOMENT));
    }
    between.sort_unstable();
    let usual = between.get(between.len() / 10).copied();
    // With one sample for each load there is nothing to go by.
    is_sampled.then(|| usual.map_or(limits::USUAL_INTERVAL_MS * 1e6, |time| time as f64))
}

/// A sample only gets a span when it differs from the one before. So where the next span is further away, the samples in
/// between saw a function that was open already: the same one, or one that called it.
fn read(model: &Model, interval: f64, names: &mut Names) -> Vec<Sample> {
    let spans = &model.trace.spans;
    let calls = Calls::new(model);
    let moments = moments(model);
    let mut found: Vec<Sample> = Vec::new();
    for (at, i) in moments.iter().copied().enumerate() {
        let start = spans[i].start;
        found.push(sample(model, i, names));
        let mut seen = i;
        let end = match moments.get(at + 1) {
            Some(next) => spans[*next].start,
            // The outermost one that is still open ends last.
            None => {
                let above = std::iter::successors(Some(i), |one| spans[*one].parent);
                let ends = above.filter(|one| is_sample(&spans[*one])).map(|one| spans[one].end);
                ends.max().unwrap_or(start)
            }
        };
        for step in 1.. {
            let time = start + (interval * step as f64) as u64;
            // One that comes just before the next is the next.
            if time as f64 + interval / 2.0 > end as f64 {
                break;
            }
            let open =
                |one: &usize| model.roles[*one] == Role::Php && is_sample(&spans[*one]) && spans[*one].end > time;
            let Some(now) = std::iter::successors(Some(i), |one| spans[*one].parent).find(open) else {
                break;
            };
            let waits = calls.run_at(time);
            match found.last_mut() {
                Some(last) if now == seen && last.waits == waits => last.count += 1,
                _ => found.push(Sample {
                    waits,
                    ..sample(model, now, names)
                }),
            }
            seen = now;
        }
    }
    found
}

/// When PHP waits for a query or another server.
struct Calls(Vec<(u64, u64)>);

impl Calls {
    fn new(model: &Model) -> Self {
        let mut times: Vec<(u64, u64)> = (0..model.trace.spans.len())
            .filter(|i| is_call(&model.roles[*i]))
            .map(|i| (model.trace.spans[i].start, model.trace.spans[i].end))
            .collect();
        times.sort_unstable();
        let mut apart: Vec<(u64, u64)> = Vec::new();
        for (start, end) in times {
            match apart.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => apart.push((start, end)),
            }
        }
        Self(apart)
    }

    fn run_at(&self, time: u64) -> bool {
        let before = self.0.partition_point(|(start, _)| *start <= time);
        before > 0 && self.0[before - 1].1 > time
    }
}

fn is_call(role: &Role) -> bool {
    matches!(role, Role::Http | Role::Query(_) | Role::Database)
}

fn sample(model: &Model, i: usize, names: &mut Names) -> Sample {
    let span = &model.trace.spans[i];
    let calls = span
        .text("code.stacktrace")
        .unwrap_or_default()
        .lines()
        .filter_map(called);
    let mut from_inside: Vec<&str> = std::iter::once(span.name.as_str()).chain(calls).collect();
    from_inside.reverse();
    let mut stack: Vec<usize> = Vec::new();
    let mut last = 0;
    for name in from_inside {
        last = names.index(name);
        // A function that calls itself again has its time once.
        if !stack.contains(&last) {
            stack.push(last);
        }
    }
    let mut above = std::iter::successors(span.parent, |parent| model.trace.spans[*parent].parent);
    let template = above.clone().find(|parent| model.roles[*parent] == Role::Template);
    let template = template.and_then(|parent| model.trace.spans[parent].text("template.name"));
    Sample {
        stack,
        last,
        page: 0,
        count: 1,
        template: template.map(one_line),
        waits: above.any(|parent| is_call(&model.roles[parent])) || waits(&span.name),
    }
}

/// `#1 /var/www/html/vendor/a/B.php(12): a\B->do()` → `a\B->do`.
fn called(line: &str) -> Option<&str> {
    let line = line.trim().strip_prefix('#')?;
    let call = line.split_once("): ").or_else(|| line.split_once("]: "))?.1;
    let name = call.rsplit_once('(').map_or(call, |(name, _)| name);
    (!name.is_empty()).then_some(name)
}

fn waits(name: &str) -> bool {
    const WAITING: [&str; 12] = [
        "PDO::",
        "PDOStatement::",
        "mysqli",
        "pg_",
        "curl_exec",
        "curl_multi_",
        "Redis::",
        "Memcached::",
        "stream_select",
        "stream_socket_client",
        "fsockopen",
        "usleep",
    ];
    WAITING.iter().any(|start| name.starts_with(start))
}

/// What only passes on the work: every page goes through it, and it says nothing about what takes the time.
fn passes_on(name: &str) -> bool {
    const FRAMEWORKS: [&str; 27] = [
        // What the add-on itself needs to measure.
        "DdevOtelApm\\",
        "__TwigTemplate_",
        "Twig\\",
        "craft\\web\\Application::",
        "craft\\web\\Controller::",
        "craft\\web\\View::",
        "craft\\web\\twig\\",
        "craft\\controllers\\TemplatesController::",
        "craft\\helpers\\Template::attribute",
        "yii\\base\\",
        "yii\\web\\",
        "yii\\di\\",
        "yii\\BaseYii::createObject",
        "Craft::createObject",
        "Illuminate\\Container\\",
        "Illuminate\\Events\\",
        "Illuminate\\Foundation\\",
        "Illuminate\\Pipeline\\",
        "Illuminate\\Routing\\",
        "Illuminate\\Support\\Facades\\",
        "Illuminate\\View\\",
        "Livewire\\Mechanisms\\",
        "Symfony\\Component\\HttpFoundation\\",
        "Symfony\\Component\\HttpKernel\\",
        "Composer\\Autoload\\",
        "WP::",
        "WP_Hook::",
    ];
    // `{closure:Illuminate\\Routing\\Router::get():12}` belongs to what it is written in.
    let name = name.strip_prefix("{closure:").unwrap_or(name);
    matches!(name, "{main}" | "{closure}") || FRAMEWORKS.iter().any(|start| name.starts_with(start))
}

/// Functions of PHP itself, as far as they are used everywhere. They say nothing without who calls them. By their whole
/// name: a site can have its own `include_products` or `is_shop_open`.
fn is_built_in(name: &str) -> bool {
    static NAMES: LazyLock<HashSet<&str>> =
        LazyLock::new(|| include_str!("php_functions.txt").split_whitespace().collect());
    NAMES.contains(name)
}

struct Node {
    function: usize,
    through: Option<usize>,
    count: usize,
    children: Vec<usize>,
}

/// The functions worth a line, with their depth. One that is nearly always part of another stands below it, and what one
/// nearly always leads to is on the same line.
fn tree(samples: &[Sample], names: &Names, all: usize) -> Vec<(Node, usize)> {
    let mut counts: Vec<usize> = vec![0; names.list.len()];
    // Where it stands in the first sample that has it.
    let mut place: Vec<usize> = vec![usize::MAX; names.list.len()];
    for sample in samples {
        for (at, function) in sample.stack.iter().enumerate() {
            counts[*function] += sample.count;
            if place[*function] == usize::MAX {
                place[*function] = at;
            }
        }
    }
    let sampled: usize = samples.iter().map(|sample| sample.count).sum();
    let least = ((all as f64 * limits::LEAST_OF_LOAD) as usize).max(limits::FEWEST_SAMPLES);
    let mut order: Vec<usize> = (0..names.list.len())
        .filter(|function| counts[*function] >= least && !passes_on(&names.list[*function]))
        .collect();
    // The one that calls the other first when they are the same samples.
    order.sort_by_key(|function| {
        (
            std::cmp::Reverse(counts[*function]),
            place[*function],
            &names.list[*function],
        )
    });

    // How many samples of one are part of another: `[above * order.len() + below]`.
    let mut parts: Vec<usize> = vec![0; order.len() * order.len()];
    let mut rank: Vec<Option<usize>> = vec![None; names.list.len()];
    for (at, function) in order.iter().enumerate() {
        rank[*function] = Some(at);
    }
    for sample in samples {
        let ranks: Vec<usize> = sample.stack.iter().filter_map(|function| rank[*function]).collect();
        for (at, above) in ranks.iter().enumerate() {
            for below in &ranks[at + 1..] {
                parts[above * order.len() + below] += sample.count;
            }
        }
    }

    let mut nodes: Vec<Node> = Vec::new();
    let mut tops: Vec<usize> = Vec::new();
    for (below, function) in order.iter().copied().enumerate() {
        let count = counts[function];
        let mut above: Option<usize> = None;
        for (at, node) in nodes.iter().enumerate() {
            let part = rank[node.function].map_or(0, |rank| parts[rank * order.len() + below]);
            let belongs = part as f64 >= count as f64 * limits::MOSTLY;
            if belongs && above.is_none_or(|known| node.count <= nodes[known].count) {
                above = Some(at);
            }
        }
        let new = Node {
            function,
            through: None,
            count,
            children: Vec::new(),
        };
        match above {
            Some(above) if count as f64 >= nodes[above].count as f64 * limits::MOSTLY => {
                nodes[above].through = Some(function);
            }
            Some(above) => {
                nodes.push(new);
                let last = nodes.len() - 1;
                nodes[above].children.push(last);
            }
            None if is_built_in(&names.list[function]) => {}
            None => {
                nodes.push(new);
                tops.push(nodes.len() - 1);
            }
        }
    }

    // One that has all samples is the page itself, and no way in when what it calls says where the time goes.
    let explained = |node: &Node| -> bool {
        let telling = node.children.iter().map(|child| &nodes[*child]);
        let telling = telling.filter(|child| !is_built_in(&names.list[child.function]));
        telling.map(|child| child.count).sum::<usize>() as f64 >= node.count as f64 * limits::EXPLAINED
    };
    let mut rows: Vec<(usize, usize)> = Vec::new();
    let mut open: Vec<(usize, usize)> = tops.into_iter().rev().map(|top| (top, 0)).collect();
    while let Some((at, depth)) = open.pop() {
        let node = &nodes[at];
        let is_page = depth == 0 && node.count as f64 >= sampled as f64 * limits::WHOLE_PAGE;
        let mut below = node.children.clone();
        if is_page && explained(node) {
            below.retain(|child| !is_built_in(&names.list[nodes[*child].function]));
            open.extend(below.into_iter().rev().map(|child| (child, 0)));
        } else {
            rows.push((at, depth));
            open.extend(below.into_iter().rev().map(|child| (child, depth + 1)));
        }
    }
    let mut nodes: Vec<Option<Node>> = nodes.into_iter().map(Some).collect();
    rows.into_iter()
        .filter_map(|(at, depth)| Some((nodes[at].take()?, depth)))
        .collect()
}

/// In which templates the functions run.
struct Templates<'a>(HashMap<usize, HashMap<&'a str, usize>>);

impl<'a> Templates<'a> {
    fn new(samples: &'a [Sample]) -> Self {
        let mut counts: HashMap<usize, HashMap<&str, usize>> = HashMap::new();
        for sample in samples {
            let Some(template) = &sample.template else { continue };
            for function in &sample.stack {
                *counts.entry(*function).or_default().entry(template).or_default() += sample.count;
            }
        }
        Self(counts)
    }

    fn most_of(&self, function: usize) -> Option<String> {
        let counts = self.0.get(&function)?.iter();
        let most = counts.max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)));
        most.map(|(template, _)| (*template).to_owned())
    }
}
