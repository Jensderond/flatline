//! Two requests of the same page under each other: their heartbeats on one scale, with the time won or lost between
//! the two ends.

use std::sync::Arc;

use flatline_core::{Analysis, texts};
use rune::{El, Shape, el, row, text};

use crate::beat::{
    self, AXIS, Busy, LABEL_ON, Pen, Scale, Strip, TIP_TIME, TIP_WORK, TipLine, axis, plain, small, width_of,
};
use crate::compare;
use crate::theme::*;

/// Room above each line, and between the two.
const HEAD: f32 = 14.0;
const BETWEEN: f32 = 4.0;

/// One scale for both, as wide as the longest.
fn scale(now: &Analysis, pinned: &Analysis, layout: &Layout) -> Scale {
    Scale {
        from_ms: 0.0,
        total_ms: now.totals.duration_ms.max(pinned.totals.duration_ms),
        width: layout.right,
    }
}

/// Where the first line stands. The second one stands on the axis.
fn middle(layout: &Layout) -> f32 {
    (layout.band - 1.0 - AXIS - BETWEEN) / 2.0
}

/// Where the line of the shortest request stands: after its end there is room.
fn shortest(now: &Analysis, pinned: &Analysis, layout: &Layout) -> f32 {
    if now.totals.duration_ms <= pinned.totals.duration_ms {
        middle(layout)
    } else {
        layout.band - 1.0 - AXIS
    }
}

/// The left and the right end of the time that was won or lost.
fn between(now: &Analysis, pinned: &Analysis, scale: Scale) -> [f32; 2] {
    let (a, b) = (scale.x(now.totals.duration_ms), scale.x(pinned.totals.duration_ms));
    [a.min(b), a.max(b)]
}

/// `won`: show the time between the two ends.
fn draw(now: &Analysis, pinned: &Analysis, won: bool, drawn: f32, reds: Reds, scale: Scale, layout: &Layout) -> Shape {
    let (width, base, middle) = (scale.width, layout.band - 1.0 - AXIS, middle(layout));
    let mut pen = Pen {
        shape: Shape::new(),
        until: width,
    };
    for ms in scale.lines() {
        pen.rect(scale.x(ms).round(), 0.0, 1.0, base, HAIR);
    }
    pen.rect(0.0, base, width, 1.0, HAIR);

    pen.until = width * drawn;
    let busy = |analysis: &Analysis| Busy::new(&analysis.heartbeat, scale.x(analysis.totals.duration_ms));
    let (busy_now, busy_pinned) = (busy(now), busy(pinned));
    let peak = Some(busy_now.peak().max(busy_pinned.peak()));
    let lines = [
        (now, busy_now, middle, WASH, reds.ink),
        (pinned, busy_pinned, base, PANEL, PAST),
    ];
    for (analysis, busy, base, fill, ink) in lines {
        let strip = Strip::new(analysis, &busy, peak, scale, base, middle - HEAD);
        strip.area(&mut pen, [0.0, width], fill);
        strip.trace(&mut pen, [0.0, width], ink);
    }
    pen.rect(0.0, middle.round(), width, 1.0, HAIR);

    let [from, to] = between(now, pinned, scale);
    if won && to - from > 12.0 {
        let y = shortest(now, pinned, layout) - 13.0;
        pen.rect(from + 4.0, y, to - from - 5.0, 1.0, SECOND);
        pen.rect(from + 4.0, y - 4.0, 1.0, 9.0, SECOND);
        pen.rect(to - 2.0, y - 4.0, 1.0, 9.0, SECOND);
    }
    if drawn < 1.0 {
        let x = pen.until;
        pen.until = width;
        pen.rect(x, 0.0, 1.0, base, ACCENT);
    }
    pen.shape
}

pub(crate) fn view(now: &Arc<Analysis>, pinned: &Arc<Analysis>, drawn: f32, reds: Reds, layout: &Layout) -> El {
    let scale = scale(now, pinned, layout);
    let comparison = flatline_core::compare(pinned, now);
    let chart = el()
        .label("Heartbeats of this request and the pinned one")
        .size(layout.right, layout.band - 1.0)
        .shape(draw(now, pinned, !comparison.other_outcome, drawn, reds, scale, layout))
        .children(axis(scale, layout));
    if drawn < 1.0 {
        return chart;
    }
    let name = |words: &str, y: f32| small(words, SOFT).font(figures(12.5, 16.0, 700.0)).absolute(8.0, y);
    let middle = middle(layout);
    let headline = comparison.headline;
    let [from, to] = between(now, pinned, scale);
    let width = width_of(&headline, LABEL_ON);
    let won = (!comparison.other_outcome && to - from > width + 16.0).then(|| {
        row()
            .key("won")
            .absolute(
                (from + (to - from) / 2.0 - width / 2.0).round(),
                shortest(now, pinned, layout) - 34.0,
            )
            .px(5.0)
            .radius(3.0)
            .fill(color(GROUND))
            .child(text(headline).font(figures(12.5, 16.0, 500.0)).color(color(INK)))
    });
    chart
        .child(name(compare::later(now, pinned), 4.0))
        .child(small("Pinned", SOFT).absolute(8.0, middle.round() + 6.0))
        .children(won)
}

/// What happened in both at the place of the pointer.
pub(crate) fn tell(now: &Analysis, pinned: &Analysis, x: f32, layout: &Layout) -> Vec<TipLine> {
    let scale = scale(now, pinned, layout);
    let ms = f64::from(x / scale.width) * scale.total_ms;
    let line = |analysis: &Analysis, name: &str| {
        if ms > analysis.totals.duration_ms {
            let (words, style, _) = plain(format!("{name}: finished"));
            return (words, style, SOFT_ON);
        }
        let mut gaps = analysis.heartbeat.gaps.iter();
        match beat::running(analysis, ms).0 {
            _ if gaps.any(|gap| gap.start_ms <= ms && ms <= gap.end_ms) => plain(format!("{name}: nothing measured")),
            Some(work) => (format!("{name}: {work}"), TIP_WORK, INK),
            None => plain(format!("{name}: PHP, outside templates")),
        }
    };
    vec![
        (texts::time(ms), TIP_TIME, INK),
        line(now, compare::later(now, pinned)),
        line(pinned, "Pinned"),
    ]
}
