//! The types of a finding: what was found, where, what it costs and the evidence for it.

use serde::{Deserialize, Serialize};

use crate::limits;
use crate::model::NOT_RECORDED;

/// Milliseconds since the start of the request.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub start_ms: f64,
    pub end_ms: f64,
}

impl Range {
    pub fn length(&self) -> f64 {
        self.end_ms - self.start_ms
    }

    /// Whether something that ran from `start_ms` to `end_ms` was at least partly within it.
    pub fn touches(&self, start_ms: f64, end_ms: f64) -> bool {
        start_ms <= self.end_ms && end_ms >= self.start_ms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Error,
    NPlusOne,
    DuplicateQuery,
    RepeatedQuery,
    SlowQuery,
    SlowTemplate,
    TemplateRenderedOften,
    ManyFileLookups,
    SlowHttpCall,
    FailedHttpCall,
    UnexplainedPhpTime,
    /// All questions about the structure of tables together. Only in development.
    SchemaLookups,
    /// Asks which tables there are. Not only in development.
    TableCheck,
    /// All templates of a page, for a file that isn't there.
    MissingFilePage,
    /// Much HTML. It has a size instead of a cost: how long the browser needs for it isn't in the trace.
    LargePage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// The same for the same problem in another request of the page.
    pub id: String,
    pub kind: Kind,
    /// What it is about: tables, a host, or an error message. Empty when the place says it all.
    pub subject: String,
    pub place: Place,
    pub count: usize,
    pub cost_ms: f64,
    /// The part of `count` and of the cost that is in the template of `place`: what to show in a group.
    pub count_in_place: usize,
    pub cost_in_place_ms: f64,
    /// Part of the request, from 0 to 1.
    pub share: f64,
    /// What a fix can save at most, when all else stays: what runs at the same time still takes its time. Zero for errors and for what only happens in development.
    pub max_gain_ms: f64,
    /// Only happens in a development setup.
    pub dev: bool,
    /// Asks for attention: a filled red tile.
    pub alarm: bool,
    pub ranges: Vec<Range>,
    /// Indexes in `Tree::spans`.
    pub spans: Vec<u32>,
    pub evidence: Evidence,
    pub why: String,
    /// `A fix saves at most …`, or empty.
    pub gain: String,
    /// The usual fix, one line for each step.
    pub fixes: Vec<String>,
    /// All of it as a prompt for Claude Code.
    pub prompt: String,
}

/// Where in the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Place {
    /// `others`: it also happens in this many other places; outside templates is one of those. `mostly`: a small
    /// part, less than `1 - limits::MOSTLY`, is elsewhere.
    Template {
        name: String,
        others: usize,
        mostly: bool,
    },
    OutsideTemplates,
    /// Templates aren't measured, so the place isn't known.
    Unknown,
    WholePage,
    /// After this piece of work.
    After {
        what: String,
    },
    /// A file and line.
    Code {
        location: String,
    },
}

impl Place {
    /// The template, if it is only that one.
    pub(crate) fn single_template(&self) -> Option<&str> {
        match self {
            Self::Template { name, others: 0, .. } => Some(name),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Evidence {
    Queries(Queries),
    Template(TemplateEvidence),
    Files(FileEvidence),
    Http(HttpEvidence),
    Error(ErrorEvidence),
    /// What ran before and after the stretch.
    Gap {
        before: String,
        after: String,
    },
    Page {
        bytes: u64,
    },
    MissingFile {
        path: String,
        renders: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queries {
    /// Most expensive first.
    pub statements: Vec<StatementRuns>,
    /// Not this page ran them, but a site that it calls.
    pub in_called_site: bool,
    /// How many of the runs were in a site that the page calls.
    pub runs_in_called_site: usize,
    /// Of a loop: how often it went round.
    pub rounds: usize,
    /// Of a loop: how long it ran, with the PHP work between the queries.
    pub loop_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatementRuns {
    /// As it was sent the first time.
    pub sql: String,
    /// With `?` for values, the same text as in `ddev apm analyze`.
    pub normalized: String,
    pub table: Option<String>,
    pub count: usize,
    pub total_ms: f64,
    pub slowest_ms: f64,
    /// Every run had exactly the same text, without placeholders.
    pub identical: bool,
    /// No run had placeholders, so the texts say whether two runs were the same.
    pub literal: bool,
}

impl StatementRuns {
    /// Without it nothing is known about the runs, not even whether they are of one statement.
    pub(crate) fn is_recorded(&self) -> bool {
        self.sql != NOT_RECORDED
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateEvidence {
    pub path: String,
    pub engine: String,
    /// `render`, `embed`, `macro` or `block`.
    pub part: String,
    /// The time in its own queries, which isn't in the cost.
    pub query_ms: f64,
    /// The own time of its slowest render, without those that share a span with others.
    pub slowest_ms: f64,
    /// The template's own time with its queries, HTTP calls and file lookups: `template.self_ms`.
    pub self_ms: f64,
    pub rendered_by: Vec<String>,
    pub renders: Vec<String>,
    /// The template that renders it most.
    #[serde(default)]
    pub mostly_by: Option<Caller>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Caller {
    pub template: String,
    /// How many of the renders it does. At least: with very many, not every render has its place recorded.
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEvidence {
    pub distinct_paths: usize,
    pub top_paths: Vec<PathLookups>,
    /// Most lookups first. `None` is outside templates.
    pub by_template: Vec<TemplateLookups>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathLookups {
    pub path: String,
    pub count: usize,
    /// How many of those read the file. The others only check it.
    #[serde(default)]
    pub reads: usize,
    pub ms: f64,
    pub template: Option<String>,
}

/// Files of the site that are read again and again in one request, and the template that looks them up most. Others can
/// read them too: how often each does isn't recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct Reread<'a> {
    /// `None`: code outside templates.
    pub template: Option<&'a str>,
    /// Those that were read more than once, the most read first.
    pub files: Vec<&'a PathLookups>,
    /// All reads of those files.
    pub reads: usize,
}

impl PathLookups {
    /// Whether no code of the site asks for it, but the framework or a package: their own files, caches, and templates.
    /// Also what is outside the project.
    pub(crate) fn is_of_framework(&self) -> bool {
        const OWN: [&str; 8] = [
            "vendor",
            "storage/runtime",
            "storage/framework",
            "storage/logs",
            "bootstrap/cache",
            "templates",
            "resources/views",
            "var/cache",
        ];
        let path = self.path.trim_start_matches("./");
        let is_in = |folder: &&str| {
            path.strip_prefix(*folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        path == "storage" || path.starts_with('/') || OWN.iter().any(is_in)
    }
}

impl FileEvidence {
    /// Files of the site that are read again although nothing says they changed, per template that looks them up
    /// most. The most reads first. At least: only the paths that are looked up most are recorded.
    pub fn rereads(&self) -> Vec<Reread<'_>> {
        let mut found: Vec<Reread> = Vec::new();
        for path in self
            .top_paths
            .iter()
            .filter(|path| path.reads > 1 && !path.is_of_framework())
        {
            let template = path.template.as_deref();
            match found.iter_mut().find(|known| known.template == template) {
                Some(known) => {
                    known.files.push(path);
                    known.reads += path.reads;
                }
                None => found.push(Reread {
                    template,
                    files: vec![path],
                    reads: path.reads,
                }),
            }
        }
        found.retain(|one| one.reads - one.files.len() >= limits::READ_AGAIN);
        for one in &mut found {
            one.files.sort_by_key(|path| std::cmp::Reverse(path.reads));
        }
        found.sort_by_key(|one| std::cmp::Reverse(one.reads));
        found
    }

    /// Whether most lookups of the paths that are known are of files that no code of the site asks for.
    pub(crate) fn is_mostly_framework(&self) -> bool {
        let count = |framework: bool| -> usize {
            let paths = self
                .top_paths
                .iter()
                .filter(|path| !framework || path.is_of_framework());
            paths.map(|path| path.count).sum()
        };
        let all = count(false);
        all > 0 && count(true) * 2 > all
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateLookups {
    pub template: Option<String>,
    pub count: usize,
    pub ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HttpEvidence {
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    /// Why it failed.
    pub error: Option<String>,
    pub slowest_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorEvidence {
    /// The class of the exception, or empty.
    pub exception: String,
    pub message: String,
    /// The calls that led to it, innermost first.
    pub stack: Vec<String>,
    /// The first file on the way that isn't of the framework or a package.
    pub origin: Option<String>,
    /// The query that failed.
    pub sql: Option<String>,
}

/// Findings of one template that renders in a loop. They have one cause and stand together under its name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub template: String,
    pub renders: usize,
    pub cost_ms: f64,
    pub share: f64,
    pub ranges: Vec<Range>,
    /// Indexes in `Analysis::findings`, in the order to show them.
    pub findings: Vec<usize>,
}
