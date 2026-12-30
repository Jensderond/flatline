//! `flatline` opens the window and `flatline web` shows it in the browser. The other commands print an answer: `ask.rs`.

mod ask;
mod awake;
mod capture;
mod functions;
mod help;
mod live;
mod local;
mod pages;
mod pins;
mod print;
mod skill;
#[cfg(target_os = "macos")]
mod update;
#[cfg(not(target_os = "macos"))]
#[path = "update/elsewhere.rs"]
mod update;
mod versions;
mod web;

use std::process::ExitCode;

use flatline_core::{Sets, limits};

const TRY_HELP: &str = "`flatline --help` shows what you can type.";

#[derive(Debug, PartialEq)]
enum Command {
    /// Of this command, or of all.
    Help(Option<String>),
    Version,
    Window,
    Web(web::Options),
    Requests(ask::Requests),
    Inspect(ask::Inspect),
    Compare(ask::Compare),
    Functions(functions::Asked),
    Capture(Box<capture::Asked>),
    Summary(pages::Summary),
    Save(pages::Save),
    Sets(pages::SetsAsked),
    /// Whether to install it.
    Skill(bool),
}

fn main() -> ExitCode {
    update::take_over();
    let words: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let command = match read(&words) {
        Ok(command) => command,
        Err(message) => {
            print::to_stderr(&format!("flatline: {message}\n{TRY_HELP}"));
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Help(command) => {
            print::to_stdout(help::of(command.as_deref()));
            Ok(())
        }
        Command::Version => {
            print::to_stdout(concat!("flatline ", env!("CARGO_PKG_VERSION")));
            Ok(())
        }
        Command::Window if update::open_the_app() => Ok(()),
        Command::Window => {
            awake::stay_awake();
            update::renew_skill();
            flatline_ui::app(update::Updating::new(live::Live::default())).run();
            Ok(())
        }
        Command::Web(options) => {
            awake::stay_awake();
            update::renew_skill();
            update::in_the_background();
            web::run(&options)
        }
        Command::Requests(asked) => ask::requests(&asked).map(|output| print::to_stdout(&output)),
        Command::Inspect(asked) => ask::inspect(&asked).map(|output| print::to_stdout(&output)),
        Command::Compare(asked) => ask::compare_two(&asked).map(|output| print::to_stdout(&output)),
        Command::Functions(asked) => functions::answer(&asked).map(|output| print::to_stdout(&output)),
        Command::Capture(asked) => capture::run(&asked).map(|output| print::to_stdout(&output)),
        Command::Summary(asked) => pages::summary(&asked).map(|output| print::to_stdout(&output)),
        Command::Save(asked) => pages::save(&asked).map(|output| print::to_stdout(&output)),
        Command::Sets(asked) => pages::list_or_remove(&asked).map(|output| print::to_stdout(&output)),
        Command::Skill(false) => {
            print::to_stdout(skill::TEXT.trim_end());
            Ok(())
        }
        Command::Skill(true) => skill::install().map(|output| print::to_stdout(&output)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            print::to_stderr(&format!("flatline: {message}"));
            ExitCode::FAILURE
        }
    }
}

/// What was typed after `flatline`, or what is wrong with it.
fn read(words: &[String]) -> Result<Command, String> {
    if words.iter().any(|word| word == "--help" || word == "-h") {
        let command = words.first().filter(|word| !word.starts_with('-'));
        return Ok(Command::Help(command.cloned()));
    }
    match words.split_first().map(|(first, rest)| (first.as_str(), rest)) {
        None => Ok(Command::Window),
        Some(("--version" | "-V", [])) => Ok(Command::Version),
        Some(("web", rest)) => read_web_options(rest).map(Command::Web),
        Some(("requests", rest)) => read_requests(rest).map(Command::Requests),
        Some(("inspect", rest)) => read_inspect(rest).map(Command::Inspect),
        Some(("compare", rest)) => read_compare(rest).map(Command::Compare),
        Some(("functions", rest)) => read_functions(rest).map(Command::Functions),
        Some(("capture", rest)) => read_capture(rest).map(|asked| Command::Capture(Box::new(asked))),
        Some(("summary", rest)) => read_summary(rest).map(Command::Summary),
        Some(("save", rest)) => read_save(rest).map(Command::Save),
        Some(("sets", rest)) => read_sets(rest).map(Command::Sets),
        Some(("skill", [])) => Ok(Command::Skill(false)),
        Some(("skill", [option])) if option == "--install" => Ok(Command::Skill(true)),
        Some(("skill", [word, ..])) => Err(format!("skill has no “{word}”, only --install.")),
        Some(("--version" | "-V", [word, ..])) => Err(format!("“{word}” can’t go with --version.")),
        Some((word, _)) => Err(format!("there is no “{word}”.")),
    }
}

/// Splits the options from the rest. `known` are those that this command has.
fn sort<'a>(command: &str, words: &'a [String], known: &[&str]) -> Result<(Vec<&'a str>, Vec<&'a str>), String> {
    let (options, rest): (Vec<&str>, Vec<&str>) =
        words.iter().map(String::as_str).partition(|word| word.starts_with('-'));
    if let Some(option) = options.iter().find(|option| !known.contains(option)) {
        let known = known.join(" and ");
        return Err(format!("{command} has no option “{option}”, only {known}."));
    }
    let twice = options
        .iter()
        .enumerate()
        .find(|(at, option)| options[..*at].contains(option));
    match twice {
        Some((_, option)) => Err(format!("{option} is there twice.")),
        None => Ok((options, rest)),
    }
}

/// Takes an option with its number, 1 or more, out of the words.
fn take_number(words: &[String], option: &str, problem: &str) -> Result<(Option<usize>, Vec<String>), String> {
    let (number, words) = take_value(words, option, problem)?;
    let number = number.map(|number| number.parse().ok().filter(|number| *number > 0).ok_or(problem));
    Ok((number.transpose()?, words))
}

/// Takes an option with what comes after it out of the words.
fn take_value(words: &[String], option: &str, problem: &str) -> Result<(Option<String>, Vec<String>), String> {
    let mut words = words.to_vec();
    let Some(at) = words.iter().position(|word| word == option) else {
        return Ok((None, words));
    };
    let value = words.get(at + 1).filter(|value| !value.starts_with('-'));
    let value = value.ok_or(problem)?.clone();
    words.drain(at..=at + 1);
    if words.iter().any(|word| word == option) {
        return Err(format!("{option} is there twice."));
    }
    Ok((Some(value), words))
}

/// `id` or `id,id,id`.
fn trace_ids(word: &str) -> Option<Vec<String>> {
    let ids: Vec<String> = word.split(',').filter(|id| !id.is_empty()).map(str::to_owned).collect();
    (!ids.is_empty() && ids.iter().all(|id| is_trace_id(id))).then_some(ids)
}

fn is_trace_id(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn needs_project(command: &str) -> String {
    format!("{command} needs the name of a running project, as in `flatline {command} my-site`.")
}

fn read_requests(words: &[String]) -> Result<ask::Requests, String> {
    let (last, words) = take_number(words, "--last", LAST)?;
    let (options, rest) = sort("requests", &words, &["--json", "--ids", "--last"])?;
    let (project, page) = match rest[..] {
        [] => return Err(needs_project("requests")),
        [project] => (project, None),
        [project, page] => {
            let read = ask::Page::read(page);
            let read = read.ok_or_else(|| not_a_page(page))?;
            (project, Some(read))
        }
        [_, _, word, ..] => return Err(format!("requests takes a project and a page, so “{word}” is too much.")),
    };
    if options.len() > 1 {
        return Err("--json can’t go with --ids.".to_owned());
    }
    Ok(ask::Requests {
        project: project.to_owned(),
        page,
        last,
        json: options.contains(&"--json"),
        ids: options.contains(&"--ids"),
    })
}

fn read_inspect(words: &[String]) -> Result<ask::Inspect, String> {
    let problem = "--prompt needs the number of a finding, as in --prompt 1.";
    let (prompt, words) = take_number(words, "--prompt", problem)?;
    let (options, rest) = sort("inspect", &words, &["--json", "--findings", "--prompt"])?;
    let (project, which) = match rest[..] {
        [] => return Err(needs_project("inspect")),
        [project] => (project, ask::Which::LastPage),
        [project, request] => {
            let which = match ask::Page::read(request) {
                Some(page) => ask::Which::Page(page),
                None if is_trace_id(request) => ask::Which::Trace(request.to_owned()),
                None => {
                    return Err(format!(
                        "“{request}” isn’t a trace ID, and not a page either: that is /path, host/path or an address."
                    ));
                }
            };
            (project, which)
        }
        [_, _, word, ..] => {
            return Err(format!(
                "inspect takes a project and a trace ID or page, so “{word}” is too much."
            ));
        }
    };
    if prompt.is_some() && !options.is_empty() {
        return Err(format!("--prompt can’t go with {}.", options[0]));
    }
    Ok(ask::Inspect {
        project: project.to_owned(),
        which,
        json: options.contains(&"--json"),
        findings: options.contains(&"--findings"),
        prompt,
    })
}

fn read_compare(words: &[String]) -> Result<ask::Compare, String> {
    let (page, words) = take_value(words, "--page", "--page needs a page, as in --page /news.")?;
    let (options, rest) = sort("compare", &words, &["--json", "--page"])?;
    let page = page.map(|page| ask::Page::read(&page).ok_or_else(|| not_a_page(&page)));
    let page = page.transpose()?;
    let side = |word: &str| match trace_ids(word) {
        Some(ids) => Ok(ask::Side::Traces(ids)),
        None if Sets::is_name(word) => Ok(ask::Side::Set(word.to_owned())),
        None => Err(format!(
            "“{word}” isn’t a trace ID, and not the name of a saved set. `flatline requests {}` lists the trace IDs.",
            rest[0]
        )),
    };
    let (before, after) = match rest[..] {
        [] => return Err(needs_project("compare")),
        [_] => {
            return Err("compare needs the trace ID of the request before the change, the name of a saved set, or the word pinned.".to_owned());
        }
        [_, before] => (before, None),
        [_, before, after] => (before, Some(side(after)?)),
        [_, _, _, word, ..] => {
            return Err(format!(
                "compare takes a project and two requests, so “{word}” is too much. Put several loads of one side together: id,id,id."
            ));
        }
    };
    let before = if before == "pinned" {
        ask::Side::Pinned
    } else {
        side(before)?
    };
    let is_set = |side: &ask::Side| matches!(side, ask::Side::Set(_));
    if page.is_some() && !is_set(&before) && !after.as_ref().is_some_and(is_set) {
        return Err("--page is for a saved set. Trace IDs say already which page it is.".to_owned());
    }
    Ok(ask::Compare {
        project: rest[0].to_owned(),
        before,
        after,
        page,
        json: !options.is_empty(),
    })
}

const LAST: &str = "--last needs a number, as in --last 5.";

fn not_a_page(word: &str) -> String {
    format!("“{word}” isn’t a page: that is /path, host/path or an address.")
}

fn read_functions(words: &[String]) -> Result<functions::Asked, String> {
    let (last, words) = take_number(words, "--last", LAST)?;
    let (options, rest) = sort("functions", &words, &["--json", "--last"])?;
    let last_or_usual = last.unwrap_or(limits::SAMPLED_LOADS);
    let (project, which) = match rest[..] {
        [] => return Err(needs_project("functions")),
        [project] => (project, functions::Which::AllPages(last_or_usual)),
        [project, which] => match (ask::Page::read(which), trace_ids(which)) {
            (Some(page), _) => (project, functions::Which::Page(page, last_or_usual)),
            (None, Some(_)) if last.is_some() => {
                return Err("--last can’t go with trace IDs: those say which loads it is.".to_owned());
            }
            (None, Some(ids)) => (project, functions::Which::Traces(ids)),
            (None, None) => return Err(not_a_page(which)),
        },
        [_, _, word, ..] => {
            return Err(format!(
                "functions takes a project and one page, so “{word}” is too much."
            ));
        }
    };
    Ok(functions::Asked {
        project: project.to_owned(),
        which,
        json: !options.is_empty(),
    })
}

fn read_capture(words: &[String]) -> Result<capture::Asked, String> {
    let command = |words: &[String], option: &str| {
        take_value(
            words,
            option,
            &format!("{option} needs a command in quotes, as in {option} 'git switch main'."),
        )
    };
    let page = |words: &[String], option: &str| {
        let (page, words) = take_value(
            words,
            option,
            &format!("{option} needs a page, as in {option} /contact."),
        )?;
        let page = page.map(|page| ask::Page::read(&page).ok_or_else(|| not_a_page(&page)));
        Ok::<_, String>((page.transpose()?, words))
    };
    let number = |words: &[String], option: &str| take_number(words, option, &format!("{option} needs a number."));
    // Those can be 0.
    let seconds = |words: &[String], option: &str| {
        let problem = format!("{option} needs a number.");
        let (number, words) = take_value(words, option, &problem)?;
        let number = number.map(|number| number.parse::<usize>().map_err(|_| problem));
        Ok::<_, String>((number.transpose()?, words))
    };
    let (before, words) = command(words, "--before")?;
    let (after, words) = command(&words, "--after")?;
    let (check, words) = command(&words, "--check")?;
    let (before_each, words) = command(&words, "--before-each")?;
    let (unchanged, words) = page(&words, "--unchanged")?;
    let (urls, words) = take_value(&words, "--urls", "--urls needs a file, as in --urls pages.txt.")?;
    let (rounds, words) = number(&words, "--rounds")?;
    let (loads, words) = number(&words, "--loads")?;
    let (warm, words) = seconds(&words, "--warm")?;
    let (wait, mut words) = seconds(&words, "--wait")?;
    let mut headers = Vec::new();
    while let Some(at) = words.iter().position(|word| word == "--header") {
        let header = words
            .get(at + 1)
            .filter(|header| header.contains(':') || header.starts_with('@'));
        headers.push(
            header
                .ok_or("--header needs a name and a value, as in --header 'Cookie: a=1'.")?
                .clone(),
        );
        words.drain(at..=at + 1);
    }
    let known = [
        "--before",
        "--after",
        "--rounds",
        "--loads",
        "--urls",
        "--unchanged",
        "--check",
        "--before-each",
        "--header",
        "--warm",
        "--wait",
        "--replace",
        "--json",
    ];
    let (options, rest) = sort("capture", &words, &known)?;
    let (project, name, pages) = match rest[..] {
        [] => return Err(needs_project("capture")),
        [_] => return Err("capture needs a name to save both sides under, such as fix.".to_owned()),
        [project, name, ref pages @ ..] => (project, name, pages),
    };
    // Something comes after it: -before, -after or -partial-before.
    if name.len() > 40 || !Sets::is_name(&format!("{name}-before")) {
        return Err(format!(
            "“{name}” can’t be the name. Use letters, digits, - _ and ., at most 40."
        ));
    }
    let (Some(before), Some(after)) = (before, after) else {
        return Err(
            "capture needs --before and --after: the commands that switch the site to each version.".to_owned(),
        );
    };
    let pages = pages
        .iter()
        .map(|page| ask::Page::read(page).ok_or_else(|| not_a_page(page)));
    Ok(capture::Asked {
        project: project.to_owned(),
        name: name.to_owned(),
        before,
        after,
        pages: pages.collect::<Result<_, _>>()?,
        urls: urls.map(Into::into),
        unchanged,
        rounds: rounds.unwrap_or(limits::ROUNDS),
        loads: loads.unwrap_or(capture::LOADS),
        warm: warm.unwrap_or(capture::WARM),
        wait: wait.unwrap_or(capture::WAIT),
        headers,
        before_each,
        check,
        replace: options.contains(&"--replace"),
        json: options.contains(&"--json"),
    })
}

fn read_summary(words: &[String]) -> Result<pages::Summary, String> {
    let (last, words) = take_number(words, "--last", LAST)?;
    let (options, rest) = sort("summary", &words, &["--json", "--last"])?;
    let project = match rest[..] {
        [] => return Err(needs_project("summary")),
        [project] => project,
        [_, word, ..] => return Err(format!("summary takes only a project, so “{word}” is too much.")),
    };
    Ok(pages::Summary {
        project: project.to_owned(),
        last: last.unwrap_or(pages::LOADS),
        json: !options.is_empty(),
    })
}

fn read_save(words: &[String]) -> Result<pages::Save, String> {
    let (last, words) = take_number(words, "--last", LAST)?;
    let (options, rest) = sort("save", &words, &["--replace", "--last"])?;
    let (project, name, what) = match rest[..] {
        [] => return Err(needs_project("save")),
        [_] => return Err("save needs a name for the set, as in `flatline save my-site before`.".to_owned()),
        [project, name, ref what @ ..] => (project, name, what),
    };
    if !Sets::is_name(name) {
        return Err(format!(
            "“{name}” can’t be the name of a set. Use letters, digits, - _ and . in a name that can’t be a trace ID, such as before."
        ));
    }
    let ids: Option<Vec<Vec<String>>> = what.iter().map(|word| trace_ids(word)).collect();
    let what = match ids.filter(|ids| !ids.is_empty()) {
        Some(_) if last.is_some() => {
            return Err("--last can’t go with trace IDs: those say which loads it is.".to_owned());
        }
        Some(ids) => pages::What::Traces(ids.concat()),
        None => {
            let pages = what.iter().map(|word| match ask::Page::read(word) {
                Some(page) => Ok(page),
                None if trace_ids(word).is_some() => Err("give pages or trace IDs, not both.".to_owned()),
                None => Err(not_a_page(word)),
            });
            pages::What::Newest {
                last: last.unwrap_or(pages::LOADS),
                pages: pages.collect::<Result<_, _>>()?,
            }
        }
    };
    Ok(pages::Save {
        project: project.to_owned(),
        name: name.to_owned(),
        what,
        replace: !options.is_empty(),
    })
}

fn read_sets(words: &[String]) -> Result<pages::SetsAsked, String> {
    let (remove, words) = take_value(
        words,
        "--remove",
        "--remove needs the name of a set, as in --remove before.",
    )?;
    let (options, rest) = sort("sets", &words, &["--json", "--remove"])?;
    let project = match rest[..] {
        [] => return Err(needs_project("sets")),
        [project] => project.to_owned(),
        [_, word, ..] => return Err(format!("sets takes only a project, so “{word}” is too much.")),
    };
    match remove {
        None => Ok(pages::SetsAsked::List {
            project,
            json: !options.is_empty(),
        }),
        Some(_) if !options.is_empty() => Err("--remove can’t go with --json.".to_owned()),
        Some(name) if Sets::is_name(&name) => Ok(pages::SetsAsked::Remove { project, name }),
        Some(name) => Err(format!("“{name}” can’t be the name of a set.")),
    }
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

#[cfg(test)]
mod tests {
    use flatline_core::Problem;

    use super::*;
    use crate::ask::{Compare, Inspect, Page, Requests, Side, Which, notice};

    fn typed(line: &str) -> Result<Command, String> {
        let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        read(&words)
    }

    fn inspected(which: Which) -> Inspect {
        Inspect {
            project: "lab".to_owned(),
            which,
            json: false,
            findings: false,
            prompt: None,
        }
    }

    #[test]
    fn reads_every_command() {
        assert_eq!(typed(""), Ok(Command::Window));
        for (line, command) in [
            ("--help", None),
            ("-h", None),
            ("web --help", Some("web")),
            ("compare -h", Some("compare")),
            ("save lab before --help", Some("save")),
        ] {
            let command = command.map(str::to_owned);
            assert_eq!(typed(line), Ok(Command::Help(command)), "{line}");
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
        assert_eq!(typed("inspect lab"), Ok(Command::Inspect(inspected(Which::LastPage))));
        let trace = || Which::Trace("4bf9".to_owned());
        let with_json = Inspect {
            json: true,
            ..inspected(trace())
        };
        assert_eq!(typed("inspect --json lab 4bf9"), Ok(Command::Inspect(with_json)));
        let with_prompt = Inspect {
            prompt: Some(2),
            ..inspected(trace())
        };
        assert_eq!(typed("inspect lab --prompt 2 4bf9"), Ok(Command::Inspect(with_prompt)));
        let page = |text: &str| Page::read(text).expect(text);
        let of_page = Inspect {
            findings: true,
            json: true,
            ..inspected(Which::Page(page("/yarn?page=2")))
        };
        assert_eq!(
            typed("inspect lab /yarn?page=2 --findings --json"),
            Ok(Command::Inspect(of_page))
        );
        let requests = |page: Option<Page>| {
            Command::Requests(Requests {
                project: "lab".to_owned(),
                page,
                last: None,
                json: false,
                ids: false,
            })
        };
        assert_eq!(typed("requests lab"), Ok(requests(None)));
        assert_eq!(
            typed("requests lab nl.lab.test/yarn"),
            Ok(requests(Some(page("https://nl.lab.test/yarn"))))
        );
        let set = Requests {
            project: "lab".to_owned(),
            page: Some(page("/yarn")),
            last: Some(5),
            json: false,
            ids: true,
        };
        assert_eq!(typed("requests lab /yarn --last 5 --ids"), Ok(Command::Requests(set)));
        let traces = |ids: &[&str]| Side::Traces(ids.iter().map(|id| (*id).to_owned()).collect());
        for (line, before, after) in [
            ("compare lab a1", traces(&["a1"]), None),
            ("compare lab pinned", Side::Pinned, None),
            ("compare lab before", Side::Set("before".to_owned()), None),
            (
                "compare lab before a1,b1",
                Side::Set("before".to_owned()),
                Some(traces(&["a1", "b1"])),
            ),
            (
                "compare lab a1,a2,a3 b1",
                traces(&["a1", "a2", "a3"]),
                Some(traces(&["b1"])),
            ),
        ] {
            let project = "lab".to_owned();
            let compared = Compare {
                project,
                before,
                after,
                page: None,
                json: false,
            };
            assert_eq!(typed(line), Ok(Command::Compare(compared)), "{line}");
        }
        let of_page = Compare {
            project: "lab".to_owned(),
            before: Side::Set("before".to_owned()),
            after: Some(Side::Set("after-2".to_owned())),
            page: Some(page("/yarn")),
            json: true,
        };
        assert_eq!(
            typed("compare lab before --page /yarn after-2 --json"),
            Ok(Command::Compare(of_page))
        );
        let functions = |which: functions::Which, json: bool| {
            let project = "lab".to_owned();
            Ok(Command::Functions(functions::Asked { project, which, json }))
        };
        let of_page = |last: usize| functions::Which::Page(page("/yarn"), last);
        assert_eq!(typed("functions lab /yarn"), functions(of_page(20), false));
        assert_eq!(typed("functions lab"), functions(functions::Which::AllPages(20), false));
        assert_eq!(
            typed("functions lab /yarn --last 40 --json"),
            functions(of_page(40), true)
        );
        let ids = functions::Which::Traces(["a1", "a2"].map(str::to_owned).to_vec());
        assert_eq!(typed("functions lab a1,a2"), functions(ids, false));
        let summary = |last: usize, json: bool| {
            let project = "lab".to_owned();
            Ok(Command::Summary(pages::Summary { project, last, json }))
        };
        assert_eq!(typed("summary lab"), summary(5, false));
        assert_eq!(typed("summary lab --last 1 --json"), summary(1, true));
        let save = |what: pages::What, replace: bool| {
            let (project, name) = ("lab".to_owned(), "before".to_owned());
            Ok(Command::Save(pages::Save {
                project,
                name,
                what,
                replace,
            }))
        };
        let newest = |last: usize, pages: Vec<Page>| pages::What::Newest { last, pages };
        assert_eq!(typed("save lab before"), save(newest(5, Vec::new()), false));
        assert_eq!(
            typed("save lab before /yarn nl.lab.test/ --last 6 --replace"),
            save(newest(6, vec![page("/yarn"), page("nl.lab.test/")]), true)
        );
        let ids = ["a1", "a2", "b1"].map(str::to_owned).to_vec();
        assert_eq!(typed("save lab before a1,a2 b1"), save(pages::What::Traces(ids), false));
        let project = "lab".to_owned();
        let listed = pages::SetsAsked::List { project, json: false };
        assert_eq!(typed("sets lab"), Ok(Command::Sets(listed)));
        let (project, name) = ("lab".to_owned(), "before".to_owned());
        let removed = pages::SetsAsked::Remove { project, name };
        assert_eq!(typed("sets lab --remove before"), Ok(Command::Sets(removed)));
        assert_eq!(typed("skill"), Ok(Command::Skill(false)));
        assert_eq!(typed("skill --install"), Ok(Command::Skill(true)));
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
            ("inspect lab --prompt", "number of a finding"),
            ("inspect lab --prompt first", "number of a finding"),
            ("inspect lab --prompt 1 --json", "can’t go with --json"),
            ("requests", "name of a running project"),
            ("requests lab yarn", "“yarn” isn’t a page"),
            ("requests lab --last 0", "--last 5"),
            ("requests lab --ids --json", "can’t go with"),
            ("requests lab --json --json", "--json is there twice"),
            ("requests lab --last 5 --last", "--last is there twice"),
            ("inspect lab yarn", "“yarn” isn’t a trace ID"),
            ("compare lab", "before the change"),
            ("compare lab /yarn", "flatline requests lab"),
            ("compare lab a1 b1 c1", "id,id,id"),
            ("compare lab a1 --page /yarn", "for a saved set"),
            ("compare lab before --page", "--page /news"),
            ("compare lab before --page yarn", "“yarn” isn’t a page"),
            ("functions lab yarn", "“yarn” isn’t a page"),
            ("functions lab /yarn /wool", "“/wool”"),
            ("functions lab a1 --last 3", "can’t go with trace IDs"),
            ("summary", "name of a running project"),
            ("summary lab /yarn", "“/yarn”"),
            ("save lab", "needs a name"),
            ("save lab face", "can’t be the name"),
            ("save lab pinned", "can’t be the name"),
            ("save lab ../other", "can’t be the name"),
            ("save lab before a1 /yarn", "not both"),
            ("save lab before a1 --last 2", "can’t go with trace IDs"),
            ("save lab before yarn", "“yarn” isn’t a page"),
            ("sets lab --remove", "name of a set"),
            ("sets lab --remove ../../other", "can’t be the name"),
            ("sets lab --remove before --json", "can’t go with"),
            ("skill --remove", "“--remove”"),
        ] {
            let message = typed(line).expect_err(line);
            assert!(message.contains(part), "{line}: {message}");
        }
    }

    #[test]
    fn reads_what_to_capture() {
        let typed = |words: &[&str]| {
            let words: Vec<String> = ["capture"].iter().chain(words).map(|word| (*word).to_owned()).collect();
            match read(&words) {
                Ok(Command::Capture(asked)) => Ok(*asked),
                Ok(other) => panic!("{other:?}"),
                Err(why) => Err(why),
            }
        };
        let both = ["--before", "git switch main", "--after", "git switch fix"];
        let with = |more: &[&str]| typed(&[&["lab", "fix"], &both[..], more].concat());
        let asked = with(&["/yarn", "/wool"]).unwrap();
        assert_eq!(
            (asked.before.as_str(), asked.after.as_str()),
            ("git switch main", "git switch fix")
        );
        assert_eq!((asked.rounds, asked.loads, asked.warm, asked.wait), (6, 3, 3, 3));
        assert_eq!(asked.pages.len(), 2);
        let asked = with(&[
            "--header",
            "Cookie: a=1",
            "--header",
            "X-A: b",
            "--warm",
            "0",
            "--rounds",
            "8",
            "--unchanged",
            "/same",
            "--urls",
            "pages.txt",
            "--check",
            "cat version",
            "--json",
        ])
        .unwrap();
        assert_eq!(asked.headers, ["Cookie: a=1", "X-A: b"]);
        assert_eq!(
            (asked.warm, asked.rounds, asked.json, asked.replace),
            (0, 8, true, false)
        );
        assert!(asked.unchanged.is_some() && asked.urls.is_some() && asked.check.is_some());

        for (more, problem) in [
            (&["--rounds", "0"][..], "--rounds needs a number"),
            (&["--warm", "many"], "--warm needs a number"),
            (&["--header", "Cookie"], "--header needs a name and a value"),
            (&["--unchanged", "same"], "“same” isn’t a page"),
            (&["--loud"], "no option “--loud”"),
            (&["yarn"], "“yarn” isn’t a page"),
        ] {
            let why = with(more).unwrap_err();
            assert!(why.contains(problem), "{why}");
        }
        assert!(
            typed(&["lab", "fix", "--before", "a"])
                .unwrap_err()
                .contains("--before and --after")
        );
        assert!(typed(&["lab"]).unwrap_err().contains("a name"));
        assert!(typed(&["lab", "../fix"]).unwrap_err().contains("can’t be the name"));
    }
}
