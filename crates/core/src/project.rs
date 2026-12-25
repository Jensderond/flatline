//! A running DDEV project and what keeps it from being measured.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::site::{Framework, Site};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub root: PathBuf,
    /// The project type of DDEV, such as `craftcms`.
    pub project_type: String,
    /// Such as `8.4`. Empty when unknown.
    pub php: String,
    /// Where to open the site.
    pub url: Option<String>,
    /// The name of the project in Jaeger.
    pub service: String,
    /// The host name and port under which DDEV's router knows Jaeger. `None` while it isn't running.
    pub jaeger: Option<JaegerAddress>,
    pub addon: bool,
    pub tracing: bool,
    /// Templates and file lookups are measured too.
    pub insights: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JaegerAddress {
    pub host: String,
    pub http_port: u16,
    pub https_port: Option<u16>,
}

/// Why there is nothing to see, in the order in which to solve it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// Only in the browser: the page has lost the server it came from.
    ServerStopped,
    DockerOff,
    /// Docker runs, but doesn't answer.
    DockerSilent,
    NoProjects,
    /// The project that was open doesn't run any more.
    ProjectStopped,
    /// The project that was asked for doesn't run, and DDEV doesn't know it.
    UnknownProject,
    PhpTooOld,
    NoAddon,
    /// The add-on is installed, but Jaeger isn't running: a restart is needed.
    JaegerOff,
    /// Jaeger runs, but doesn't answer.
    JaegerSilent,
    TracingOff,
    NoRequests,
}

impl Project {
    /// One that doesn't run, so that nothing but its name is known.
    pub fn absent(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            root: PathBuf::new(),
            project_type: String::new(),
            php: String::new(),
            url: None,
            service: name.to_owned(),
            jaeger: None,
            addon: false,
            tracing: false,
            insights: false,
        }
    }

    /// What stands in the way of measuring, if anything.
    pub fn problem(&self) -> Option<Problem> {
        if self.php_too_old() {
            Some(Problem::PhpTooOld)
        } else if !self.addon {
            Some(Problem::NoAddon)
        } else if self.jaeger.is_none() {
            Some(Problem::JaegerOff)
        } else if !self.tracing {
            Some(Problem::TracingOff)
        } else {
            None
        }
    }

    fn php_too_old(&self) -> bool {
        let mut parts = self.php.split('.').map_while(|part| part.parse::<u32>().ok());
        parts
            .next()
            .is_some_and(|major| (major, parts.next().unwrap_or(0)) < (8, 2))
    }

    pub fn site(&self) -> Site {
        Site {
            name: self.name.clone(),
            framework: Framework::from_ddev(&self.project_type),
        }
    }

    /// The trace in the Jaeger UI.
    pub fn trace_url(&self, trace_id: &str) -> Option<String> {
        let jaeger = self.jaeger.as_ref()?;
        Some(match jaeger.https_port {
            Some(port) => format!("https://{}:{port}/trace/{trace_id}", jaeger.host),
            None => format!("http://{}:{}/trace/{trace_id}", jaeger.host, jaeger.http_port),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_first_problem() {
        let mut project = Project {
            name: "shop".into(),
            root: "/shop".into(),
            project_type: "laravel".into(),
            php: "7.4".into(),
            url: None,
            service: "shop".into(),
            jaeger: None,
            addon: false,
            tracing: false,
            insights: false,
        };
        assert_eq!(project.problem(), Some(Problem::PhpTooOld));
        project.php = "8.1".into();
        assert_eq!(project.problem(), Some(Problem::PhpTooOld));
        project.php = "8.2".into();
        assert_eq!(project.problem(), Some(Problem::NoAddon));
        project.addon = true;
        assert_eq!(project.problem(), Some(Problem::JaegerOff));
        project.jaeger = Some(JaegerAddress {
            host: "shop.test".into(),
            http_port: 16686,
            https_port: Some(16687),
        });
        assert_eq!(project.problem(), Some(Problem::TracingOff));
        project.tracing = true;
        assert_eq!(project.problem(), None);
        assert_eq!(
            project.trace_url("ab").as_deref(),
            Some("https://shop.test:16687/trace/ab")
        );
    }
}
