//! The heartbeat: how much starts at every moment of the request, drawn as an ECG.

use std::borrow::Cow;
use std::sync::Arc;

use flatline_core::{Analysis, Finding, Heartbeat, Kind, Layer, ListItem, Place, Range, texts};
use rune::{El, Shape, TextStyle, Tx, col, el, text};

use crate::state::State;
use crate::tabs::{self, Tab};
use crate::theme::*;
use crate::{compare, lanes, names, part, trace};

/// Room under the line for the time, and above it for the causes.
pub(crate) const AXIS: f32 = 24.0;
const HEAD: f32 = 44.0;
const LINE: f32 = 1.7;
/// How many pieces of the line each strip of the area under it has.
const STRIP: usize = 16;

// ---------------------------------------------------------------- from starts to a line

/// Points on each side of a start that it adds to, and in which others count as a repeat of it.
const REACH: f32 = 4.0;
const NEAR: f32 = 26.0;

/// How much starts around every point of the width. What repeats close by counts extra, so that an even loop beats as
/// well. Work that only happens in development is apart.
pub(crate) struct Busy {
    starts: Vec<f32>,
    dev: Vec<f32>,
}

impl Busy {
    pub fn new(beat: &Heartbeat, width: f32) -> Self {
        let points = width as usize;
        let pieces = beat.starts.len().max(1) as f32;
        let spread = |starts: &[u32], reach: f32| {
            let mut sums = vec![0.0_f32; points];
            for (i, starts) in starts.iter().enumerate().filter(|(_, starts)| **starts > 0) {
                let at = (i as f32 + 0.5) / pieces * width;
                let first = (at - reach).ceil().max(0.0) as usize;
                let last = ((at + reach) as usize + 1).min(points);
                for (x, sum) in sums.iter_mut().enumerate().take(last).skip(first) {
                    *sum += *starts as f32 * (1.0 - (x as f32 - at).abs() / reach).max(0.0);
                }
            }
            sums
        };
        let near = spread(&beat.starts, NEAR);
        Self {
            starts: spread(&beat.starts, REACH)
                .iter()
                .zip(near)
                .map(|(starts, near)| starts * (1.0 + 0.4 * (near - 1.4).max(0.0)))
                .collect(),
            dev: spread(&beat.dev_starts, REACH),
        }
    }

    pub fn peak(&self) -> f32 {
        self.starts.iter().copied().fold(2.2, f32::max)
    }
}

/// The height of the line at every point of its width, from the bottom, and the height at rest.
///
/// One start is a small wave and a burst is a spike, on the scale of `peak`, the busiest moment. Work that only happens
/// in development stays a ripple. After a spike the line dips, as on an ECG.
fn pulse(busy: &Busy, peak: f32, calm: bool, height: f32) -> (Vec<f32>, f32) {
    let points = busy.starts.len();
    let rest = (height * 0.13).max(13.0);
    let top = height - rest - 4.0;
    let wave = if calm { 2.0 } else { (height - rest) * 0.1 };
    let line: Vec<f32> = busy
        .starts
        .iter()
        .zip(&busy.dev)
        .map(|(busy, dev)| match *busy {
            busy if busy <= 1.05 => rest + (busy * wave).max(dev.min(1.0) * 2.0),
            _ if calm => rest + 3.0,
            busy => rest + wave + (top - wave) * ((busy - 1.05) / (peak - 1.05)).powf(0.62),
        })
        .collect();
    let mut dipped = line.clone();
    let low = rest + 5.0;
    for x in (1..points).filter(|_| !calm) {
        let spike = line[x.saturating_sub(9)..x].iter().any(|y| *y > rest + top * 0.25);
        if line[x] <= low && line[x - 1] > low && spike {
            for k in (0..5).take_while(|k| x + k < points && line[x + k] <= low) {
                dipped[x + k] = rest - rest * 0.42 * (1.0 - (k as f32 - 1.5).abs() / 4.0);
            }
        }
    }
    (dipped, rest)
}

/// How much of the width a request takes that is still coming in: the rest is for what is still to come.
const PART: f64 = 0.8;

/// What the width of the heartbeat stands for.
pub(crate) fn total_ms(analysis: &Analysis) -> f64 {
    let part = if analysis.request.partial { PART } else { 1.0 };
    analysis.totals.duration_ms / part
}

/// Where the flat line of a project without a signal lies.
const FLAT: f32 = 0.72;

/// Nothing is measured: dots over the whole width.
pub(crate) fn flat(width: f32, height: f32, ink: u32) -> Shape {
    let mut pen = Pen {
        shape: Shape::new(),
        until: width,
    };
    let y = (height * FLAT).round();
    let mut x = 96.0;
    while x < width {
        pen.rect(x, 0.0, 1.0, height, HAIR);
        x += 96.0;
    }
    pen.rect(0.0, y, width, height - y, PANEL);
    pen.rect(0.0, height - 1.0, width, 1.0, HAIR);
    pen.dots([0.0, width], y, ink);
    pen.shape
}

// ---------------------------------------------------------------- drawing

/// From where to where, in points.
pub(crate) type Stretch = [f32; 2];

/// Draws what is left of `until`.
pub(crate) struct Pen {
    pub shape: Shape,
    pub until: f32,
}

impl Pen {
    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, ink: u32) {
        let width = width.min(self.until - x);
        if width > 0.0 {
            self.shape = std::mem::take(&mut self.shape).rect([x, y, width, height], color(ink));
        }
    }

    fn line(&mut self, points: &[[f32; 2]], stretch: Stretch, ink: u32) {
        let points = part_of(points, [stretch[0], stretch[1].min(self.until)]);
        if points.len() > 1 {
            self.shape = std::mem::take(&mut self.shape).stroke(points, LINE, color(ink));
        }
    }

    fn area(&mut self, points: &[[f32; 2]], stretch: Stretch, bottom: f32, ink: u32) {
        let points = part_of(points, [stretch[0], stretch[1].min(self.until)]);
        // Filling a shape takes the square of its number of points, so it is cut into upright strips. Each pixel belongs
        // to one of them, by where its middle is, so the seams can't be seen.
        for at in (0..points.len().saturating_sub(1)).step_by(STRIP) {
            let mut strip = points[at..points.len().min(at + STRIP + 1)].to_vec();
            let (first, last) = (strip[0], strip[strip.len() - 1]);
            if last[0] > first[0] {
                strip.push([last[0], bottom]);
                strip.push([first[0], bottom]);
                self.shape = std::mem::take(&mut self.shape).fill_crisp(strip, color(ink));
            }
        }
    }

    fn dots(&mut self, [from, to]: Stretch, y: f32, ink: u32) {
        let mut x = from + 3.0;
        while x < to.min(self.until) {
            let dot = [x - 1.35, y - 1.35, 2.7, 2.7];
            self.shape = std::mem::take(&mut self.shape).rounded_rect(dot, 1.35, color(ink));
            x += 6.0;
        }
    }

    /// Those of `wait` that are in the stretch.
    fn dashes(&mut self, wait: Stretch, [from, to]: Stretch, y: f32, ink: u32) {
        let mut x = wait[0] + 4.0;
        while x < wait[1] - 2.0 {
            let (start, end) = (x.max(from), (x + 9.0).min(wait[1] - 2.0).min(to));
            self.rect(start, y - LINE / 2.0, end - start, LINE, ink);
            x += 14.0;
        }
    }
}

/// The part of a line from left to right, cut exactly at both ends.
fn part_of(points: &[[f32; 2]], [from, to]: Stretch) -> Vec<[f32; 2]> {
    let mut part = Vec::new();
    for pair in points.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        if b[0] <= from || a[0] >= to {
            continue;
        }
        let at = |x: f32| [x, a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0])];
        if part.is_empty() {
            part.push(at(a[0].max(from)));
        }
        part.push(at(b[0].min(to)));
    }
    part
}

/// Places in the chart for moments of the request.
#[derive(Clone, Copy)]
pub(crate) struct Scale {
    /// At the left edge: 0, unless only a part is shown.
    pub from_ms: f64,
    /// What the width stands for.
    pub total_ms: f64,
    pub width: f32,
}

impl Scale {
    /// The heartbeat, and the trace under it.
    pub fn of(state: &State, analysis: &Analysis, layout: &Layout) -> Self {
        let part = state.part();
        Self {
            from_ms: part.map_or(0.0, |part| part.start_ms),
            total_ms: part.map_or(total_ms(analysis), |part| part.length()),
            width: layout.right,
        }
    }

    pub fn x(&self, ms: f64) -> f32 {
        ((ms - self.from_ms) / self.total_ms) as f32 * self.width
    }

    pub fn ms(&self, x: f32) -> f64 {
        self.from_ms + f64::from(x / self.width) * self.total_ms
    }

    fn part(&self) -> Range {
        Range {
            start_ms: self.from_ms,
            end_ms: self.from_ms + self.total_ms,
        }
    }

    /// What can be seen of these ranges.
    fn within(&self, ranges: &[Range]) -> Vec<Range> {
        let part = self.part();
        let seen = ranges.iter().filter(|range| part.touches(range.start_ms, range.end_ms));
        let cut = seen.map(|range| Range {
            start_ms: range.start_ms.max(part.start_ms),
            end_ms: range.end_ms.min(part.end_ms),
        });
        cut.collect()
    }

    /// Ranges with almost no room between them become one.
    fn joined(&self, ranges: &[Range]) -> Vec<Stretch> {
        let mut out: Vec<Stretch> = Vec::new();
        for range in self.within(ranges) {
            let (from, to) = (self.x(range.start_ms), self.x(range.end_ms));
            match out.last_mut() {
                Some(last) if from - last[1] <= 7.0 => last[1] = last[1].max(to),
                _ => out.push([from, to]),
            }
        }
        out
    }

    /// Between two lines of the grid.
    fn step(&self) -> f64 {
        const STEPS: [f64; 23] = [
            0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0,
            10_000.0, 20_000.0, 50_000.0, 100_000.0, 200_000.0, 500_000.0,
        ];
        let wide = STEPS
            .into_iter()
            .find(|step| (step / self.total_ms) as f32 * self.width >= 76.0);
        wide.unwrap_or(self.total_ms)
    }

    pub fn ticks(self) -> impl Iterator<Item = f64> {
        let (step, end) = (self.step(), self.from_ms + self.total_ms);
        let first = (self.from_ms / step).ceil() as u32;
        (first..)
            .map(move |i| f64::from(i) * step)
            .take_while(move |ms| *ms < end)
    }

    /// The ticks that have a line. At the left edge there is one already.
    pub fn lines(self) -> impl Iterator<Item = f64> {
        self.ticks().filter(move |ms| *ms > self.from_ms)
    }
}

/// The line of one request: solid, with dashes where PHP waits and dots where nothing was measured.
pub(crate) struct Strip {
    line: Vec<[f32; 2]>,
    solid: Vec<Stretch>,
    waits: Vec<Stretch>,
    gaps: Vec<Stretch>,
    base: f32,
    rest: f32,
}

impl Strip {
    /// Stands on `base` and is at most `height` high. `peak`: the busiest moment, if it isn't its own.
    pub fn new(analysis: &Analysis, busy: &Busy, peak: Option<f32>, scale: Scale, base: f32, height: f32) -> Self {
        let beat = &analysis.heartbeat;
        let width = scale.x(analysis.totals.duration_ms).min(scale.width);
        let calm = !analysis.findings.iter().any(|finding| !finding.dev);
        let (line, rest) = pulse(busy, peak.unwrap_or(busy.peak()), calm, height);
        let mut line: Vec<[f32; 2]> = (0..).zip(line).map(|(x, y)| [x as f32, base - y]).collect();
        line.extend(line.last().map(|last| [width, last[1]]));
        let stretches = |ranges: &[Range]| -> Vec<Stretch> {
            let points = ranges
                .iter()
                .map(|range| [scale.x(range.start_ms), scale.x(range.end_ms)]);
            points.collect()
        };
        let gaps = stretches(&beat.gaps);
        let waits: Vec<Stretch> = stretches(&beat.waits)
            .into_iter()
            .filter(|[from, to]| to - from > 14.0)
            .map(|[from, to]| [from + 6.0, to])
            .collect();
        Self {
            line,
            solid: without(width, gaps.iter().chain(&waits).copied().collect()),
            waits,
            gaps,
            base,
            rest,
        }
    }

    pub fn area(&self, pen: &mut Pen, stretch: Stretch, ink: u32) {
        pen.area(&self.line, stretch, self.base, ink);
    }

    pub fn trace(&self, pen: &mut Pen, [from, to]: Stretch, ink: u32) {
        for [start, end] in &self.solid {
            pen.line(&self.line, [start.max(from), end.min(to)], ink);
        }
        let within = |[start, end]: &&Stretch| *start < to && *end > from;
        for gap in self.gaps.iter().filter(within) {
            pen.dots([gap[0].max(from), gap[1].min(to)], self.base - self.rest, ink);
        }
        for wait in self.waits.iter().filter(within) {
            pen.dashes(*wait, [from, to], self.base - self.rest, ink);
        }
    }
}

/// Everything in the chart that isn't text.
struct Picture<'a> {
    analysis: Arc<Analysis>,
    /// Of what is shown.
    beat: Cow<'a, Heartbeat>,
    scale: Scale,
    /// The selected finding, and the one under the pointer.
    ranges: Vec<Range>,
    peek: Vec<Range>,
    brackets: Vec<Stretch>,
    error: Option<f32>,
    reds: Reds,
}

impl Picture<'_> {
    /// `drawn` is the part of the line that is there, from 0 to 1.
    fn draw(&self, height: f32, drawn: f32) -> Shape {
        let scale = self.scale;
        let (width, base) = (scale.width, height - AXIS);
        let mut pen = Pen {
            shape: Shape::new(),
            until: width * drawn,
        };
        for range in &self.ranges {
            let [x, w] = marked(scale, range);
            pen.rect(x, HEAD - 5.0, w, base - HEAD + 5.0, WASH);
        }
        let until = std::mem::replace(&mut pen.until, width);
        for ms in scale.lines() {
            pen.rect(scale.x(ms).round(), HEAD, 1.0, base - HEAD, HAIR);
        }
        pen.rect(0.0, base, width, 1.0, HAIR);
        pen.until = until;

        let end = scale.x(self.analysis.totals.duration_ms).min(width);
        let strip = Strip::new(
            &self.analysis,
            &Busy::new(&self.beat, end),
            None,
            scale,
            base,
            base - HEAD,
        );
        let (partial, reds) = (self.analysis.request.partial, self.reds);
        let (ink, dim) = if partial && reds == Reds::LIVE {
            (SECOND, SECOND_DIM)
        } else {
            (reds.ink, reds.dim)
        };
        let whole = [0.0, end];
        strip.area(&mut pen, whole, PANEL);
        strip.trace(&mut pen, whole, if self.ranges.is_empty() { ink } else { dim });
        for range in &self.ranges {
            let [x, w] = marked(scale, range);
            strip.area(&mut pen, [x, x + w], UNDER);
            strip.trace(&mut pen, [x, x + w], ink);
        }
        if partial {
            pen.dots([end, width], base - strip.rest, PAST);
        }

        for [from, to] in &self.brackets {
            let (x, w) = (from.round(), ((to - from).round() - 2.0).max(6.0));
            pen.rect(x, HEAD - 6.0, w, 1.0, SECOND);
            pen.rect(x, HEAD - 6.0, 1.0, 5.0, SECOND);
            pen.rect(x + w - 1.0, HEAD - 6.0, 1.0, 5.0, SECOND);
        }
        let long = |ranges: &[Range]| ranges.iter().map(|range| range.end_ms - range.start_ms).sum::<f64>();
        let mut marks = [(&self.ranges, reds.ink), (&self.peek, SECOND)];
        // The longest first, so that what is inside it stays in sight.
        marks.sort_by(|a, b| long(b.0).total_cmp(&long(a.0)));
        for (ranges, ink) in marks {
            for [from, to] in scale.joined(ranges) {
                pen.rect(from - 1.0, HEAD - 6.0, (to - from - 1.0).max(4.0), 2.0, ink);
            }
        }
        if let Some(x) = self.error {
            pen.rect(x, HEAD - 6.0, 2.0, base - HEAD + 6.0, reds.ink);
        }
        if drawn < 1.0 {
            let x = pen.until;
            pen.until = width;
            pen.rect(x, HEAD - 6.0, 1.0, base - HEAD + 6.0, ACCENT);
        }
        pen.shape
    }
}

/// The left edge and width of a selected range, wide enough to see.
fn marked(scale: Scale, range: &Range) -> [f32; 2] {
    let (from, to) = (scale.x(range.start_ms), scale.x(range.end_ms));
    [from - 1.5, (to - from + 3.0).max(5.0)]
}

/// What is left of the width without these stretches.
fn without(width: f32, mut holes: Vec<Stretch>) -> Vec<Stretch> {
    holes.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut left = Vec::new();
    let mut at = 0.0_f32;
    for [from, to] in holes {
        if from > at {
            left.push([at, from]);
        }
        at = at.max(to);
    }
    left.push([at, width]);
    // Between two gaps a sliver would be a dot in the air.
    left.retain(|[from, to]| to - from > 3.0);
    left
}

// ---------------------------------------------------------------- the causes above the line

struct Cause {
    selected: bool,
    cost_ms: f64,
    value: String,
    name: String,
    places: Vec<Stretch>,
    /// Where its text stands and how wide it is. Without room only the bracket is left.
    text: Option<[f32; 2]>,
}

impl Cause {
    fn from(&self) -> f32 {
        self.places[0][0]
    }

    fn to(&self) -> f32 {
        self.places[self.places.len() - 1][1]
    }
}

/// At most this many causes, from this share of the request on, that happen in at most this many places.
const CAUSES: usize = 5;
const CAUSE_SHARE: f64 = 0.05;
const CAUSE_PLACES: usize = 3;

const LABEL: TextStyle = figures(12.5, 15.0, 400.0);
pub(crate) const LABEL_ON: TextStyle = figures(12.5, 15.0, 500.0);
const LABEL_COST: TextStyle = figures(12.5, 15.0, 700.0);

pub(crate) fn width_of(words: &str, style: TextStyle) -> f32 {
    rune::text::measure(words, &[], style, None).0
}

/// The few causes that cost most, and always the selected finding, or the selected row of the trace.
fn causes(
    analysis: &Analysis,
    selected: Option<&Finding>,
    row: Option<(String, &[Range])>,
    scale: Scale,
    taken: Option<Stretch>,
) -> Vec<Cause> {
    let mut all = Vec::new();
    all.extend(row.map(|(name, ranges)| Cause {
        selected: true,
        cost_ms: 0.0,
        value: String::new(),
        name,
        places: scale.joined(ranges),
        text: None,
    }));
    all.retain(|cause| !cause.places.is_empty());
    let mut groups = Vec::new();
    for finding in &analysis.findings {
        let on = selected.is_some_and(|selected| selected.id == finding.id);
        let index = analysis.findings.iter().position(|other| std::ptr::eq(other, finding));
        let group = analysis
            .groups
            .iter()
            .find(|group| index.is_some_and(|index| group.findings.contains(&index)));
        if finding.kind == Kind::Error || (finding.dev && !on) {
            continue;
        }
        let (cost_ms, share, ranges, on) = match group {
            Some(group) if groups.contains(&&group.template) => continue,
            Some(group) => {
                groups.push(&group.template);
                let on = selected.is_some_and(|selected| {
                    let mut members = group.findings.iter().map(|i| &analysis.findings[*i].id);
                    members.any(|id| *id == selected.id)
                });
                (group.cost_ms, group.share, &group.ranges, on)
            }
            None => (finding.cost_ms, finding.share, &finding.ranges, on),
        };
        // Of what is shown.
        let share = share * (analysis.totals.duration_ms / scale.total_ms).max(1.0);
        let places = scale.joined(ranges);
        if places.is_empty() || (!on && (share < CAUSE_SHARE || places.len() > CAUSE_PLACES)) {
            continue;
        }
        let (value, name) = match group {
            Some(group) => (texts::time(cost_ms), names::shorter(&group.template).to_owned()),
            None => label_of(analysis, finding),
        };
        all.push(Cause {
            selected: on,
            cost_ms,
            value,
            name,
            places,
            text: None,
        });
    }
    all.sort_by(|a, b| b.selected.cmp(&a.selected).then(b.cost_ms.total_cmp(&a.cost_ms)));
    all.truncate(CAUSES);
    place(all, scale.width, taken)
}

/// Its cost and what to call it.
fn label_of(analysis: &Analysis, finding: &Finding) -> (String, String) {
    let cost = texts::cost(finding);
    let name = match (finding.kind, &finding.place) {
        (Kind::SlowTemplate, Place::Template { name, .. }) => {
            // Much of the stretch can be the work of others.
            let stretch = analysis.tree.time(&finding.spans);
            if stretch > finding.cost_ms * 1.5 {
                let name = format!("{}, in {}", names::shorter(name), texts::time(stretch));
                return (format!("{cost} of its own"), name);
            }
            names::shorter(name)
        }
        (Kind::TemplateRenderedOften | Kind::ManyFileLookups, Place::Template { name, .. }) => names::shorter(name),
        (Kind::SlowHttpCall | Kind::FailedHttpCall, _) if !finding.dev => &finding.subject,
        (Kind::UnexplainedPhpTime, _) => "not measured",
        (kind, _) => kind.label(),
    };
    (cost, name.to_owned())
}

/// Finds room for the texts. The selected one goes first, then by cost.
fn place(all: Vec<Cause>, width: f32, taken: Option<Stretch>) -> Vec<Cause> {
    let starts: Vec<f32> = all.iter().map(Cause::from).collect();
    let mut taken: Vec<Stretch> = taken.into_iter().collect();
    let mut placed: Vec<Cause> = Vec::new();
    for (i, mut cause) in all.into_iter().enumerate() {
        let (from, to) = (cause.from(), cause.to());
        let covered = placed
            .iter()
            .any(|other| from < other.to() - 2.0 && to > other.from() + 2.0);
        if covered && !cause.selected {
            continue;
        }
        let value = width_of(&cause.value, LABEL_COST) + 3.0;
        let full = value.max(width_of(&cause.name, LABEL_ON)) + 4.0;
        let next_text = taken
            .iter()
            .filter(|text| text[0] >= from - 1.0)
            .map(|text| text[0] - 8.0);
        let next_cause = starts
            .iter()
            .enumerate()
            .filter(|(j, start)| !cause.selected && *j != i && **start > from + 4.0)
            .map(|(_, start)| start - 5.0);
        let right = next_text.chain(next_cause).fold(width - 4.0, f32::min);
        let mut x = from.max(6.0);
        if !cause.selected && right - x < full * 0.75 {
            cause.name.clear();
        }
        if cause.selected && right - x < full {
            let wanted = x.min(right - full);
            let before = taken.iter().map(|text| text[1] + 8.0).filter(|end| *end <= x);
            x = before.fold(wanted, f32::max).max(6.0);
        }
        let room = right - x;
        let needed = if cause.name.is_empty() { value + 4.0 } else { full };
        let hit = taken.iter().any(|text| x < text[1] && x + full.min(room) > text[0]);
        if room >= value.max(34.0) && !hit {
            let width = needed.min(room);
            taken.push([x, x + width]);
            cause.text = Some([x, width]);
        }
        placed.push(cause);
    }
    placed
}

// ---------------------------------------------------------------- the pointer

/// The findings at this moment, in the order of the list.
pub(crate) fn findings_at(analysis: &Analysis, ms: f64, slack: f64) -> Vec<&Finding> {
    let covers = |finding: &Finding| {
        let mut ranges = finding.ranges.iter();
        ranges.any(|range| ms >= range.start_ms - slack && ms <= range.end_ms + slack)
    };
    let findings = analysis.list().into_iter().filter_map(|item| match item {
        ListItem::Finding(finding) if covers(finding) => Some(finding),
        _ => None,
    });
    findings.collect()
}

/// What ran at this moment: the innermost work, and the template it is in.
pub(crate) fn running(analysis: &Analysis, ms: f64) -> (Option<&str>, Option<&str>) {
    let tree = &analysis.tree;
    let running = tree.running(ms);
    let mut works = running
        .iter()
        .rev()
        .map(|span| tree.spans[*span as usize].work as usize);
    let inner = works.next();
    let template = works.find(|work| is_template(analysis, *work));
    let work = |i: usize| &tree.works[i];
    (
        inner.map(|i| match work(i).layer {
            Layer::Templates => names::short(&work(i).detail),
            _ => work(i).label.as_str(),
        }),
        template.map(|i| work(i).detail.as_str()),
    )
}

fn is_template(analysis: &Analysis, work: usize) -> bool {
    analysis.tree.works[work].layer == Layer::Templates
}

/// Three points around the pointer count too.
fn slack(scale: Scale) -> f64 {
    scale.total_ms / f64::from(scale.width) * 3.0
}

/// The line under the pointer and what happened there, over everything else in the window.
pub fn pointer(state: &State, layout: &Layout) -> Option<[El; 2]> {
    let [x, y] = state.pointer.filter(|_| state.follow.drawn() == 1.0)?;
    let analysis = state.analysis()?;
    let in_chart = layout.band - 1.0 - AXIS;
    if let Some(pinned) = compare::beside(state) {
        return Some(tip(lanes::tell(analysis, pinned, x, layout), [x, y], in_chart, layout));
    }
    let scale = Scale::of(state, analysis, layout);
    let ms = scale.ms(x);
    // Through the rows of the trace, which say themselves what ran.
    let height = if state.tab == Tab::Trace {
        layout.height - layout.top - trace::inspector_height(state, layout)
    } else {
        in_chart
    };
    if y >= layout.band {
        return Some([hair(x, height, layout), el()]);
    }
    if let Some(dragged) = state.part.drag {
        let end = analysis.totals.duration_ms;
        let [from, to] = dragged.map(|x| scale.ms(x).clamp(0.0, end));
        let (from, to) = (from.min(to), from.max(to));
        let lines = vec![(part::name(from, to), TIP_TIME, INK), plain(texts::time(to - from))];
        let [_, tip] = tip(lines, [x, y], in_chart, layout);
        return Some([el(), tip]);
    }
    let mut lines = vec![(part::moment(ms, scale.total_ms), TIP_TIME, INK)];
    let unmeasured = analysis.heartbeat.gaps.iter();
    let (inner, template) = running(analysis, ms);
    if ms > analysis.totals.duration_ms {
        let coming_in = names::is_coming_in(analysis, state.window.now_ms.get());
        let words = if coming_in { "not in yet" } else { "not received" };
        lines.push(plain(words.to_owned()));
    } else if unmeasured.into_iter().any(|gap| gap.start_ms <= ms && ms <= gap.end_ms) {
        lines.push(plain("nothing measured".to_owned()));
    } else if let Some(inner) = inner {
        lines.push((inner.to_owned(), TIP_WORK, INK));
    } else {
        lines.push(plain("PHP, outside templates".to_owned()));
    }
    lines.extend(template.map(|name| (format!("in {name}"), TIP_WORK, SOFT_ON)));
    for finding in findings_at(analysis, ms, slack(scale)).into_iter().take(3) {
        lines.push(plain(match finding.kind {
            Kind::Error => finding.kind.label().to_owned(),
            kind => format!("{}, {}", kind.label(), texts::cost(finding)),
        }));
    }

    Some(tip(lines, [x, y], height, layout))
}

/// A line of the tooltip, with how it looks.
pub(crate) type TipLine = (String, TextStyle, u32);
pub(crate) const TIP_TIME: TextStyle = figures(13.5, 17.0, 700.0);
pub(crate) const TIP_WORK: TextStyle = mono(11.5, 17.0, 400.0);

pub(crate) fn plain(words: String) -> TipLine {
    (words, ui(13.5, 17.0, 400.0), INK)
}

/// The line under the pointer.
fn hair(x: f32, height: f32, layout: &Layout) -> El {
    el().key("beat-hair")
        .absolute(layout.side + layout.left + x, layout.top)
        .size(1.0, height)
        .fill(color(SECOND).alpha(0.75))
}

fn tip(lines: Vec<TipLine>, [x, y]: [f32; 2], height_of_hair: f32, layout: &Layout) -> [El; 2] {
    let left = layout.side + layout.left;
    let widest = lines.iter().map(|(words, style, _)| width_of(words, *style));
    let width = (widest.fold(0.0, f32::max).ceil() + 20.0).min(380.0);
    let height = lines.len() as f32 * 17.0 + 14.0;
    let beside = left + x + 16.0;
    let tip_x = if beside + width > layout.width - 6.0 {
        left + x - 16.0 - width
    } else {
        beside
    };
    let tip_y = (layout.top + y - 10.0).clamp(6.0, layout.height - height - 6.0);
    let lines = lines
        .into_iter()
        .map(|(words, style, ink)| text(words).font(style).color(color(ink)).truncate());
    let tip = col()
        .key("beat-tip")
        .absolute(tip_x, tip_y)
        .size(width, height)
        .px(10.0)
        .py(7.0)
        .radius(7.0)
        .fill(color(TIP))
        .border(1.0, color(EDGE))
        .children(lines);
    [hair(x, height_of_hair, layout), tip]
}

// ---------------------------------------------------------------- the chart

/// `0`, `0.2 ms`, `250 ms`, `1.25 s`.
fn tick(ms: f64) -> String {
    let rounded = |value: f64| (value * 10_000.0).round() / 10_000.0;
    match ms {
        0.0 => "0".to_owned(),
        ms if ms >= 999.5 => format!("{} s", rounded(ms / 1000.0)),
        ms => format!("{} ms", rounded(ms)),
    }
}

const WHAT_IT_IS: &str = "The higher the line, the more queries, templates and calls start around that moment. \
Dashes: PHP waits for one query or call. Dots: nothing was measured. \
Drag to see only a part, and double-click to see all of it again.";

/// Text in the chart.
pub(crate) fn small(words: &str, ink: u32) -> El {
    text(words.to_owned())
        .font(figures(12.5, 16.0, 400.0))
        .color(color(ink))
}

/// The figures under the line.
pub(crate) fn axis(scale: Scale, layout: &Layout) -> impl Iterator<Item = El> {
    scale.ticks().filter_map(move |ms| {
        let words = tick(ms);
        let x = scale.x(ms).round() + 6.0;
        let fits = x + width_of(&words, LABEL_ON) < scale.width;
        fits.then(|| small(&words, SOFT).absolute(x, layout.band - 21.0).a11y_hidden())
    })
}

/// Remembers where the pointer is on the chart.
fn track(chart: El, layout: &Layout) -> El {
    let band = layout.band;
    chart
        .key("beat")
        .role("image")
        .on_pointer_move_local(|state: &mut State, at, tx: &mut Tx| {
            state.pointer = Some([at.x, at.y]);
            tx.instant();
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            if !inside {
                // Unless it went straight to the trace below, on the same axis.
                state.pointer = state.pointer.filter(|[_, y]| *y >= band);
                tx.instant();
            }
        })
}

pub fn view(state: &State, analysis: &Arc<Analysis>, layout: &Layout) -> El {
    let drawn = state.follow.drawn();
    if let Some(pinned) = compare::beside(state) {
        return track(lanes::view(analysis, pinned, drawn, state.reds(), layout), layout);
    }
    let (width, height) = (layout.right, layout.band - 1.0);
    let scale = Scale::of(state, analysis, layout);
    let selected = tabs::finding(state).filter(|finding| part::is_in(finding, state.part().as_ref()));
    let mut errors = analysis
        .findings
        .iter()
        .filter(|finding| finding.kind == Kind::Error)
        .filter_map(|finding| Some(finding.ranges.first()?.end_ms));
    let error = errors.find(|ms| scale.part().touches(*ms, *ms)).map(|ms| scale.x(ms));
    let tile = error.map(|x| (x - 21.0).clamp(4.0, width - 46.0));
    let marked = tabs::marked(state, analysis);
    let row = (state.tab == Tab::Trace).then(|| trace::label(state)).flatten();
    let row = row.map(|name| (name, marked.as_slice()));
    let causes = causes(analysis, selected, row, scale, tile.map(|x| [x - 6.0, x + 48.0]));
    let peek = state.peek.as_ref().filter(|id| selected.is_none_or(|on| on.id != **id));
    let peek = peek.and_then(|id| analysis.findings.iter().find(|finding| finding.id == *id));
    let picture = Picture {
        analysis: analysis.clone(),
        beat: match state.part() {
            Some(part) => Cow::Owned(analysis.heartbeat_in(part)),
            None => Cow::Borrowed(&analysis.heartbeat),
        },
        scale,
        ranges: scale.within(&marked),
        peek: match peek {
            Some(finding) => scale.within(&finding.ranges),
            None if state.tab == Tab::Trace => scale.within(&trace::peek(state, analysis)),
            None => Vec::new(),
        },
        brackets: causes
            .iter()
            .filter(|cause| !cause.selected)
            .flat_map(|cause| cause.places.clone())
            .collect(),
        error: error.map(|x| (x - 1.0).min(width - 3.0)),
        reds: state.reds(),
    };

    let mut chart = track(el(), layout)
        .label("Heartbeat")
        .size(width, height)
        .shape(picture.draw(height, drawn))
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if state.is_second_click() {
                return tx.instant();
            }
            if let Some([x, _]) = state.pointer {
                if state.tab == Tab::Trace {
                    trace::select_at(state, scale.ms(x));
                    return tx.instant();
                }
                state.select_finding_at(scale.ms(x), slack(scale));
                if let Some(id) = state.finding().map(|finding| finding.id.clone()) {
                    tx.scroll_into_view_in("findings", id);
                }
            }
            tx.instant();
        });
    if analysis.too_large.is_none() {
        chart = part::draggable(chart, scale);
    }
    chart = chart.children(axis(scale, layout));
    if drawn < 1.0 {
        return chart;
    }

    let first = causes.iter().filter_map(|cause| cause.text).map(|text| text[0]);
    if first.chain(tile).all(|x| x >= 74.0) {
        chart = chart.child(small("Heartbeat", SOFT).absolute(8.0, 6.0).help(WHAT_IT_IS));
    }
    if let Some(x) = tile {
        chart = chart.child(
            crate::controls::tile_in(state.reds(), "Error", ui(11.0, 16.0, 700.0), 6.0).absolute(x.round(), 5.0),
        );
    }
    for cause in &causes {
        let Some([x, width]) = cause.text else { continue };
        let (ink, style) = if cause.selected {
            (INK, LABEL_ON)
        } else {
            (SECOND, LABEL)
        };
        let line = |words: &str, style| text(words).font(style).color(color(ink)).w_full().truncate();
        let label = col()
            .absolute(x.round(), 4.0)
            .w(width.ceil())
            .children((!cause.value.is_empty()).then(|| line(&cause.value, LABEL_COST)))
            .child(line(&cause.name, style));
        chart = chart.child(label);
    }
    let rest = ((height - AXIS - HEAD) * 0.13).max(13.0);
    let end = scale.x(analysis.totals.duration_ms);
    if analysis.request.partial && width - end > 110.0 {
        let words = if names::is_coming_in(analysis, state.window.now_ms.get()) {
            "waiting for more"
        } else {
            "nothing more"
        };
        let words = small(words, SOFT);
        chart = chart.child(words.absolute((end + 8.0).round(), layout.band - AXIS - 58.0));
    }
    for wait in &analysis.heartbeat.waits {
        let from = (scale.x(wait.start_ms) + 6.0).max(0.0);
        let to = scale.x(wait.end_ms).min(width);
        if to - from > 62.0 {
            let words = text("waiting").font(figures(12.0, 16.0, 400.0)).color(color(SECOND));
            let x = (from + (to - from) / 2.0 - 21.0).round();
            chart = chart.child(words.absolute(x, layout.band - AXIS - rest - 21.0));
        }
    }
    chart.children(part::dragged(state, height - AXIS))
}
