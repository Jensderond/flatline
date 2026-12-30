//! One finding: why it matters, the usual fix and the evidence.

use std::borrow::Cow;
use std::sync::LazyLock;

use flatline_core::{
    Analysis, Evidence, FileEvidence, Finding, Kind, NOT_RECORDED, Place, Queries, TemplateEvidence, limits, shorten,
    texts,
};
use regex::{Captures, Regex};
use rune::{El, ScrollSpec, Span, Tx, col, el, rich, row, spacer, text};

use crate::controls::{Choice, Look, button, choices, tile_in};
use crate::copy;
use crate::findings::in_group;
use crate::sql;
use crate::state::{State, detail_key};
use crate::theme::*;
use crate::trace;

pub fn view(state: &State, analysis: &Analysis, finding: &Finding, layout: &Layout) -> El {
    let conclusion = conclusion(analysis, finding, layout, state.reds());
    // From here on the evidence stands beside the conclusion.
    let wide = layout.right >= 900.0;
    let (x, top, bottom) = layout.pick((20.0, 14.0, 20.0), (24.0, 18.0, 24.0));
    let body = if wide {
        row()
            .gap(40.0)
            .child(conclusion.w(420.0))
            .child(evidence(state, finding).grow(1.0).min_w(0.0))
    } else {
        let above = layout.pick(16.0, 20.0);
        col().child(conclusion).child(evidence(state, finding).mt(above))
    };
    let (scrolled, height) = (state.window.scrolled.clone(), state.window.heights[1].clone());
    // Another finding starts at its top; the same one stays where it was.
    col()
        .key(detail_key(&finding.id))
        .role("region")
        .label("The selected finding")
        .w(layout.right)
        .h_full()
        .scroll(ScrollSpec::default())
        .on_scroll_offset(move |place| {
            scrolled.set([place.offset[1], place.max[1]]);
            height.set(place.viewport[1]);
        })
        .child(body.px(x).pt(top).pb(bottom))
}

// ---------------------------------------------------------------- text with parts in another style

#[derive(Default)]
struct Words {
    text: String,
    spans: Vec<Span>,
}

impl Words {
    fn plain(mut self, words: &str) -> Self {
        self.text.push_str(&kept_together(words));
        self
    }

    fn styled(mut self, words: &str, style: impl FnOnce(Span) -> Span) -> Self {
        let start = self.text.len();
        self.text.push_str(&kept_together(words));
        self.spans.push(style(Span::new(start, self.text.len())));
        self
    }

    fn strong(self, words: &str) -> Self {
        self.styled(words, |span| span.weight(700.0).color(color(INK)))
    }

    fn show(self) -> El {
        rich(self.text, self.spans).selectable(true)
    }
}

/// A line never ends between a figure and its unit, or inside a Twig tag.
fn kept_together(words: &str) -> Cow<'_, str> {
    static TOGETHER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\d (?:ms|s)\b|\{% \w+ %\}").expect("a valid pattern"));
    TOGETHER.replace_all(words, |found: &Captures| found[0].replace(' ', "\u{a0}"))
}

/// Names of files, functions and commands, which are shown as code.
static CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x) [\w./@-]+\.(?:twig|php)(?::\d+)? | \.?with\(\[…\]\) | \b\w+\(\) | \{%\ \w+\ %\} | ddev\ apm\ [\w\ ]+$ | \bwithTransforms\b",
    )
    .expect("the pattern is right")
});

/// `template`: a name that can be in there too. Those of Blade look like any other word with a dot in it.
fn with_code(words: &str, template: Option<&str>) -> Words {
    let mut out = Words::default();
    let mut at = 0;
    loop {
        let known = CODE.find_at(words, at).map(|code| code.range());
        let name = template.filter(|name| !name.is_empty());
        let name = name.and_then(|name| Some((at + words[at..].find(name)?, name.len())));
        let name = name.map(|(start, long)| start..start + long);
        let Some(code) = known.into_iter().chain(name).min_by_key(|code| code.start) else {
            return out.plain(&words[at..]);
        };
        out = out
            .plain(&words[at..code.start])
            .styled(&words[code.clone()], |span| span.mono().size(12.5));
        at = code.end;
    }
}

// ---------------------------------------------------------------- the conclusion

fn conclusion(analysis: &Analysis, finding: &Finding, layout: &Layout, reds: Reds) -> El {
    let error = finding.kind == Kind::Error;
    let cost = (!error).then(|| {
        let words = texts::cost(finding);
        if finding.alarm {
            tile_in(reds, &words, ui(14.0, 22.0, 700.0), 8.0)
        } else {
            text(words).font(figures(16.0, 18.0, 600.0)).color(color(INK))
        }
    });
    let dev = finding
        .dev
        .then(|| text("only in development").font(BODY).color(color(SOFT)));
    let title = row()
        .gap(10.0)
        .items_center()
        .child(
            text(finding.kind.label())
                .role("heading")
                .font(HEADING)
                .color(color(INK))
                .selectable(true),
        )
        .children(cost)
        .children(dev);
    let look = |words: Words| words.show().font(BODY).color(color(SOFT)).wrap_anywhere();
    col()
        .child(title)
        .child(look(about(finding)).mt(3.0))
        .children((!error && finding.kind != Kind::LargePage).then(|| facts(analysis, finding).mt(1.0)))
        .child(advice(finding).mt(layout.pick(10.0, 14.0)))
        .child(
            row()
                .mt(layout.pick(12.0, 16.0))
                .gap(8.0)
                .child(copy::main_button())
                .child(trace::show_button()),
        )
}

/// What it is about, and where.
fn about(finding: &Finding) -> Words {
    let code = |words: Words, name: &str| words.styled(name, |span| span.mono().size(12.0).color(color(SECOND)));
    // The message of an error is in the evidence.
    let subject = if finding.kind == Kind::Error {
        ""
    } else {
        finding.subject.as_str()
    };
    let words = Words::default();
    match &finding.place {
        Place::Code { location } => code(words, location),
        Place::Template { name, others, mostly } => {
            let words = match (subject, mostly) {
                ("", false) => words,
                ("", true) => words.plain("mostly in "),
                (subject, false) => words.plain(&format!("{subject} in ")),
                (subject, true) => words.plain(&format!("{subject} mostly in ")),
            };
            let words = code(words, name);
            match others {
                0 => words,
                others => words.plain(&format!(" and {others} more")),
            }
        }
        place if subject.is_empty() => words.plain(&place.to_string()),
        Place::Unknown => words.plain(subject),
        place => words.plain(&format!("{subject}, {place}")),
    }
}

fn facts(analysis: &Analysis, finding: &Finding) -> El {
    let fact = |value: String, what: &str| {
        let words = Words::default().strong(&value).plain(what);
        words.show().font(figures(14.0, 18.0, 400.0)).color(color(SOFT))
    };
    let mut facts = vec![fact(texts::percent(finding.share), " of the request")];
    if finding.count > 1 && !matches!(finding.evidence, Evidence::Files(_)) {
        let each = finding.cost_ms / finding.count as f64;
        facts.push(fact(texts::count(finding.count), " times"));
        facts.push(fact(texts::time(each), " each"));
    }
    // In the list it stands with the figures of its template only.
    if finding.count_in_place < finding.count && in_group(analysis, finding) {
        let here = format!(" in this template, {}", texts::time(finding.cost_in_place_ms));
        facts.push(fact(texts::count(finding.count_in_place), &here));
    }
    // In the widest layout this column is narrower than all four.
    row().flex_wrap().children(facts.into_iter().map(|fact| fact.mr(14.0)))
}

fn advice(finding: &Finding) -> El {
    let label = |words: &str| text(words).font(ui(14.0, 18.0, 600.0)).color(color(SOFT));
    let say = |words: Words| {
        words
            .show()
            .font(ui(15.0, 20.0, 400.0))
            .color(color(INK))
            .wrap_anywhere()
    };
    let template = match &finding.place {
        Place::Template { name, .. } => Some(name.as_str()),
        _ => None,
    };
    let mut why = with_code(&finding.why, template);
    if !finding.gain.is_empty() {
        why = why.plain(" ").strong(&finding.gain);
    }
    let fix = match finding.fixes.as_slice() {
        [one] => say(with_code(one, template)),
        steps => col().gap(3.0).children(steps.iter().map(|step| {
            let dash = el().absolute(1.0, 8.0).size(5.0, 1.5).fill(color(SOFT));
            el().pl(14.0)
                .child(dash)
                .child(say(with_code(step, template)).grow(1.0).min_w(0.0))
        })),
    };
    col()
        .max_w(640.0)
        .child(label("Why it matters"))
        .child(say(why))
        .child(label(if finding.dev { "What to do" } else { "Usual fix" }).mt(10.0))
        .child(fix)
}

// ---------------------------------------------------------------- the evidence

fn evidence(state: &State, finding: &Finding) -> El {
    let (whole, prompt) = (state.whole_sql, state.prompt);
    let long = match &finding.evidence {
        Evidence::Queries(queries) => queries.statements.iter().any(|row| shorten(&row.sql) != row.sql),
        _ => false,
    };
    let whole_button = (long && !prompt).then(|| {
        let (label, help) = if whole {
            ("Shorten the SQL", "Leave out the list of columns")
        } else {
            ("Show the whole SQL", "Show every column")
        };
        button("whole", None, label, help, Look::Plain, |state, _| {
            state.whole_sql = !state.whole_sql
        })
        .help_keys(["E"])
    });
    let choice = |name, on, help, press: fn(&mut State, &mut Tx)| Choice {
        name,
        count: None,
        on,
        help,
        key: "V",
        press,
    };
    let evidence = choice("Evidence", !prompt, "What Flatline measured", |state, tx| {
        state.show_prompt(false, tx);
    });
    let as_prompt = choice("Prompt", prompt, "Read the prompt before you copy it", |state, tx| {
        state.show_prompt(true, tx);
    });
    let head = row()
        .key("evidence-top")
        .items_center()
        .child(choices("evidence", "Evidence or prompt", [evidence, as_prompt]))
        .child(spacer())
        .children(whole_button);
    let parts = match &finding.evidence {
        _ if prompt => vec![code_box(&finding.prompt).key("prompt").mt(10.0)],
        Evidence::Queries(queries) => statements(finding, queries, whole),
        Evidence::Template(template) => renders(finding, template),
        Evidence::Files(files) => lookups(finding, files),
        Evidence::Http(call) => {
            let answer = match (&call.error, call.status) {
                (Some(error), _) => upper(error),
                (None, Some(status)) => format!("Status {status}"),
                (None, None) => "No status".to_owned(),
            };
            vec![
                note(Words::default().plain(&format!("{answer}, after {}", texts::time(finding.cost_ms)))),
                code_box(&format!("{} {}", call.method, call.url)),
            ]
        }
        Evidence::Error(error) => {
            let mut parts = Vec::new();
            if !error.exception.is_empty() {
                parts.push(note(
                    Words::default().styled(&error.exception, |span| span.mono().size(12.0)),
                ));
            }
            let message = code_box(&error.message);
            // Right under the choice of evidence, without a line that says what it is.
            parts.push(if parts.is_empty() { message.mt(10.0) } else { message });
            if let Some(statement) = &error.sql {
                parts.push(note(Words::default().plain("The query that failed:")));
                parts.push(sql_box(statement, true));
            }
            if !error.stack.is_empty() {
                parts.push(note(Words::default().plain("Called from:")));
                parts.push(code_box(&error.stack.join("\n")));
            }
            parts
        }
        Evidence::Gap { before, after } => {
            let range = finding.ranges.first();
            let (from, to) = range.map_or((0.0, 0.0), |range| (range.start_ms, range.end_ms));
            let words = format!(
                "From {} to {} nothing was measured. Before and after it:",
                texts::time(from),
                texts::time(to)
            );
            vec![
                note(Words::default().plain(&words)),
                code_box(&format!("{before}\n{after}")),
            ]
        }
        Evidence::MissingFile { path, renders } => {
            let words = Words::default().strong(path);
            let words = words.plain(&format!(
                " isn’t there. {} template renders to say so.",
                texts::count(*renders)
            ));
            vec![note(words)]
        }
        Evidence::Page { bytes } => {
            let limit = texts::size(limits::LARGE_PAGE_BYTES);
            let words = Words::default().strong(&texts::size(*bytes));
            let words = words.plain(&format!(" of HTML, before compression. The limit is {limit}."));
            vec![note(words)]
        }
    };
    col().child(head).children(parts)
}

fn upper(words: &str) -> String {
    let mut chars = words.chars();
    let first = chars.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(chars).collect()
}

fn note(words: Words) -> El {
    words.show().font(BODY).color(color(SOFT)).mt(10.0).mb(6.0)
}

fn boxed(content: El) -> El {
    el().px(14.0)
        .py(10.0)
        .radius(7.0)
        .fill(color(PANEL))
        .child(content.grow(1.0).min_w(0.0))
}

const CODE_TEXT: rune::TextStyle = mono(12.0, 18.0, 400.0);

fn code_box(code: &str) -> El {
    let code = text(code.to_owned()).font(CODE_TEXT).color(color(INK));
    boxed(code.wrap_anywhere().selectable(true))
}

fn sql_box(statement: &str, whole: bool) -> El {
    let statement = if whole {
        statement.to_owned()
    } else {
        shorten(statement)
    };
    let (words, spans) = sql::layout(&statement);
    let code = rich(words, spans).font(CODE_TEXT).color(color(INK));
    boxed(code.wrap_anywhere().selectable(true))
}

/// Above a statement: how often it ran, what it is about and what that took.
fn caption(times: String, words: String, right: String) -> El {
    let style = figures(14.0, 18.0, 400.0);
    let left = |words: String, weight| {
        text(words)
            .font(figures(14.0, 18.0, weight))
            .color(color(INK))
            .selectable(true)
    };
    row()
        .mt(12.0)
        .mb(5.0)
        .gap(8.0)
        .children((!times.is_empty()).then(|| left(times, 700.0)))
        .child(left(words, 400.0))
        .child(spacer())
        .child(text(right).font(style).color(color(SOFT)).selectable(true))
}

fn statements(finding: &Finding, queries: &Queries, whole: bool) -> Vec<El> {
    let mut parts = Vec::new();
    if finding.kind == Kind::SchemaLookups {
        let each = texts::time(finding.cost_ms / finding.count.max(1) as f64);
        let words = if queries.statements.len() == finding.count {
            format!("One for each table, {each} each")
        } else {
            format!("{} like this one, {each} each", texts::count(finding.count))
        };
        parts.push(caption(String::new(), words, String::new()));
        parts.extend(queries.statements.first().map(|row| sql_box(&row.sql, whole)));
        return parts;
    }
    for row in &queries.statements {
        let per_round = (row.count as f64 / queries.rounds.max(1) as f64).round() as usize;
        let is_recorded = row.sql != NOT_RECORDED;
        let other = if is_recorded { "database" } else { "unknown SQL" };
        let table = row.table.as_deref().unwrap_or(other);
        let each_time = if finding.kind == Kind::NPlusOne && per_round > 1 {
            format!(", {per_round} each time")
        } else {
            String::new()
        };
        let times = format!("{}×", texts::count(row.count));
        let total = texts::time(row.total_ms);
        let right = if row.count > 1 {
            let each = texts::time(row.total_ms / row.count as f64);
            format!("{each} each, {total} together")
        } else {
            total
        };
        parts.push(caption(times, format!("{table}{each_time}"), right));
        parts.extend(is_recorded.then(|| sql_box(&row.sql, whole)));
    }
    parts
}

fn renders(finding: &Finding, template: &TemplateEvidence) -> Vec<El> {
    let words = Words::default()
        .strong(&texts::time(finding.cost_ms))
        .plain(" by itself");
    let words = if template.query_ms > 0.0 {
        let queries = texts::time(template.query_ms);
        words.plain(", ").strong(&queries).plain(" in its own queries.")
    } else {
        words.plain(", without queries of its own.")
    };
    let mut parts = vec![note(words).mb(0.0)];
    for (what, names) in [("Rendered by", &template.rendered_by), ("Includes", &template.renders)] {
        if !names.is_empty() {
            parts.push(note(Words::default().plain(what)));
            parts.push(code_box(&names.join("\n")));
        }
    }
    parts
}

/// At most this many paths and templates.
const MOST_PATHS: usize = 6;
const MOST_TEMPLATES: usize = 4;

fn lookups(finding: &Finding, files: &FileEvidence) -> Vec<El> {
    let column = |words: String, width: f32, gap: f32, ink: u32| {
        let words = text(words).font(CODE_TEXT).color(color(ink));
        words.align(rune::Align::End).w(width).mr(gap)
    };
    let name = |name: &str| {
        let name = text(name.to_owned()).font(CODE_TEXT).color(color(INK));
        name.wrap_anywhere().selectable(true).grow(1.0).min_w(0.0)
    };
    let times = |count: usize| column(format!("{}×", texts::count(count)), 52.0, 12.0, INK);
    let title = if files.top_paths.len() == 1 {
        "Most used path:"
    } else {
        "Most used paths:"
    };
    let paths = files.top_paths.iter().take(MOST_PATHS);
    let paths = paths.map(|path| row().child(times(path.count)).child(name(&path.path)));
    let templates = files.by_template.iter().take(MOST_TEMPLATES).map(|row_| {
        row()
            .child(times(row_.count))
            .child(column(texts::time(row_.ms), 60.0, 14.0, SOFT))
            .child(name(row_.template.as_deref().unwrap_or("outside templates")))
    });
    let all = Words::default()
        .plain("All ")
        .strong(&texts::count(finding.count))
        .plain(" lookups on this page, by template:");
    vec![
        note(Words::default().plain(title)),
        boxed(col().children(paths)),
        note(all),
        boxed(col().children(templates)),
    ]
}

#[cfg(test)]
mod tests {
    use super::with_code;

    #[test]
    fn shows_names_as_code_and_other_words_not() {
        let code = |words: &str, template: Option<&str>| -> Vec<String> {
            let shown = with_code(words, template);
            assert_eq!(shown.text, words);
            let parts = shown.spans.iter();
            parts
                .map(|s| shown.text[s.start as usize..s.end as usize].to_owned())
                .collect()
        };
        assert_eq!(
            code(
                "A query fails in pages.home. The page answers with status 500.",
                Some("pages.home")
            ),
            ["pages.home"]
        );
        assert_eq!(code("Something fails in pages.home.", None), [""; 0]);
        assert_eq!(
            code(
                "Fails at web.php:12 in _parts/card.twig, so use once().",
                Some("_parts/card.twig")
            ),
            ["web.php:12", "_parts/card.twig", "once()"]
        );
    }
}
