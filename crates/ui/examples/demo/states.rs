//! Every situation in which something is in the way or a part is missing, by name.

use std::sync::Arc;

use flatline_core::Problem;
use flatline_ui::Snapshot;

use crate::data;
use crate::recorder::Recorder;

pub const NAMES: [&str; 32] = [
    "server-stopped",
    "docker-off",
    "docker-silent",
    "no-projects",
    "project-stopped",
    "unknown-project",
    "no-addon",
    "php-too-old",
    "jaeger-off",
    "jaeger-silent",
    "tracing-off",
    "no-requests",
    "no-findings",
    "coming-in",
    "coming-in-unknown",
    "broken-off",
    "insights-off",
    "old-server-stopped",
    "old-docker-off",
    "old-project-stopped",
    "old-jaeger-off",
    "old-jaeger-silent",
    "old-tracing-off",
    "looking-for-projects",
    "fixed",
    "old-fixed",
    "failed-after-pin",
    "missing-media",
    "several-sites",
    "too-large",
    "too-large-coming-in",
    "large-page",
];

pub fn snapshot(name: &str, now_ms: u64) -> Option<Snapshot> {
    use Problem::*;
    let empty = |project: &str, problem| {
        let mut snapshot = data::snapshot(now_ms);
        snapshot.requests.clear();
        snapshot.open = Some(project.to_owned());
        snapshot.problem = Some(problem);
        snapshot
    };
    let nothing = |problem| Snapshot {
        problem,
        ..Snapshot::default()
    };
    let with = |problem| Snapshot {
        problem: Some(problem),
        ..data::snapshot(now_ms)
    };
    let part = |started_ms: u64| data::exhibitions_in(Recorder::new(17, started_ms).until(0.7));
    let snapshot = match name {
        "fixed" => data::after_a_fix(now_ms),
        "failed-after-pin" => {
            let mut snapshot = data::after_a_fix(now_ms);
            snapshot.requests[0] = Arc::new(data::exhibitions_failed(now_ms));
            snapshot
        }
        "several-sites" => {
            let mut snapshot = data::snapshot(now_ms);
            let main = "www.harbour-museum.ddev.site";
            let shop = "shop.harbour-museum.ddev.site";
            for (at, host) in [main, main, shop, shop, shop, main, shop].into_iter().enumerate() {
                Arc::make_mut(&mut snapshot.requests[at]).request.host = Some(host.to_owned());
            }
            snapshot
        }
        "missing-media" => {
            let mut snapshot = data::snapshot(now_ms);
            for (at, media) in data::missing_media(now_ms - 11_000).into_iter().enumerate() {
                snapshot.requests.insert(at, Arc::new(media));
            }
            // And of the page before it.
            for (at, media) in data::missing_media(now_ms - 94_000).into_iter().skip(3).enumerate() {
                snapshot.requests.insert(9 + at, Arc::new(media));
            }
            snapshot
        }
        "too-large" | "too-large-coming-in" => {
            let mut snapshot = data::snapshot(now_ms);
            let queue = data::queue_run(now_ms, name == "too-large");
            snapshot.requests.insert(0, Arc::new(queue));
            snapshot
        }
        // The newest page has much HTML. The one before it is pinned, and had half of that.
        "large-page" => {
            let page =
                |seed, ago, bytes| Arc::new(data::exhibitions_in(Recorder::new(seed, now_ms - ago).with_size(bytes)));
            let mut snapshot = data::snapshot(now_ms);
            snapshot.requests[0] = page(11, 60_000, 540_000);
            snapshot.pinned = snapshot.requests.first().cloned();
            snapshot.requests.insert(0, page(17, 12_000, 1_240_000));
            snapshot
        }
        "old-fixed" => Snapshot {
            problem: Some(JaegerSilent),
            ..data::after_a_fix(now_ms)
        },
        "server-stopped" => nothing(Some(ServerStopped)),
        "docker-off" => nothing(Some(DockerOff)),
        "docker-silent" => nothing(Some(DockerSilent)),
        "no-projects" => nothing(Some(NoProjects)),
        "looking-for-projects" => nothing(None),
        "unknown-project" => {
            let mut snapshot = empty("wikki", UnknownProject);
            let project = flatline_core::Project::absent("wikki");
            snapshot.projects.push(flatline_ui::Listed {
                project,
                newest_ms: None,
            });
            snapshot
        }
        "project-stopped" => empty("tide-tables", ProjectStopped),
        "no-addon" => empty("brick-and-beam", NoAddon),
        "php-too-old" => empty("old-lighthouse", PhpTooOld),
        "jaeger-off" => empty("tide-tables", JaegerOff),
        "jaeger-silent" => empty("tide-tables", JaegerSilent),
        "tracing-off" => empty("ferry-times", TracingOff),
        "no-requests" => empty("tide-tables", NoRequests),
        "no-findings" => {
            let mut snapshot = data::snapshot(now_ms);
            snapshot.requests.drain(..2);
            snapshot
        }
        "coming-in" | "coming-in-unknown" | "broken-off" => {
            let age = if name == "broken-off" { 80_000 } else { 2_000 };
            let mut part = part(now_ms - age);
            if name == "coming-in" {
                // So that it can stand beside the mockup. A real one says this with its last span.
                part.request.method = "GET".into();
                part.request.path = "/exhibitions".into();
                part.request.page_load = true;
            }
            let mut snapshot = data::snapshot(now_ms);
            if name != "coming-in" {
                snapshot.requests.clear();
            }
            snapshot.requests.insert(0, Arc::new(part));
            snapshot
        }
        "insights-off" => {
            let mut snapshot = data::snapshot_in(now_ms, Recorder::without_insights);
            snapshot.projects[0].project.insights = false;
            snapshot
        }
        "old-server-stopped" => with(ServerStopped),
        "old-docker-off" => with(DockerOff),
        "old-project-stopped" => with(ProjectStopped),
        "old-jaeger-off" => with(JaegerOff),
        "old-jaeger-silent" => with(JaegerSilent),
        "old-tracing-off" => with(TracingOff),
        _ => return None,
    };
    Some(snapshot)
}
