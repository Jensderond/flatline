//! The command `functions`: which PHP functions take the time of a page, or of all pages together.

use flatline_core::{Functions, Project, Trace, functions, limits};
use serde_json::json;

use crate::ask::{self, Page, same_page_or};
use crate::pages::{self, in_parallel, name};
use crate::print;

#[derive(Debug, PartialEq)]
pub struct Asked {
    pub project: String,
    pub which: Which,
    pub json: bool,
}

#[derive(Debug, PartialEq)]
pub enum Which {
    /// At most so many of the newest loads.
    Page(Page, usize),
    /// The same of every page.
    AllPages(usize),
    Traces(Vec<String>),
}

/// How to turn sampling on or off. An add-on from before version 1.2.0 has no command for it.
pub struct Switch {
    pub on: String,
    pub off: String,
}

impl Switch {
    fn of(project: &Project) -> Self {
        let command = std::fs::read_to_string(project.root.join(".ddev/commands/host/apm")).unwrap_or_default();
        if command.contains("apply_functions") {
            Self {
                on: "ddev apm functions on".to_owned(),
                off: "ddev apm functions off".to_owned(),
            }
        } else {
            const SET: &str = "ddev dotenv set .ddev/.env.web.otel-apm --otel-php-inferred-spans-enabled";
            Self {
                on: format!("{SET}=true --otel-php-inferred-spans-sampling-interval=10ms\n  ddev restart"),
                off: format!("{SET}=false\n  ddev restart"),
            }
        }
    }
}

pub fn answer(asked: &Asked) -> Result<String, String> {
    let (project, jaeger) = ask::open(&asked.project)?;
    let switch = Switch::of(&project);
    let found = ask::finished(&jaeger)?;
    let loads: Vec<(String, Option<u64>)> = match &asked.which {
        Which::Page(page, last) => {
            let mut groups = pages::newest(found, std::slice::from_ref(page), *last)?;
            // A form that is sent to its own page.
            if groups.len() > 1 && groups.iter().any(|group| group[0].request.method == "GET") {
                groups.retain(|group| group[0].request.method == "GET");
            }
            if groups.len() > 1 {
                let names: Vec<String> = groups.iter().map(|group| name(&group[0].request)).collect();
                return Err(format!(
                    "{} can be: {}. Type one of those.",
                    page.name(),
                    names.join(", ")
                ));
            }
            let loads = groups.pop().unwrap_or_default().into_iter();
            loads
                .map(|one| (one.request.trace_id, Some(one.request.started_at_ms)))
                .collect()
        }
        Which::AllPages(last) => {
            let groups = pages::newest(found, &[], *last)?;
            let loads = groups.into_iter().flatten();
            loads
                .map(|one| (one.request.trace_id, Some(one.request.started_at_ms)))
                .collect()
        }
        Which::Traces(ids) => {
            let started = |id: &str| {
                found
                    .iter()
                    .find(|one| one.request.trace_id == id)
                    .map(|one| one.request.started_at_ms)
            };
            let mut each: Vec<&String> = Vec::new();
            for id in ids {
                if !each.contains(&id) {
                    each.push(id);
                }
            }
            each.into_iter().map(|id| (id.clone(), started(id))).collect()
        }
    };
    let read = in_parallel(&loads, |(id, started)| ask::trace(&jaeger, id, *started));
    let asked_for = read.len();
    let traces: Vec<Trace> = match &asked.which {
        // One load that is too large says nothing about the others.
        Which::Page(..) | Which::AllPages(_) if read.iter().any(Result::is_ok) => read.into_iter().flatten().collect(),
        _ => read.into_iter().collect::<Result<_, String>>()?,
    };
    let request = traces.first().ok_or("there are no loads.")?.request();
    let is_whole_site = matches!(asked.which, Which::AllPages(_));
    for trace in traces.iter().filter(|_| !is_whole_site) {
        same_page_or(&request, &trace.request())?;
    }
    let mut found = functions(&traces).ok_or_else(|| not_sampled(&traces, &switch))?;
    found.lost += asked_for - traces.len();
    let page = (!is_whole_site).then(|| name(&request));
    if asked.json {
        ask::to_json(&json!({ "project": asked.project, "page": page, "functions": found }))
    } else {
        Ok(print::functions::text(
            page.as_deref().unwrap_or("All pages"),
            &found,
            &switch.off,
        ))
    }
}

fn not_sampled(loads: &[Trace], switch: &Switch) -> String {
    if !loads.iter().any(Trace::is_complete) {
        return "the traces of these loads are incomplete. Load the page again. If that keeps happening, set the time between two samples to 10 ms: flatline functions --help says how.".to_owned();
    }
    let quick = |load: &Trace| load.duration_ms() < limits::SAMPLED_FROM_MS;
    let quick = if loads.iter().all(quick) {
        " If it is on already, this page is too quick: a request has no samples in its first 30 ms or so."
    } else {
        ""
    };
    format!(
        "{} no samples of PHP functions. Turn sampling on in the folder of the project:\n  {}\nThen load the page 20 times and try again.{quick}",
        if loads.len() == 1 {
            "this load has"
        } else {
            "these loads have"
        },
        switch.on
    )
}

/// What to know before trusting the figures.
pub fn notes(found: &Functions) -> Vec<String> {
    let mut notes = Vec::new();
    if found.lost > 0 {
        notes.push(format!(
            "{} of the {} loads aren’t in these figures: they have no samples, or a part of their data is missing.",
            found.lost,
            found.lost + found.loads
        ));
    }
    // It is never exactly the time that was set.
    if found.interval_ms < limits::USUAL_INTERVAL_MS * 0.8 {
        notes.push(format!(
            "The samples are about {:.0} ms apart. Below 10 ms the add-on loses a part of the traces: set it to 10 ms.",
            found.interval_ms
        ));
    }
    if found.pages > 1 {
        notes.push("Each load counts as much, so load all pages about as often. For one page: flatline functions <project> <page>.".to_owned());
    }
    if found.loads < limits::SAMPLED_LOADS {
        notes.push(format!(
            "With {} the small ones are a guess. Load the page {} times or more.",
            if found.loads == 1 {
                "1 load".to_owned()
            } else {
                format!("{} loads", found.loads)
            },
            limits::SAMPLED_LOADS
        ));
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_switch_that_this_add_on_has() {
        let folder = tempfile::tempdir().unwrap();
        let mut project = Project::absent("lab");
        project.root = folder.path().to_owned();
        assert!(Switch::of(&project).on.contains("ddev restart"));
        let commands = folder.path().join(".ddev/commands/host");
        std::fs::create_dir_all(&commands).unwrap();
        std::fs::write(commands.join("apm"), "apply_insights() {\n").unwrap();
        assert!(Switch::of(&project).off.contains("ddev restart"));
        std::fs::write(commands.join("apm"), "apply_functions() {\n").unwrap();
        assert_eq!(Switch::of(&project).off, "ddev apm functions off");
    }
}
