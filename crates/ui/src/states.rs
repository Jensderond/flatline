//! What the window says when something is in the way, when a request has nothing wrong, or when a part isn't measured.

use std::time::Duration;

use flatline_core::{Analysis, Problem, texts};
use rune::{El, Key, LocalTime, ScrollSpec, Tx, col, el, row, spacer, text};

use crate::beat;
use crate::controls::{Look, button, edge_below, icons, tile};
use crate::state::State;
use crate::theme::*;

// ---------------------------------------------------------------- copying a command

/// The button that copied something says so for a moment.
#[derive(Default)]
pub(crate) struct Copied {
    button: Option<&'static str>,
    /// When it was pressed, once a frame has said what time it is.
    since: Option<f64>,
}

const SAY_COPIED: Duration = Duration::from_secs(2);

impl Copied {
    /// Called every frame. True when the button has its own words again.
    fn wears_off(&mut self, now: f64) -> bool {
        if self.button.is_none() || now - *self.since.get_or_insert(now) < SAY_COPIED.as_secs_f64() {
            return false;
        }
        *self = Self::default();
        true
    }
}

pub(crate) fn poll(state: &mut State, now: f64) -> bool {
    state.copied.wears_off(now)
}

fn copy(state: &mut State, button: &'static str, command: &str, tx: &mut Tx) {
    tx.copy(command);
    tx.wake_after(SAY_COPIED);
    state.copied = Copied {
        button: Some(button),
        since: None,
    };
}

pub(crate) fn copy_button(state: &State, key: &'static str, label: &str, help: &str, copied: impl Into<String>) -> El {
    let copied = copied.into();
    let (icon, label) = if state.copied.button == Some(key) {
        (&icons::DONE, "Copied")
    } else {
        (&icons::COPY, label)
    };
    button(key, Some(icon), label, help, Look::Normal, move |state, tx| {
        copy(state, key, &copied, tx);
    })
}

const FIRST: &str = "copy-command";
const SECOND_ONE: &str = "copy-second";
const INSIGHTS: &str = "copy-insights";

/// `C` copies the command on screen, `M` the one that measures templates and files.
pub(crate) fn key(state: &mut State, key: &Key, tx: &mut Tx) -> bool {
    let Key::Text(letter) = key else { return false };
    let (button, command) = match (letter.as_str(), state.analysis()) {
        ("c", None) => (FIRST, commands(state).first().copied()),
        ("m", Some(analysis)) if can_measure_more(state, analysis) => (INSIGHTS, Some(texts::INSIGHTS_ON)),
        _ => return false,
    };
    if let Some(command) = command {
        copy(state, button, command, tx);
    }
    command.is_some()
}

/// What solves the problem at hand.
fn commands(state: &State) -> Vec<&'static str> {
    match (state.snapshot.problem, &state.address) {
        (Some(Problem::ServerStopped), Some(address)) => vec![address.restart],
        (Some(problem), _) => texts::notice(problem, state.snapshot.project()).commands,
        (None, _) => Vec::new(),
    }
}

// ---------------------------------------------------------------- without a request

/// Instead of everything under the toolbar.
pub(crate) fn without_request(state: &State, layout: &Layout) -> El {
    let (title, words, then) = match (state.snapshot.problem, &state.snapshot.open) {
        (Some(problem), _) => {
            let notice = texts::notice(problem, state.snapshot.project());
            (notice.title, notice.text, notice.then)
        }
        (None, Some(project)) => (format!("Opening {project}"), "Looking for its requests.".to_owned(), ""),
        (None, None) => (
            "Looking for projects".to_owned(),
            "Flatline shows the running project with the newest request.".to_owned(),
            "",
        ),
    };
    let waiting = state.snapshot.problem == Some(Problem::NoRequests);
    let (width, height) = (layout.width - layout.side, ((layout.height - BAR) * 0.4).round());
    let flat =
        el().key("flat")
            .size(width, height)
            .shape(beat::flat(width, height, if waiting { ACCENT } else { DIM }));

    let say = |words: String| text(words).font(ui(16.0, 22.0, 400.0)).color(color(SOFT)).wrap();
    let (x, y) = layout.pick((30.0, 22.0), (40.0, 28.0));
    let mut message = col()
        .key("message")
        .px(x)
        .py(y)
        .max_w(720.0)
        .items_start()
        .child(
            text(title)
                .key("title")
                .role("heading")
                .font(ui(30.0, 32.0, 700.0).tracking(-0.45))
                .color(color(INK))
                .wrap(),
        )
        .child(say(words).key("words").mt(6.0));
    let mut commands = commands(state).into_iter();
    if let Some(first) = commands.next() {
        message = message.child(command(state, FIRST, first).key("first").mt(10.0));
    }
    for second in commands {
        message = message
            .child(say(then.to_owned()).key("then").mt(18.0))
            .child(command(state, SECOND_ONE, second).key("second").mt(10.0));
    }
    let site = state.snapshot.project().and_then(|project| project.url.clone());
    message = message.children(site.filter(|_| waiting).map(|url| open_site(url).mt(16.0)));
    col()
        .key("nothing")
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(flat)
        .child(message)
}

/// In a box of its own, with a button to copy it.
fn command(state: &State, key: &'static str, command: &'static str) -> El {
    let copy = copy_button(state, key, "Copy", "Copy this command", command);
    let copy = if key == FIRST { copy.help_keys(["C"]) } else { copy };
    row()
        .pl(14.0)
        .pr(6.0)
        .py(6.0)
        .gap(14.0)
        .items_center()
        .radius(8.0)
        .fill(color(PANEL))
        .border(1.0, color(GRID))
        .child(code(command, 13.5))
        .child(copy)
}

fn code(words: &str, size: f32) -> El {
    let words = text(words.to_owned()).font(mono(size, 18.0, 400.0));
    words.color(color(INK)).selectable(true)
}

fn open_site(url: String) -> El {
    let host = url.split("://").last().unwrap_or(&url).trim_end_matches('/');
    let label = format!("Open {host}");
    let help = "Open the site in your browser";
    button("site", Some(&icons::OUT), &label, help, Look::Main, move |_, tx| {
        // Anything but a web address is refused.
        tx.open_url(&url).ok();
    })
}

// ---------------------------------------------------------------- with the last data

/// Under the toolbar, when the requests stay on screen but no new ones can come in.
pub(crate) fn banner(state: &State) -> Option<El> {
    let problem = state.snapshot.problem?;
    let newest = state.snapshot.requests.first()?;
    let last = LocalTime::at(newest.request.started_at_ms as i64);
    let last = format!("This is the last data, from {:02}:{:02}.", last.hour, last.minute);
    let project = state.snapshot.project();
    let (title, words) = match problem {
        Problem::ServerStopped => (
            "Flatline server stopped",
            format!("{last} Start it again in a terminal:"),
        ),
        Problem::DockerOff => (
            "Docker isn’t running",
            format!("{last} Flatline continues when it runs again."),
        ),
        Problem::DockerSilent => ("Docker doesn’t answer", format!("{last} Flatline keeps trying.")),
        Problem::NoProjects | Problem::ProjectStopped => {
            ("Project stopped", format!("{last} Start it again in its folder:"))
        }
        Problem::JaegerOff => (
            "Jaeger isn’t running",
            format!("{last} Restart the project to start it:"),
        ),
        Problem::JaegerSilent => ("Jaeger doesn’t answer", format!("{last} Flatline keeps trying.")),
        Problem::PhpTooOld => (
            "Not measured",
            format!(
                "New requests aren’t recorded: tracing needs PHP 8.2 or newer, and this is {}.",
                project.map_or("older", |project| &project.php)
            ),
        ),
        Problem::NoAddon => (
            "No add-on",
            "New requests aren’t recorded. Install it in the project folder:".to_owned(),
        ),
        Problem::TracingOff => (
            "Tracing is off",
            "New requests aren’t recorded. Turn it on in the project folder:".to_owned(),
        ),
        Problem::NoRequests => return None,
    };
    let command = match problem {
        // It starts by itself, or is looked for again.
        Problem::JaegerSilent => None,
        _ => commands(state).first().copied(),
    };
    let command = command.map(|command| {
        let copy = copy_button(state, FIRST, "Copy", "Copy this command", command);
        [code(command, 12.5), copy]
    });
    let banner = row()
        .key("banner")
        .role("status")
        .h(BANNER)
        .pl(20.0)
        .pr(12.0)
        .pb(1.0)
        .gap(10.0)
        .items_center()
        .fill(color(PANEL))
        .child(tile(title, BOLD, 6.0))
        .child(text(words).font(BODY).color(color(INK)).truncate())
        .children(command.into_iter().flatten())
        .child(edge_below(HAIR));
    Some(banner)
}

// ---------------------------------------------------------------- a part that isn't measured

/// Whether this request lacks what `ddev apm insights on` would add.
fn can_measure_more(state: &State, analysis: &Analysis) -> bool {
    not_measured(analysis) && state.snapshot.project().is_some_and(|project| !project.insights)
}

/// While a request comes in this isn't known yet.
fn not_measured(analysis: &Analysis) -> bool {
    let totals = &analysis.totals;
    !analysis.request.partial && (totals.templates.is_none() || totals.files.is_none())
}

/// Beside the tabs.
pub(crate) fn measuring(state: &State, analysis: &Analysis) -> Option<[El; 2]> {
    if !not_measured(analysis) {
        return None;
    }
    let say = |words: &str| text(words.to_owned()).font(BODY).color(color(SOFT)).truncate();
    if !can_measure_more(state, analysis) {
        return Some([say("Templates and files weren’t measured in this request."), el()]);
    }
    let label = "Copy the command to turn it on";
    let copy = copy_button(state, INSIGHTS, label, texts::INSIGHTS_ON, texts::INSIGHTS_ON);
    Some([say("Templates and files aren’t measured."), copy.help_keys(["M"])])
}

// ---------------------------------------------------------------- nothing wrong

/// Instead of the list of findings and the detail: what was checked.
pub(crate) fn without_findings(analysis: &Analysis, layout: &Layout) -> El {
    let (title, words) = if analysis.request.partial {
        (
            "No findings in this part",
            "What has come in stayed under these limits.",
        )
    } else {
        ("No findings", "Everything stayed under these limits.")
    };
    let intro = col()
        .px(20.0)
        .pt(18.0)
        .pb(10.0)
        .child(text(title).role("heading").font(HEADING).color(color(INK)))
        .child(text(words).font(BODY).color(color(SOFT)));
    let room = layout.left + layout.right - 40.0;
    let line = |cells: [El; 3], height: f32| {
        let [what, limit, this] = cells;
        row()
            .mx(20.0)
            .h(height)
            .items_center()
            .child(what.w(layout.left - 20.0))
            .child(limit.w((room * 0.46).round()))
            .child(this)
            .child(spacer())
    };
    let small = |words: &str| text(words.to_owned()).font(ui(12.0, 18.0, 400.0)).color(color(SOFT));
    let rows = analysis.checks.iter().map(|check| {
        let cell = |words: &str, ink: u32| {
            let words = text(words.to_owned()).font(figures(14.0, 18.0, 400.0));
            words.color(color(ink)).truncate()
        };
        let cells = [
            cell(&check.what, INK),
            cell(&check.limit, SOFT),
            cell(&check.this_request, INK),
        ];
        let edge = el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0);
        line(cells, 30.0).child(edge.fill(color(HAIR)))
    });
    let rows: Vec<El> = rows.collect();
    col()
        .key("clean")
        .grow(1.0)
        .h_full()
        .pb(16.0)
        .scroll(ScrollSpec::default())
        .child(intro)
        .child(line([small("Checked"), small("Limit"), small("This request")], 24.0))
        .children(rows)
}
