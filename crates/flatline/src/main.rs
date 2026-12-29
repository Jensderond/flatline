//! `flatline` opens the window and `flatline web` shows it in the browser. The other commands print an answer: `ask.rs`.

mod ask;
mod awake;
mod live;
mod local;
mod pins;
mod print;
mod skill;
#[cfg(target_os = "macos")]
mod update;
#[cfg(not(target_os = "macos"))]
#[path = "update/elsewhere.rs"]
mod update;
mod web;

use std::process::ExitCode;

const USAGE: &str = "\
Shows what made a page of a local DDEV site slow.

Usage:
  flatline                                     open the window
  flatline web [--port <port>] [--no-open]     show the same in your browser
  flatline requests <project> [page]           list the last requests, with their trace IDs
  flatline inspect <project> [request]         print the findings of one request
  flatline compare <project> <before> [after]  print what got better or worse
  flatline skill [--install]                   print how a coding agent can use Flatline
  flatline --help | --version

web       Only this Mac can reach it, at http://127.0.0.1:4170 or the port you choose.
          --no-open starts it without opening the browser.
requests  With a page only the loads of that page, and the time in the middle.
          --last 5     at most the last 5
          --ids        only their trace IDs, as compare takes them. Of a page without a ? only
                       the loads without one
          --json       for scripts
inspect   The request is a trace ID or a page, of which it takes the newest load. Without one: the
          last page that anyone loaded.
          --findings   leave out the trace
          --prompt 1   print only the prompt for finding 1, ready for Claude Code
          --json       everything Flatline knows. With --findings a much shorter version
compare   Before and after are trace IDs. Give several loads as id,id,id to compare those in the
          middle. Before can also be the word pinned. Without after: the newest load of that page.
          --json       for scripts
skill     --install puts it in ~/.claude/skills/flatline, where Claude Code finds it.

A page is /path, host/path or a whole address. Quote it for the shell when it has a ? or &.";

const SKILL_USAGE: &str = "\
Tells a coding agent how to find what is slow with Flatline, and how to check a fix.

  flatline skill             print it
  flatline skill --install   write it to ~/.claude/skills/flatline/SKILL.md, for Claude Code

Installing replaces an earlier version of this skill, also when you changed something in it. It
doesn’t touch another skill in that place. After that, ./install.sh of Flatline keeps it up to
date, and ./install.sh --uninstall removes it.";

const TRY_HELP: &str = "`flatline --help` shows what you can type.";

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    Version,
    Window,
    Web(web::Options),
    Requests(ask::Requests),
    Inspect(ask::Inspect),
    Compare(ask::Compare),
    /// Whether to install it.
    Skill(bool),
    SkillHelp,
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
            eprintln!("flatline: {message}\n{TRY_HELP}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Help => {
            print::to_stdout(USAGE);
            Ok(())
        }
        Command::SkillHelp => {
            print::to_stdout(SKILL_USAGE);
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
        Command::Skill(false) => {
            print::to_stdout(skill::TEXT.trim_end());
            Ok(())
        }
        Command::Skill(true) => skill::install().map(|output| print::to_stdout(&output)),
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
        let is_skill = words.first().is_some_and(|word| word == "skill");
        return Ok(if is_skill { Command::SkillHelp } else { Command::Help });
    }
    match words.split_first().map(|(first, rest)| (first.as_str(), rest)) {
        None => Ok(Command::Window),
        Some(("--version" | "-V", [])) => Ok(Command::Version),
        Some(("web", rest)) => read_web_options(rest).map(Command::Web),
        Some(("requests", rest)) => read_requests(rest).map(Command::Requests),
        Some(("inspect", rest)) => read_inspect(rest).map(Command::Inspect),
        Some(("compare", rest)) => read_compare(rest).map(Command::Compare),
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
    let mut words = words.to_vec();
    let Some(at) = words.iter().position(|word| word == option) else {
        return Ok((None, words));
    };
    let number = words.get(at + 1).and_then(|number| number.parse().ok());
    let number = number.filter(|number| *number > 0).ok_or(problem)?;
    words.drain(at..=at + 1);
    if words.iter().any(|word| word == option) {
        return Err(format!("{option} is there twice."));
    }
    Ok((Some(number), words))
}

fn is_trace_id(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn needs_project(command: &str) -> String {
    format!("{command} needs the name of a running project, as in `flatline {command} my-site`.")
}

fn read_requests(words: &[String]) -> Result<ask::Requests, String> {
    let (last, words) = take_number(words, "--last", "--last needs a number, as in --last 5.")?;
    let (options, rest) = sort("requests", &words, &["--json", "--ids", "--last"])?;
    let (project, page) = match rest[..] {
        [] => return Err(needs_project("requests")),
        [project] => (project, None),
        [project, page] => {
            let read = ask::Page::read(page);
            let read = read.ok_or_else(|| format!("“{page}” isn’t a page: that is /path, host/path or an address."))?;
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
    let (options, rest) = sort("compare", words, &["--json"])?;
    let side = |word: &str| {
        let ids: Vec<String> = word.split(',').filter(|id| !id.is_empty()).map(str::to_owned).collect();
        if ids.is_empty() || !ids.iter().all(|id| is_trace_id(id)) {
            return Err(format!(
                "“{word}” isn’t a trace ID. `flatline requests {}` lists them.",
                rest[0]
            ));
        }
        Ok(ask::Side::Traces(ids))
    };
    let (before, after) = match rest[..] {
        [] => return Err(needs_project("compare")),
        [_] => {
            return Err("compare needs the trace ID of the request before the change, or the word pinned.".to_owned());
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
    Ok(ask::Compare {
        project: rest[0].to_owned(),
        before,
        after,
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
        for help in ["--help", "-h", "web --help", "inspect -h"] {
            assert_eq!(typed(help), Ok(Command::Help), "{help}");
        }
        assert_eq!(typed("skill --help"), Ok(Command::SkillHelp));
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
                json: false,
            };
            assert_eq!(typed(line), Ok(Command::Compare(compared)), "{line}");
        }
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
            ("skill --remove", "“--remove”"),
        ] {
            let message = typed(line).expect_err(line);
            assert!(message.contains(part), "{line}: {message}");
        }
    }
}
