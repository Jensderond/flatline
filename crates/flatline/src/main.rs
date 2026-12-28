//! `flatline` opens the window, `flatline web` shows it in the browser. `flatline inspect <project> [trace-id] [--json]` prints the analysis of one request.

mod awake;
mod live;
mod local;
mod pins;
mod print;
mod web;

use std::process::ExitCode;
use std::time::Duration;

use flatline_core::{Analysis, Arrival, Docker, Feed, Jaeger, Problem, Project, Trace, limits, texts};

const USAGE: &str = "\
Shows what made a page of a local DDEV site slow.

Usage:
  flatline                                         open the window
  flatline web [--port <port>] [--no-open]         show the same in your browser
  flatline inspect <project> [trace-id] [--json]   print the findings of one request
  flatline --help | --version

web      Only this Mac can reach it, at http://127.0.0.1:4170 or the port you choose.
         --no-open starts it without opening the browser.
inspect  Without a trace ID: the last page that was loaded. --json prints everything Flatline knows.";

const TRY_HELP: &str = "`flatline --help` shows what you can type.";

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    Version,
    Window,
    Web(web::Options),
    Inspect(Arguments),
}

#[derive(Debug, PartialEq)]
struct Arguments {
    project: String,
    trace_id: Option<String>,
    json: bool,
}

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let command = match read(&words) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("flatline: {message}\n{TRY_HELP}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Help => {
            print::to_stdout(USAGE);
            Ok(())
        }
        Command::Version => {
            print::to_stdout(concat!("flatline ", env!("CARGO_PKG_VERSION")));
            Ok(())
        }
        Command::Window => {
            awake::stay_awake();
            flatline_ui::app(live::Live::default()).run();
            Ok(())
        }
        Command::Web(options) => {
            awake::stay_awake();
            web::run(&options)
        }
        Command::Inspect(arguments) => inspect(&arguments).map(|output| print::to_stdout(&output)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("flatline: {message}");
            ExitCode::FAILURE
        }
    }
}

/// What was typed after `flatline`, or what is wrong with it.
fn read(words: &[String]) -> Result<Command, String> {
    if words.iter().any(|word| word == "--help" || word == "-h") {
        return Ok(Command::Help);
    }
    match words.split_first().map(|(first, rest)| (first.as_str(), rest)) {
        None => Ok(Command::Window),
        Some(("--version" | "-V", [])) => Ok(Command::Version),
        Some(("web", rest)) => read_web_options(rest).map(Command::Web),
        Some(("inspect", rest)) => read_arguments(rest).map(Command::Inspect),
        Some(("--version" | "-V", [word, ..])) => Err(format!("“{word}” can’t go with --version.")),
        Some((word, _)) => Err(format!("there is no “{word}”.")),
    }
}

fn read_arguments(words: &[String]) -> Result<Arguments, String> {
    let (options, names): (Vec<&String>, Vec<&String>) = words.iter().partition(|word| word.starts_with('-'));
    if let Some(option) = options.iter().find(|option| **option != "--json") {
        return Err(format!("inspect has no option “{option}”, only --json."));
    }
    let (project, trace_id) = match names.as_slice() {
        [] => return Err("inspect needs the name of a running project, as in `flatline inspect my-site`.".to_owned()),
        [project] => (project, None),
        [project, trace_id] => (project, Some((*trace_id).clone())),
        [_, _, word, ..] => {
            return Err(format!(
                "inspect takes a project and a trace ID, so “{word}” is too much."
            ));
        }
    };
    Ok(Arguments {
        project: (*project).clone(),
        trace_id,
        json: !options.is_empty(),
    })
}

fn read_web_options(words: &[String]) -> Result<web::Options, String> {
    let mut options = web::Options {
        port: flatline_ui::PORT,
        open: true,
    };
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--no-open" => options.open = false,
            "--port" => {
                let port = words.next().ok_or("--port needs a number, as in --port 4171.")?;
                // Below it are the ports of the system. A browser also leaves 80 out of the address.
                let number = port.parse().ok().filter(|port| *port >= 1024);
                options.port = number.ok_or_else(|| format!("“{port}” can’t be the port: use 1024 to 65535."))?;
            }
            _ => return Err(format!("web has no “{word}”, only --port and --no-open.")),
        }
    }
    Ok(options)
}

fn inspect(arguments: &Arguments) -> Result<String, String> {
    let project = find_project(&arguments.project)?;
    let jaeger = Jaeger::of(&project);
    let problem = project.problem();
    // With tracing off, earlier traces can still be read.
    let jaeger = match (jaeger, problem) {
        (Some(jaeger), None | Some(Problem::TracingOff)) => jaeger,
        (_, problem) => return Err(notice(problem.unwrap_or(Problem::JaegerOff), Some(&project))),
    };
    let analysis = match &arguments.trace_id {
        Some(id) => Analysis::new(&wait_for(&jaeger, id)?, &project.site()),
        None => {
            newest(&jaeger, &project)?.ok_or_else(|| notice(problem.unwrap_or(Problem::NoRequests), Some(&project)))?
        }
    };
    if arguments.json {
        let output = serde_json::json!({ "project": project, "analysis": analysis });
        serde_json::to_string_pretty(&output).map_err(|error| error.to_string())
    } else {
        Ok(print::report(&project, &analysis))
    }
}

fn find_project(name: &str) -> Result<Project, String> {
    let projects = Docker::new().projects().map_err(|error| match error {
        flatline_core::DockerError::Off => notice(Problem::DockerOff, None),
        error => error.to_string(),
    })?;
    if projects.is_empty() {
        return Err(notice(Problem::NoProjects, None));
    }
    let names: Vec<String> = projects.iter().map(|project| project.name.clone()).collect();
    let found = projects
        .into_iter()
        .find(|project| project.name.eq_ignore_ascii_case(name));
    found.ok_or_else(|| format!("{name} isn’t running. Running projects: {}", names.join(", ")))
}

/// The trace, once it is complete or no longer grows.
fn wait_for(jaeger: &Jaeger, id: &str) -> Result<Trace, String> {
    const TRIES: usize = 20;
    const PAUSE: Duration = Duration::from_millis(250);
    /// This many times the same number of spans: nothing more is coming.
    const STABLE: usize = 8;
    let mut last: Option<Trace> = None;
    let mut stable = 0;
    for _ in 0..TRIES {
        let trace = jaeger
            .trace(id)
            .map_err(|error| error.to_string())?
            .map(|json| Trace::from_json(&json));
        if let Some(Ok(trace)) = trace {
            let same = last
                .as_ref()
                .is_some_and(|last| last.span_count() == trace.span_count());
            stable = if same { stable + 1 } else { 0 };
            if same && (trace.is_complete() || stable >= STABLE) {
                return Ok(trace);
            }
            last = Some(trace);
        }
        std::thread::sleep(PAUSE);
    }
    last.ok_or_else(|| {
        format!(
            "trace {id} isn’t in Jaeger. It keeps the last {} traces, and none after a restart.",
            limits::KEPT
        )
    })
}

/// The last page that was loaded, or else the last request.
fn newest(jaeger: &Jaeger, project: &Project) -> Result<Option<Analysis>, String> {
    let request = |arrival: &Arrival| match arrival {
        Arrival::Read(trace) => Some(trace.request()),
        Arrival::TooLarge(outline) => outline.request.as_ref().map(Trace::request),
    };
    let mut arrivals = Feed::new().poll(jaeger).map_err(|error| error.to_string())?;
    arrivals.retain(|arrival| request(arrival).is_none_or(|request| request.is_web()));
    let is_page = |arrival: &Arrival| request(arrival).is_some_and(|request| request.page_load);
    let page = arrivals.iter().rposition(is_page);
    let Some(chosen) = page.or(arrivals.len().checked_sub(1)) else {
        return Ok(None);
    };
    let trace = match arrivals.swap_remove(chosen) {
        Arrival::TooLarge(outline) => return Ok(Some(Analysis::too_large(&outline))),
        Arrival::Read(trace) if trace.is_complete() => trace,
        Arrival::Read(trace) => wait_for(jaeger, trace.id())?,
    };
    Ok(Some(Analysis::new(&trace, &project.site())))
}

fn notice(problem: Problem, project: Option<&Project>) -> String {
    // Without what only the window does: this command doesn't keep looking.
    let notice = texts::notice(problem, project);
    let commands = notice.commands.join(&format!("\n{}\n  ", notice.then));
    let commands = if commands.is_empty() {
        commands
    } else {
        format!("\n  {commands}")
    };
    format!("{}. {}{commands}", notice.title, notice.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(line: &str) -> Result<Command, String> {
        let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        read(&words)
    }

    fn inspected(trace_id: Option<&str>, json: bool) -> Command {
        Command::Inspect(Arguments {
            project: "lab".to_owned(),
            trace_id: trace_id.map(str::to_owned),
            json,
        })
    }

    #[test]
    fn reads_every_command() {
        assert_eq!(typed(""), Ok(Command::Window));
        for help in ["--help", "-h", "web --help", "inspect -h"] {
            assert_eq!(typed(help), Ok(Command::Help), "{help}");
        }
        for version in ["--version", "-V"] {
            assert_eq!(typed(version), Ok(Command::Version), "{version}");
        }
        for (line, port, open) in [
            ("web", 4170, true),
            ("web --no-open", 4170, false),
            ("web --port 5000 --no-open", 5000, false),
        ] {
            assert_eq!(typed(line), Ok(Command::Web(web::Options { port, open })), "{line}");
        }
        assert_eq!(typed("inspect lab"), Ok(inspected(None, false)));
        assert_eq!(typed("inspect --json lab 4bf9"), Ok(inspected(Some("4bf9"), true)));
    }

    #[test]
    fn promises_nothing_that_only_the_window_does() {
        use Problem::{DockerOff, DockerSilent, JaegerOff, JaegerSilent, NoAddon, NoProjects, NoRequests, TracingOff};
        for problem in [
            DockerOff,
            DockerSilent,
            NoProjects,
            NoAddon,
            JaegerOff,
            JaegerSilent,
            TracingOff,
            NoRequests,
        ] {
            let said = notice(problem, None);
            for promise in ["keeps", "by itself", "appears here"] {
                assert!(!said.contains(promise), "{said}");
            }
        }
        assert_eq!(
            notice(NoProjects, None),
            "No DDEV project is running. Start one in its folder.\n  ddev start"
        );
    }

    #[test]
    fn says_what_is_wrong() {
        for (line, part) in [
            ("wbe", "“wbe”"),
            ("--jsn", "“--jsn”"),
            ("--version web", "“web”"),
            ("web 5000", "“5000”"),
            ("web --port", "needs a number"),
            ("web --port 80", "“80”"),
            ("web --port many", "“many”"),
            ("web --port 70000", "1024 to 65535"),
            ("inspect", "name of a running project"),
            ("inspect lab --xml", "“--xml”"),
            ("inspect lab 4bf9 more", "“more”"),
        ] {
            let message = typed(line).expect_err(line);
            assert!(message.contains(part), "{line}: {message}");
        }
    }
}
