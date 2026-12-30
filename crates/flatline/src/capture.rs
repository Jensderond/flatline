//! The command `capture`: loads pages with two versions of the code in turns, and compares them. What else the computer does
//! then slows down both sides.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::net::ToSocketAddrs as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flatline_core::texts::{counted, time};
use flatline_core::{Jaeger, Load, Request, SavedPage, SavedSet, Sets, Site, limits};
use serde_json::json;

use crate::ask::{self, Compare, Page, Pair};
use crate::pages::{self, LeftOut, SetPair, in_parallel};
use crate::print::pages as print;
use crate::versions::{self, Side, Versions, shell};

pub const LOADS: usize = 3;
/// The first loads after a switch fill caches. With one, the first that counts is often still slower.
pub const WARM: usize = 3;
/// Files that change on a Mac reach the container a little later.
pub const WAIT: usize = 3;

#[derive(Debug, PartialEq)]
pub struct Asked {
    pub project: String,
    pub name: String,
    pub before: String,
    pub after: String,
    /// None: those that Jaeger has.
    pub pages: Vec<Page>,
    /// A file with one page on each line.
    pub urls: Option<PathBuf>,
    /// One that the change doesn't touch.
    pub unchanged: Option<Page>,
    pub rounds: usize,
    pub loads: usize,
    pub warm: usize,
    pub wait: usize,
    pub headers: Vec<String>,
    pub before_each: Option<String>,
    pub check: Option<String>,
    pub replace: bool,
    pub json: bool,
}

pub fn run(asked: &Asked) -> Result<String, String> {
    let (project, jaeger) = ask::open(&asked.project)?;
    if let Some(problem) = project.problem() {
        return Err(ask::notice(problem, Some(&project)));
    }
    let sets = Sets::of_user().ok_or("without a home folder nothing can be saved.")?;
    let names = Side::BOTH.map(|side| format!("{}-{}", asked.name, side.name()));
    if let Some(name) = names.iter().find(|name| sets.exists(&project.name, name))
        && !asked.replace
    {
        return Err(format!(
            "there is a set {name} already. Choose another name, or add --replace."
        ));
    }
    let site = project
        .url
        .as_deref()
        .ok_or("DDEV doesn’t say what the address of this project is.")?;
    if let Some(why) = [&asked.before, &asked.after]
        .into_iter()
        .find_map(|command| versions::refuse(command))
    {
        return Err(why);
    }
    let headers = headers(&asked.headers)?;
    let addresses = addresses(asked, &jaeger, site)?;
    for address in &addresses {
        is_on_this_computer(address)?;
    }

    if !project.root.is_dir() {
        return Err(format!(
            "the folder of {} can’t be found, and the commands have to run there.",
            project.name
        ));
    }

    let unchanged = asked.unchanged.as_ref().map(|page| page.address(site));
    stop_on_interrupt();
    let mut work = Work {
        asked,
        jaeger: &jaeger,
        site: project.site(),
        root: &project.root,
        headers,
        pages: addresses
            .iter()
            .map(|address| Measured {
                unchanged: Some(address) == unchanged.as_ref(),
                ..Measured::new(address)
            })
            .collect(),
        // Without a name on the disk, so that nothing is left of it, however this ends.
        traces: tempfile::tempfile().map_err(|error| format!("no temporary file can be made: {error}"))?,
        rounds: 0,
    };
    let mut versions = Versions::new(&asked.before, &asked.after, &project.root, &STOPPED);
    versions.check = asked.check.as_deref();
    versions.wait = Duration::from_secs(asked.wait as u64);
    let is_git = [&asked.before, &asked.after]
        .into_iter()
        .any(|command| versions::switches_branch(command));
    let along = is_git.then(|| versions::uncommitted(&project.root)).flatten();
    if let Some(warning) = &along {
        say(warning);
    }
    say(&work.plan());
    let (rounds, result) = versions.take_turns(asked.rounds, |round, side, is_new| work.turn(round, side, is_new));
    work.rounds = rounds;
    // Before anything else can fail, and said at once: this matters more than any figure.
    let ends = versions.end();
    if let Err(problem) = &ends {
        say(problem);
    }
    let Err(why) = result else {
        let answer = work.save(&sets, &project.name, &names).and_then(|left_out| {
            let mut notes: Vec<String> = versions.checked().into_iter().chain(along).collect();
            notes.extend(work.lost());
            answer(asked, &names, left_out, notes)
        });
        let (text, problem) = conclude(answer, ends);
        return match problem {
            None => Ok(text.unwrap_or_default()),
            Some(problem) => {
                if let Some(text) = text {
                    crate::print::to_stdout(&text);
                }
                Err(problem)
            }
        };
    };
    let ends = match ends {
        // It says the same as why this ended.
        Err(problem) if problem.ends_with(why.as_str()) => "Look which version your site is on now.".to_owned(),
        Ok(said) | Err(said) => said,
    };
    if work.rounds == 0 {
        return Err(format!("{why}\nNothing is saved. {ends}"));
    }
    let names = partial_names(&asked.name, |name| sets.exists(&project.name, name));
    let kept = match work.save(&sets, &project.name, &names) {
        Ok(_) => format!(
            "The first {} saved: flatline compare {} {} {}",
            if work.rounds == 1 {
                "round is".to_owned()
            } else {
                format!("{} rounds are", work.rounds)
            },
            project.name,
            names[0],
            names[1]
        ),
        Err(problem) => format!("Nothing could be saved: {problem}"),
    };
    Err(format!("{why}\n{kept}\n{ends}"))
}

/// What to print, and what went wrong. The figures are right when only the last switch failed, but it is no success.
fn conclude(answer: Result<String, String>, ends: Result<String, String>) -> (Option<String>, Option<String>) {
    match (answer, ends) {
        (Ok(text), ends) => (Some(text), ends.err()),
        (Err(why), Ok(_)) => (None, Some(why)),
        (Err(why), Err(problem)) => (None, Some(format!("{why}\n{problem}"))),
    }
}

/// Names that are still free, so that earlier work stays.
fn partial_names(name: &str, exists: impl Fn(&str) -> bool) -> [String; 2] {
    let names = |number: usize| {
        let number = if number == 1 {
            String::new()
        } else {
            format!("-{number}")
        };
        Side::BOTH.map(|side| format!("{name}-partial{number}-{}", side.name()))
    };
    let free = (1..1000)
        .map(names)
        .find(|names| !names.iter().any(|name| exists(name)));
    free.unwrap_or_else(|| names(1))
}

fn answer(
    asked: &Asked,
    names: &[String; 2],
    left_out: Vec<LeftOut>,
    mut notes: Vec<String>,
) -> Result<String, String> {
    let set = |name: &String| ask::Side::Set(name.clone());
    let mut pair = pages::pair_of(&Compare {
        project: asked.project.clone(),
        before: set(&names[0]),
        after: Some(set(&names[1])),
        page: None,
        json: asked.json,
    })?;
    pair.left_out.extend(left_out);
    notes.extend(asked.unchanged.as_ref().map(|page| unchanged(&pair, page)));
    if asked.json {
        let mut value = pair.json();
        value["notes"] = json!(notes);
        value["saved"] = json!(names);
        return ask::to_json(&value);
    }
    let mut text = print::comparison(&pair);
    for note in notes {
        text.push_str(&format!("\n\n{note}"));
    }
    text.push_str(&format!(
        "\n\nSaved. To see this again: flatline compare {} {} {}",
        asked.project, names[0], names[1]
    ));
    Ok(text)
}

fn asked_rounds(page: &Pair) -> usize {
    page.rounds().map_or(0, |rounds| rounds.ratios.len())
}

/// What became of the page that the change doesn't touch.
fn unchanged(pair: &SetPair, page: &Page) -> String {
    let one = match pages::only(pair, page) {
        Ok(one) => one,
        Err(why) => return why,
    };
    use flatline_core::Verdict::{Faster, Slower};
    let name = page.name();
    if matches!(one.result.verdict, Faster | Slower) {
        format!(
            "Careful: {name} shouldn’t change, but it is {} in every round. So something else differs between the two sides too, and a difference like that on other pages says nothing.",
            one.result.headline
        )
    } else if asked_rounds(one) < limits::ROUNDS {
        format!("{name} shouldn’t change, but this is too few rounds to tell.")
    } else {
        format!("{name}, which shouldn’t change, has no clear difference.")
    }
}

// ---------------------------------------------------------------- which pages

fn addresses(asked: &Asked, jaeger: &Jaeger, site: &str) -> Result<Vec<String>, String> {
    let mut pages = asked.pages.clone();
    if let Some(file) = &asked.urls {
        let text =
            std::fs::read_to_string(file).map_err(|error| format!("{} can’t be read: {error}", file.display()))?;
        pages.extend(pages_in(&text)?);
    }
    if pages.is_empty() {
        for loads in pages::newest(ask::finished(jaeger)?, &[], 1)? {
            let request = &loads[0].request;
            // A value that looks like a secret isn't in it, so that address can't be loaded.
            if request.query.as_deref().is_some_and(|query| query.contains("***")) {
                continue;
            }
            pages.extend(Page::read(&request.full_address()));
        }
    }
    pages.extend(asked.unchanged.clone());
    let mut addresses: Vec<String> = Vec::new();
    for page in pages {
        let address = page.address(site);
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    Ok(addresses)
}

/// `@file` stands for the lines of that file, so that a cookie stays out of the history of the shell.
fn headers(typed: &[String]) -> Result<Vec<String>, String> {
    let mut headers = Vec::new();
    for header in typed {
        let Some(file) = header.strip_prefix('@') else {
            headers.push(header.clone());
            continue;
        };
        let text = std::fs::read_to_string(file).map_err(|error| format!("{file} can’t be read: {error}"))?;
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        // Without its cookie it would measure the page to log in.
        if lines.is_empty() {
            return Err(format!("{file} has no header in it."));
        }
        for line in lines {
            if !line.contains(':') {
                return Err(format!(
                    "{file} needs a name and a value on each line, as in Cookie: a=1."
                ));
            }
            headers.push(line.to_owned());
        }
    }
    Ok(headers)
}

/// One on each line. What stands before it, such as a name, doesn't count.
fn pages_in(text: &str) -> Result<Vec<Page>, String> {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let pages = lines.map(|line| {
        let word = line.split_whitespace().next_back().unwrap_or(line);
        Page::read(word).ok_or_else(|| format!("“{word}” isn’t a page: that is /path, host/path or an address."))
    });
    let pages: Vec<Page> = pages.collect::<Result<_, _>>()?;
    if pages.is_empty() {
        return Err("there is no page in that file.".to_owned());
    }
    Ok(pages)
}

/// Loading a page dozens of times is only for a site on this computer. A header with a cookie doesn't leave it either.
fn is_on_this_computer(address: &str) -> Result<(), String> {
    let host = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = host.split(['/', '?', ':']).next().unwrap_or_default();
    let found = (host, 443)
        .to_socket_addrs()
        .map_err(|_| format!("{host} can’t be found."))?;
    let found: Vec<_> = found.collect();
    if !found.is_empty() && found.iter().all(|one| one.ip().is_loopback()) {
        Ok(())
    } else {
        Err(format!("{host} isn’t on this computer, so its pages aren’t loaded."))
    }
}

// ---------------------------------------------------------------- the work

struct Work<'a> {
    asked: &'a Asked,
    jaeger: &'a Jaeger,
    site: Site,
    /// The folder of the project.
    root: &'a Path,
    pages: Vec<Measured>,
    /// What Jaeger sent for each load. Of each page and side only one is kept, and which is only clear at the end.
    traces: File,
    headers: Vec<String>,
    /// How many are complete.
    rounds: usize,
}

/// One page.
struct Measured {
    address: String,
    loads: [Vec<One>; 2],
    /// Of each side: how many loads are lost, and why the last of them.
    lost: [usize; 2],
    problem: Option<String>,
    /// The change doesn't touch it, so it doesn't count in what is said about all pages.
    unchanged: bool,
}

struct One {
    load: Load,
    request: Request,
    /// Where its trace is in the file.
    start: u64,
    length: usize,
}

impl Measured {
    fn new(address: &str) -> Self {
        Self {
            address: address.to_owned(),
            loads: [Vec::new(), Vec::new()],
            lost: [0, 0],
            problem: None,
            unchanged: false,
        }
    }
}

/// A load whose trace is still to be read.
struct Waiting {
    page: usize,
    id: String,
}

/// Jaeger keeps the last 100 traces, and other pages may be open too.
const READ_AFTER: usize = 40;

impl Work<'_> {
    /// Said at the start, because this can take minutes.
    fn plan(&self) -> String {
        let asked = self.asked;
        // Both sides count, and each switch warms up. One switch for each round, and one to start with.
        let loads = self.pages.len() * (asked.rounds * 2 * asked.loads + (asked.rounds + 1) * asked.warm);
        format!(
            "{} in {}: {} in all.",
            counted(self.pages.len(), "page", "pages"),
            counted(asked.rounds, "round", "rounds"),
            counted(loads, "load", "loads")
        )
    }

    fn turn(&mut self, round: usize, side: Side, is_new: bool) -> Result<(), String> {
        if is_new {
            for _ in 0..self.asked.warm {
                for page in 0..self.pages.len() {
                    self.load(page, None, round, side)?;
                }
            }
        }
        self.block(round, side)
    }

    /// Loads that aren't in the figures.
    fn lost(&self) -> Vec<String> {
        let all = self.rounds * self.asked.loads;
        let of_page = |page: &Measured| {
            let [before, after] = page.lost;
            (before + after > 0).then(|| {
                format!(
                    "Of {} {before} of {all} loads before the change and {after} of {all} after it are left out: {} Each round compares as many loads of both sides.",
                    pages::name(&request_for(&page.address)),
                    page.problem.as_deref().unwrap_or_default()
                )
            })
        };
        self.pages.iter().filter_map(of_page).collect()
    }

    fn block(&mut self, round: usize, side: Side) -> Result<(), String> {
        let mut waiting = Vec::new();
        for _ in 0..self.asked.loads {
            for page in 0..self.pages.len() {
                let id = new_id()?;
                self.load(page, Some(&id), round, side)?;
                waiting.push(Waiting { page, id });
                if waiting.len() >= READ_AFTER {
                    self.read(&mut waiting, round, side)?;
                }
            }
        }
        self.read(&mut waiting, round, side)?;

        let of_round = |page: &Measured| -> Option<f64> {
            let loads = page.loads[side as usize]
                .iter()
                .filter(|one| one.load.round == Some(round));
            loads.map(|one| one.load.duration_ms).min_by(f64::total_cmp)
        };
        let mut times: Vec<f64> = self.pages.iter().filter_map(of_round).collect();
        times.sort_by(f64::total_cmp);
        let typical = times
            .get(times.len() / 2)
            .map(|ms| format!("the typical page {}", time(*ms)));
        say(&format!(
            "Round {} of {}, {}: {}{}",
            round + 1,
            self.asked.rounds,
            side.name(),
            typical.unwrap_or_else(|| "no trace could be read".to_owned()),
            busy()
                .map(|load| format!(", load of the computer {load}"))
                .unwrap_or_default()
        ));
        if times.is_empty() {
            return Err(
                "none of these loads is in Jaeger. Are these pages of this project, and does the add-on record them?"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Without an ID the add-on makes no trace of it.
    fn load(&self, page: usize, id: Option<&str>, round: usize, side: Side) -> Result<(), String> {
        let address = &self.pages[page].address;
        if let Some(command) = &self.asked.before_each {
            let result = shell(command, self.root, Some(address));
            is_stopped()?;
            result?;
        }
        let traceparent = match id {
            Some(id) => format!("traceparent: 00-{id}-{}-01", &id[..16]),
            None => {
                let id = new_id()?;
                format!("traceparent: 00-{id}-{}-00", &id[..16])
            }
        };
        let status = fetch(address, &traceparent, &self.headers)?;
        if (300..400).contains(&status) {
            return Err(format!(
                "{address} answers with {status}, which leads to another address. Give that one, or log in with --header 'Cookie: …'."
            ));
        }
        // Later on it is one odd load, which `lacks` names. That a page isn't there can be what someone wants to measure.
        if round == 0 && status >= 400 && ![404, 410].contains(&status) {
            return Err(format!(
                "{address} answers with status {status} {} the change, so this would measure an error page. If it needs a login: --header 'Cookie: …'.",
                side.name()
            ));
        }
        Ok(())
    }

    fn read(&mut self, waiting: &mut Vec<Waiting>, round: usize, side: Side) -> Result<(), String> {
        let read = in_parallel(waiting, |one| -> Result<(Load, Request, Vec<u8>), String> {
            let analysis = ask::analyse(self.jaeger, &self.site, &one.id, None)?;
            if let Some(why) = ask::unusable(&analysis) {
                return Err(format!("{why}."));
            }
            let json = self.jaeger.trace(&one.id).map_err(|error| error.to_string())?;
            let json = json.ok_or("Jaeger has just forgotten it.")?;
            let load = Load {
                round: Some(round),
                ..Load::of(&analysis)
            };
            Ok((load, analysis.request, json))
        });
        is_stopped()?;
        for (one, result) in std::mem::take(waiting).into_iter().zip(read) {
            let page = &mut self.pages[one.page];
            match result {
                Err(why) => {
                    page.problem = Some(why);
                    page.lost[side as usize] += 1;
                }
                Ok((load, request, json)) => {
                    let start = self.traces.seek(SeekFrom::End(0)).map_err(|error| error.to_string())?;
                    self.traces
                        .write_all(&json)
                        .map_err(|error| format!("a trace can’t be kept: {error}"))?;
                    page.loads[side as usize].push(One {
                        load,
                        request,
                        start,
                        length: json.len(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Both sides, as far as the rounds are complete. Returns the pages that aren't in them.
    fn save(&mut self, sets: &Sets, project: &str, names: &[String; 2]) -> Result<Vec<LeftOut>, String> {
        let rounds = self.rounds;
        let mut left_out = Vec::new();
        let mut saved: [Vec<SavedPage>; 2] = [Vec::new(), Vec::new()];
        for page in &mut self.pages {
            for loads in &mut page.loads {
                loads.retain(|one| one.load.round.is_some_and(|round| round < rounds));
            }
            if let Some(why) = page.lacks(rounds) {
                let known = page.loads.iter().flatten().next();
                left_out.push(LeftOut {
                    request: known.map_or_else(|| request_for(&page.address), |one| one.request.clone()),
                    why,
                });
                continue;
            }
            for (loads, saved) in page.loads.iter_mut().zip(&mut saved) {
                loads.sort_by(|a, b| a.load.duration_ms.total_cmp(&b.load.duration_ms));
                let middle = &loads[(loads.len() - 1) / 2];
                let mut json = vec![0; middle.length];
                let read = self.traces.seek(SeekFrom::Start(middle.start));
                read.and_then(|_| self.traces.read_exact(&mut json))
                    .map_err(|error| error.to_string())?;
                let newest = loads.iter().map(|one| one.request.started_at_ms).max().unwrap_or(0);
                let figures = loads.iter().map(|one| one.load.clone()).collect();
                let mut one = SavedPage::new(figures, newest, &json).map_err(|error| error.to_string())?;
                one.unchanged = page.unchanged;
                saved.push(one);
            }
        }
        if saved[0].is_empty() {
            return Err(match left_out.first() {
                Some(one) => format!(
                    "no page has loads of both sides in every round. The first, {}: {}",
                    one.page(),
                    one.why
                ),
                None => "there is no load to save.".to_owned(),
            });
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        for (name, pages) in names.iter().zip(saved) {
            let set = SavedSet {
                name: name.clone(),
                site: self.site.clone(),
                saved_at_ms: now.as_millis() as u64,
                pages,
            };
            sets.save(project, &set).map_err(|error| error.to_string())?;
        }
        Ok(left_out)
    }
}

/// To name a page of which no trace was read.
fn request_for(address: &str) -> Request {
    let address = address.split_once("://").map_or(address, |(_, rest)| rest);
    let (place, query) = address
        .split_once('?')
        .map_or((address, None), |(place, query)| (place, Some(query)));
    let (host, path) = place.split_once('/').unwrap_or((place, ""));
    Request {
        trace_id: String::new(),
        method: "GET".to_owned(),
        host: host.split(':').next().map(str::to_owned),
        path: format!("/{path}"),
        query: query.map(str::to_owned),
        status: None,
        started_at_ms: 0,
        page_load: true,
        partial: true,
    }
}

impl Measured {
    /// Why it can't be compared, if so.
    fn lacks(&self, rounds: usize) -> Option<String> {
        for (side, loads) in Side::BOTH.into_iter().zip(&self.loads) {
            let is_missing = |round: &usize| !loads.iter().any(|one| one.load.round == Some(*round));
            if let Some(round) = (0..rounds).find(is_missing) {
                let why = self.problem.as_deref().unwrap_or("it wasn’t loaded.");
                return Some(format!(
                    "round {} has no load of it {} the change: {why}",
                    round + 1,
                    side.name()
                ));
            }
            let first = loads.first()?.request.status;
            if let Some(other) = loads.iter().find(|one| one.request.status != first) {
                let status = |status: Option<u16>| status.map_or("no status".to_owned(), |status| status.to_string());
                return Some(format!(
                    "{} the change it answered with {}, and also with {}.",
                    side.name(),
                    status(first),
                    status(other.request.status)
                ));
            }
        }
        None
    }
}

// ---------------------------------------------------------------- programs

/// Asks for the page and returns the status of the answer.
fn fetch(address: &str, traceparent: &str, headers: &[String]) -> Result<u16, String> {
    // Over its input and not as arguments: other users can read those, and a header can hold a cookie.
    let mut curl = Command::new("/usr/bin/curl");
    curl.args(["--disable", "--config", "-"]);
    curl.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let failed = |error: std::io::Error| format!("curl can’t be run: {error}");
    let mut child = curl.spawn().map_err(failed)?;
    if let Some(mut input) = child.stdin.take() {
        input
            .write_all(settings(address, traceparent, headers).as_bytes())
            .map_err(failed)?;
    }
    let output = child.wait_with_output().map_err(failed)?;
    is_stopped()?;
    if !output.status.success() {
        return Err(format!(
            "{address} can’t be loaded: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let status = String::from_utf8_lossy(&output.stdout).trim().parse();
    status.map_err(|_| format!("{address} gave no status."))
}

fn settings(address: &str, traceparent: &str, headers: &[String]) -> String {
    // The certificate of DDEV isn't always known. This is a site on this computer, so no proxy may see it either.
    let mut text =
        "silent\nshow-error\ninsecure\nnoproxy = \"*\"\ngloboff\noutput = \"/dev/null\"\nwrite-out = \"%{http_code}\"\nmax-time = 120\n"
            .to_owned();
    let mut add = |name: &str, value: &str| {
        let value = value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace(['\n', '\r'], " ");
        text.push_str(&format!("{name} = \"{value}\"\n"));
    };
    add("url", address);
    add("header", traceparent);
    for header in headers {
        add("header", header);
    }
    text
}

/// 32 random hexadecimal digits.
fn new_id() -> Result<String, String> {
    let mut bytes = [0_u8; 16];
    let read = File::open("/dev/urandom").and_then(|mut random| random.read_exact(&mut bytes));
    read.map_err(|error| error.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// How many programs want a processor, on average over the last minute.
fn busy() -> Option<String> {
    let output = Command::new("/usr/sbin/sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    text.split_whitespace().nth(1).map(str::to_owned)
}

// ---------------------------------------------------------------- Ctrl-C

static STOPPED: AtomicBool = AtomicBool::new(false);

/// The site has to end on the version after the change, and complete rounds are worth keeping: also when the terminal is
/// closed, or a script has waited long enough. Those signals can come more than once, so only a second Ctrl-C ends at once.
fn stop_on_interrupt() {
    use tokio::signal::unix::{SignalKind, signal};
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let Ok(runtime) = runtime else { return };
    std::thread::spawn(move || {
        runtime.block_on(async {
            let kinds = [SignalKind::interrupt(), SignalKind::terminate(), SignalKind::hangup()];
            let [Ok(mut interrupt), Ok(mut terminate), Ok(mut hangup)] = kinds.map(signal) else {
                return;
            };
            let mut by_hand = 0;
            loop {
                tokio::select! {
                    _ = interrupt.recv() => by_hand += 1,
                    _ = terminate.recv() => {}
                    _ = hangup.recv() => {}
                }
                if by_hand > 1 {
                    if let Some(command) = versions::running() {
                        say(&format!(
                            "Ended. “{command}” still runs and goes on by itself. Wait for it before you switch the site yourself."
                        ));
                    } else {
                        say("Ended. Look which version your site is on.");
                    }
                    std::process::exit(130);
                }
                if !STOPPED.swap(true, Ordering::Relaxed) {
                    say("\nStopping: first the command or page that is busy, and then the switch to the version after the change. Ctrl-C again ends Flatline at once: the site then stays on the version it has, and a command that runs goes on.");
                }
            }
        });
    });
}

/// While it works. That nobody reads it any more, as with `| head`, is no reason to leave the site halfway.
fn say(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

fn is_stopped() -> Result<(), String> {
    if STOPPED.load(Ordering::Relaxed) {
        Err("stopped.".to_owned())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_file_with_pages() {
        let pages =
            pages_in("# the busiest\n\n/news\nhome https://www.shop.ddev.site/?a=1\nshop.ddev.site/x\n").unwrap();
        let addresses: Vec<String> = pages
            .iter()
            .map(|page| page.address("https://shop.ddev.site/"))
            .collect();
        let expected = [
            "https://shop.ddev.site/news",
            "https://www.shop.ddev.site/?a=1",
            "https://shop.ddev.site/x",
        ];
        assert_eq!(addresses, expected);
        assert_eq!(
            pages[0].address("https://shop.ddev.site:8443"),
            "https://shop.ddev.site:8443/news"
        );
        assert_eq!(
            pages[2].address("https://a.ddev.site:8443"),
            "https://shop.ddev.site:8443/x"
        );
        assert!(pages_in("nothing").unwrap_err().contains("“nothing”"));
        assert!(pages_in("# none\n").is_err());
    }

    #[test]
    fn only_loads_what_is_on_this_computer() {
        assert_eq!(is_on_this_computer("https://localhost:8443/news"), Ok(()));
        assert_eq!(is_on_this_computer("http://127.0.0.1?a=1"), Ok(()));
        assert!(
            is_on_this_computer("https://192.0.2.1/news")
                .unwrap_err()
                .contains("192.0.2.1 isn’t on this computer")
        );
    }

    #[test]
    fn a_header_can_add_no_setting() {
        let text = settings(
            "https://a.test/\"b",
            "traceparent: x",
            &["Cookie: a=\"1\\\"\noutput = \"/x\"".to_owned()],
        );
        assert_eq!(text.lines().filter(|line| line.starts_with("output")).count(), 1);
        assert!(text.contains("url = \"https://a.test/\\\"b\"\n"), "{text}");
        assert!(
            text.contains("header = \"Cookie: a=\\\"1\\\\\\\" output = \\\"/x\\\"\"\n"),
            "{text}"
        );
    }

    #[test]
    fn earlier_partial_work_stays() {
        assert_eq!(
            partial_names("fix", |_| false),
            ["fix-partial-before", "fix-partial-after"]
        );
        let there = |name: &str| ["fix-partial-after", "fix-partial-2-before"].contains(&name);
        assert_eq!(
            partial_names("fix", there),
            ["fix-partial-3-before", "fix-partial-3-after"]
        );
        assert!(Sets::is_name(&partial_names(&"a".repeat(40), |_| false)[0]));
    }

    #[test]
    fn a_page_needs_loads_of_both_sides_in_every_round() {
        let one = |round: usize, status: u16| One {
            load: Load {
                trace_id: "a1".to_owned(),
                duration_ms: 10.0,
                queries: 0,
                schema_queries: 0,
                templates: None,
                files: None,
                started_at_ms: Some(1),
                round: Some(round),
            },
            request: Request {
                status: Some(status),
                ..request_for("https://shop.ddev.site:8443/news?page=2")
            },
            start: 0,
            length: 0,
        };
        let page = |before: Vec<One>, after: Vec<One>| Measured {
            loads: [before, after],
            ..Measured::new("https://shop.ddev.site/news")
        };
        assert_eq!(
            page(vec![one(0, 200), one(1, 200)], vec![one(0, 500), one(1, 500)]).lacks(2),
            None
        );
        let why = page(vec![one(0, 200), one(1, 200)], vec![one(0, 200)])
            .lacks(2)
            .unwrap();
        assert!(why.starts_with("round 2 has no load of it after the change"), "{why}");
        let why = page(vec![one(0, 200), one(1, 500)], vec![one(0, 200), one(1, 200)])
            .lacks(2)
            .unwrap();
        assert!(why.contains("200, and also with 500"), "{why}");
        assert!(page(Vec::new(), Vec::new()).lacks(1).is_some());
        assert_eq!(
            pages::name(&request_for("https://shop.ddev.site:8443/news?page=2")),
            "shop.ddev.site/news?page=2"
        );
    }

    #[test]
    fn reads_headers_from_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("headers");
        std::fs::write(&file, "Cookie: a=1\n\nX-A: b\n").unwrap();
        let typed = [format!("@{}", file.display()), "X-B: c".to_owned()];
        assert_eq!(headers(&typed).unwrap(), ["Cookie: a=1", "X-A: b", "X-B: c"]);
        std::fs::write(&file, "secret").unwrap();
        // The text of the file isn't in the message.
        assert!(!headers(&typed).unwrap_err().contains("secret"));
        assert!(headers(&["@/none".to_owned()]).unwrap_err().contains("can’t be read"));
        std::fs::write(&file, "\n \n").unwrap();
        assert!(headers(&typed).unwrap_err().contains("has no header"));
    }

    #[test]
    fn a_failed_last_switch_is_no_success() {
        let (ok, wrong) = (|text: &str| Ok(text.to_owned()), |text: &str| Err(text.to_owned()));
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(conclude(ok("figures"), ok("on after")), (some("figures"), None));
        assert_eq!(conclude(ok("figures"), wrong("look")), (some("figures"), some("look")));
        assert_eq!(conclude(wrong("disk full"), ok("on after")), (None, some("disk full")));
        assert_eq!(
            conclude(wrong("disk full"), wrong("look")),
            (None, some("disk full\nlook"))
        );
    }
}
