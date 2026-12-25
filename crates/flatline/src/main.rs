//! `flatline` opens the window, `flatline web` shows it in the browser. `flatline inspect <project> [trace-id] [--json]` prints the analysis of one request.

mod awake;
mod live;
mod local;
mod pins;
mod print;
mod web;

use std::process::ExitCode;
use std::time::Duration;

use flatline_core::{Analysis, Docker, Feed, Jaeger, Problem, Project, Trace, texts};

const USAGE: &str = "Usage: flatline
       flatline web [--port <port>] [--no-open]
       flatline inspect <project> [trace-id] [--json]

Shows what made a request of a running DDEV project slow, in a window that follows the pages you load.
`web` shows the same in your browser, at http://127.0.0.1:4170 or another port. Only this Mac can reach it.
`inspect` prints it instead. Without a trace ID: the last page that was loaded.";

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
    if words.iter().any(|word| word == "--help" || word == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if words.is_empty() {
        awake::stay_awake();
        flatline_ui::app(live::Live::default()).run();
        return ExitCode::SUCCESS;
    }
    if words[0] == "web" {
        let Some(options) = read_web_options(&words[1..]) else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        awake::stay_awake();
        return match web::run(&options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("flatline: {message}");
                ExitCode::FAILURE
            }
        };
    }
    let Some(arguments) = read_arguments(&words) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match inspect(&arguments) {
        Ok(output) => {
            print::to_stdout(&output);
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("flatline: {message}");
            ExitCode::FAILURE
        }
    }
}

fn read_arguments(words: &[String]) -> Option<Arguments> {
    let (options, names): (Vec<&String>, Vec<&String>) = words.iter().partition(|word| word.starts_with('-'));
    if options.iter().any(|option| *option != "--json") {
        return None;
    }
    let (project, trace_id) = match names.as_slice() {
        [command, project] if *command == "inspect" => (project, None),
        [command, project, trace_id] if *command == "inspect" => (project, Some((*trace_id).clone())),
        _ => return None,
    };
    Some(Arguments {
        project: (*project).clone(),
        trace_id,
        json: !options.is_empty(),
    })
}

fn read_web_options(words: &[String]) -> Option<web::Options> {
    let mut options = web::Options {
        port: flatline_ui::PORT,
        open: true,
    };
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--no-open" => options.open = false,
            // Below it are the ports of the system. A browser also leaves 80 out of the address.
            "--port" => options.port = words.next()?.parse().ok().filter(|port| *port >= 1024)?,
            _ => return None,
        }
    }
    Some(options)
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
    let trace = match &arguments.trace_id {
        Some(id) => wait_for(&jaeger, id)?,
        None => newest(&jaeger)?.ok_or_else(|| notice(problem.unwrap_or(Problem::NoRequests), Some(&project)))?,
    };
    let analysis = Analysis::new(&trace, &project.site());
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
    last.ok_or_else(|| format!("trace {id} isn’t in Jaeger. It keeps the last 100 traces, and none after a restart."))
}

/// The last page that was loaded, or else the last request.
fn newest(jaeger: &Jaeger) -> Result<Option<Trace>, String> {
    let arrivals = Feed::new().poll(jaeger).map_err(|error| error.to_string())?;
    let mut traces: Vec<Trace> = arrivals.into_iter().map(|arrival| arrival.trace).collect();
    let page = traces.iter().rposition(|trace| trace.request().page_load);
    let Some(chosen) = page.or(traces.len().checked_sub(1)) else {
        return Ok(None);
    };
    let trace = traces.swap_remove(chosen);
    if trace.is_complete() {
        Ok(Some(trace))
    } else {
        wait_for(jaeger, trace.id()).map(Some)
    }
}

fn notice(problem: Problem, project: Option<&Project>) -> String {
    let notice = texts::notice(problem, project);
    let commands = notice.commands.join(&format!("\n{}\n  ", notice.then));
    let commands = if commands.is_empty() {
        commands
    } else {
        format!("\n  {commands}")
    };
    format!("{}. {}{commands}", notice.title, notice.text)
}
