//! What the window says when something is in the way, when a request has nothing wrong, or when a part isn't measured.

use flatline_core::{Analysis, Problem, limits, texts};
use rune::{El, LocalTime, ScrollSpec, Tx, col, el, row, spacer, text};

use crate::address;
use crate::beat;
use crate::controls::{Look, button, edge_below, icons, tile};
use crate::copy::copy;
use crate::names;
use crate::state::State;
use crate::theme::*;

// ---------------------------------------------------------------- copying a command

const COPIED: &str = "Copied the command";

/// A button that copies this command.
fn copy_button(key: &'static str, label: &str, help: &str, command: &'static str) -> El {
    button(key, Some(&icons::COPY), label, help, Look::Normal, move |_, tx| {
        copy(command, COPIED, tx);
    })
}

/// `C`, when there is no request on screen.
pub(crate) fn copy_command(state: &State, tx: &mut Tx) {
    if let Some(command) = commands(state).first().copied() {
        copy(command, COPIED, tx);
    }
}

/// `M`: the command that measures templates and files.
pub(crate) fn copy_insights(state: &State, tx: &mut Tx) {
    if state
        .analysis()
        .is_some_and(|analysis| can_measure_more(state, analysis))
    {
        copy(texts::INSIGHTS_ON, COPIED, tx);
    }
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

/// Not only about Jaeger: a request further back can still be there, but isn't read any more.
fn why_lost() -> String {
    format!(
        "Jaeger keeps the last {} requests, and none after a restart of the project. When Flatline starts, it reads the \
         last {}.",
        limits::KEPT,
        limits::AT_START
    )
}

const LATEST: &str = "Open the newest request in the same view";

/// Instead of everything under the toolbar.
pub(crate) fn without_request(state: &State, layout: &Layout) -> El {
    let lost = address::is_lost(state);
    let (title, words, then) = match (state.snapshot.problem, &state.snapshot.open) {
        _ if lost => ("This request isn’t there any more".to_owned(), why_lost(), ""),
        (Some(problem), _) => {
            let notice = texts::notice(problem, state.snapshot.project());
            let words = [notice.text.as_str(), notice.meanwhile].join(" ");
            (notice.title, words.trim_end().to_owned(), notice.then)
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
    if lost {
        let show = button(
            "show-newest",
            None,
            "Show the newest request",
            LATEST,
            Look::Main,
            address::show_newest,
        );
        message = message.child(show.help_keys(["N"]).mt(16.0));
    }
    // With requests, what solves a problem is in the banner.
    let mut commands = if lost { Vec::new() } else { commands(state) }.into_iter();
    if let Some(first) = commands.next() {
        message = message.child(command("copy-command", first).key("first").mt(10.0));
    }
    for second in commands {
        message = message
            .child(say(then.to_owned()).key("then").mt(18.0))
            .child(command("copy-second", second).key("second").mt(10.0));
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
fn command(key: &'static str, command: &'static str) -> El {
    let copy = copy_button(key, "Copy", "Copy this command", command);
    let copy = if key == "copy-command" {
        copy.help_keys(["C"])
    } else {
        copy
    };
    row()
        .pl(14.0)
        .pr(6.0)
        .py(6.0)
        .gap(14.0)
        .items_center()
        .radius(8.0)
        .fill(color(PANEL))
        .border(1.0, color(GRID))
        .child(code(command, 13.5).wrap().min_w(0.0).shrink())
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
    let last = names::moment(last, LocalTime::at(state.window.now_ms.get()));
    let last = format!("This is the last data, from {last}.");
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
            ("Project isn’t running", format!("{last} Start it again in its folder:"))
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
        Problem::NoRequests | Problem::UnknownProject => return None,
    };
    let command = match problem {
        // It starts by itself, or is looked for again.
        Problem::JaegerSilent => None,
        _ => commands(state).first().copied(),
    };
    let command = command.map(|command| {
        let copy = copy_button("copy-command", "Copy", "Copy this command", command);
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
    !analysis.request.partial && analysis.too_large.is_none() && (totals.templates.is_none() || totals.files.is_none())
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
    let label = "Copy the command to measure them";
    let copy = copy_button("copy-insights", label, texts::INSIGHTS_ON, texts::INSIGHTS_ON);
    Some([say("Templates and files aren’t measured."), copy.help_keys(["M"])])
}

// ---------------------------------------------------------------- too large

/// Under every tab, because there is nothing for any of them.
pub(crate) fn too_large(analysis: &Analysis) -> El {
    let say = |words: String| text(words).font(BODY).color(color(SOFT)).wrap().max_w(720.0);
    col()
        .key("too-large")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .px(20.0)
        .pt(18.0)
        .gap(4.0)
        .scroll(ScrollSpec::default())
        .child(text(texts::TOO_LARGE).role("heading").font(HEADING).color(color(INK)))
        .children(texts::too_large(analysis).map(say))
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
