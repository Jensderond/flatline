//! The running DDEV projects, from Docker's local socket. `ddev list` is too heavy to repeat.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::http;
use crate::project::{JaegerAddress, Project};

type Environment = HashMap<String, String>;

/// Remembers what can't change while a container runs, so asking again is cheap.
#[derive(Default)]
pub struct Docker {
    environments: HashMap<String, Environment>,
}

#[derive(Debug, thiserror::Error)]
pub enum DockerError {
    #[error("Docker isn’t running")]
    Off,
    #[error("Docker can’t be read: {0}")]
    Unreadable(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Container {
    id: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    labels: HashMap<String, String>,
}

impl Container {
    fn label(&self, name: &str) -> &str {
        self.labels.get(name).map_or("", String::as_str)
    }

    fn is(&self, project: &str, service: &str) -> bool {
        self.label("com.ddev.site-name") == project && self.label("com.docker.compose.service") == service
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Details {
    config: Config,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Config {
    env: Option<Vec<String>>,
}

impl Docker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Projects whose web container runs, by name.
    pub fn projects(&mut self) -> Result<Vec<Project>, DockerError> {
        self.read_projects(ask)
    }

    fn read_projects(&mut self, ask: Ask) -> Result<Vec<Project>, DockerError> {
        // {"label":["com.ddev.site-name"]}
        let list = ask("/containers/json?filters=%7B%22label%22%3A%5B%22com.ddev.site-name%22%5D%7D")?;
        let list = list.ok_or_else(|| DockerError::Unreadable("no list of containers".to_owned()))?;
        let containers: Vec<Container> =
            serde_json::from_slice(&list).map_err(|error| DockerError::Unreadable(error.to_string()))?;
        self.environments
            .retain(|id, _| containers.iter().any(|container| container.id == *id));

        let running = |service: &str, project: &str| {
            containers
                .iter()
                .find(|container| container.state == "running" && container.is(project, service))
        };
        let mut projects = Vec::new();
        for web in containers
            .iter()
            .filter(|container| container.label("com.docker.compose.service") == "web")
        {
            let name = web.label("com.ddev.site-name");
            if name.is_empty() || web.state != "running" {
                continue;
            }
            // A container can stop between the list and this question. One that gives no answer doesn't hide the others.
            let Ok(Some(environment)) = self.environment(&web.id, ask) else {
                continue;
            };
            let jaeger = match running("jaeger", name) {
                Some(container) => {
                    let environment = self.environment(&container.id, ask).ok().flatten();
                    environment.as_ref().and_then(jaeger_address)
                }
                None => None,
            };
            projects.push(read_project(web, &environment, jaeger));
        }
        projects.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(projects)
    }

    fn environment(&mut self, id: &str, ask: Ask) -> Result<Option<Environment>, DockerError> {
        if let Some(known) = self.environments.get(id) {
            return Ok(Some(known.clone()));
        }
        let Some(answer) = ask(&format!("/containers/{id}/json"))? else {
            return Ok(None);
        };
        let details: Details =
            serde_json::from_slice(&answer).map_err(|error| DockerError::Unreadable(error.to_string()))?;
        let pairs = details.config.env.unwrap_or_default();
        let environment: Environment = pairs
            .iter()
            .filter_map(|pair| pair.split_once('='))
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        self.environments.insert(id.to_owned(), environment.clone());
        Ok(Some(environment))
    }
}

type Ask = fn(&str) -> Result<Option<Vec<u8>>, DockerError>;

/// The answer, or `None` for something that doesn't exist.
fn ask(path: &str) -> Result<Option<Vec<u8>>, DockerError> {
    let failed = |error: std::io::Error| DockerError::Unreadable(error.to_string());
    let stream = connect(&sockets())?;
    let answer = http::get(stream, "docker", path, Duration::from_secs(5)).map_err(failed)?;
    match answer.status {
        200 => Ok(Some(answer.body)),
        404 => Ok(None),
        status => Err(DockerError::Unreadable(format!("HTTP status {status}"))),
    }
}

/// `DOCKER_HOST` if it is a socket, and then the known places of one.
fn sockets() -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var("DOCKER_HOST")
        .ok()
        .as_deref()
        .and_then(|host| host.strip_prefix("unix://"))
    {
        places.push(path.into());
    }
    places.push("/var/run/docker.sock".into());
    if let Some(home) = std::env::home_dir() {
        let known = [
            ".orbstack/run/docker.sock",
            ".docker/run/docker.sock",
            ".colima/default/docker.sock",
        ];
        places.extend(known.map(|place| home.join(place)));
    }
    places
}

/// The first one that answers.
fn connect(sockets: &[PathBuf]) -> Result<UnixStream, DockerError> {
    let mut refused = DockerError::Off;
    for place in sockets {
        match UnixStream::connect(place) {
            Ok(stream) => return Ok(stream),
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
            Err(error) => refused = DockerError::Unreadable(error.to_string()),
        }
    }
    Err(refused)
}

fn read_project(web: &Container, environment: &Environment, jaeger: Option<JaegerAddress>) -> Project {
    let name = web.label("com.ddev.site-name").to_owned();
    let root = PathBuf::from(web.label("com.ddev.approot"));
    let value = |key: &str| environment.get(key).filter(|value| !value.is_empty()).cloned();
    let state = AddonState::read(&root, environment);
    Project {
        project_type: web.label("com.ddev.app-type").to_owned(),
        php: value("DDEV_PHP_VERSION").unwrap_or_default(),
        url: value("DDEV_PRIMARY_URL"),
        service: value("OTEL_SERVICE_NAME").unwrap_or_else(|| name.clone()),
        jaeger,
        addon: root.join(".ddev/otel-apm").is_dir(),
        tracing: state.tracing,
        insights: state.insights,
        name,
        root,
    }
}

struct AddonState {
    tracing: bool,
    insights: bool,
}

impl AddonState {
    /// `ddev apm` keeps its state in a file on the host. The container has the state of its last start.
    fn read(root: &Path, environment: &Environment) -> Self {
        let file = std::fs::read(root.join(".ddev/.env.web.otel-apm")).unwrap_or_default();
        Self::from_file(&String::from_utf8_lossy(&file), environment)
    }

    fn from_file(file: &str, environment: &Environment) -> Self {
        let settings: HashMap<&str, &str> = file
            .lines()
            .filter_map(|line| line.trim().split_once('='))
            .map(|(key, value)| (key.trim(), value.trim().trim_matches(['"', '\''])))
            .collect();
        let value = |key: &str| settings.get(key).copied().or(environment.get(key).map(String::as_str));
        let off = |value: &str| matches!(value.to_ascii_lowercase().as_str(), "false" | "0" | "off" | "no");
        let tracing = !value("OTEL_PHP_ENABLED").is_some_and(off);
        let insights = value("OTEL_PHP_USER_BOOTSTRAP_PHP_FILE") == Some("/mnt/ddev_config/otel-apm/insights.php");
        Self {
            tracing,
            insights: tracing && insights,
        }
    }
}

/// The first host name, and the ports on which DDEV's router passes Jaeger's 16686 on.
fn jaeger_address(environment: &Environment) -> Option<JaegerAddress> {
    let host = environment
        .get("VIRTUAL_HOST")?
        .split(',')
        .next()
        .filter(|host| !host.is_empty())?;
    let port = |key: &str| {
        let pairs = environment.get(key)?.split(',');
        pairs
            .filter_map(|pair| pair.split_once(':'))
            .find(|(_, inside)| *inside == "16686")?
            .0
            .parse()
            .ok()
    };
    Some(JaegerAddress {
        host: host.to_owned(),
        http_port: port("HTTP_EXPOSE")?,
        https_port: port("HTTPS_EXPOSE"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(pairs: &[(&str, &str)]) -> Environment {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_container_that_gives_no_answer_does_not_hide_the_others() {
        let ask: Ask = |path| match path {
            "/containers/a1/json" => Err(DockerError::Unreadable("HTTP status 500".into())),
            "/containers/b2/json" => Ok(Some(br#"{"Config":{"Env":["DDEV_PHP_VERSION=8.4"]}}"#.to_vec())),
            _ => {
                let web = |id: &str, name: &str| {
                    let labels = format!(r#"{{"com.ddev.site-name":"{name}","com.docker.compose.service":"web"}}"#);
                    format!(r#"{{"Id":"{id}","State":"running","Labels":{labels}}}"#)
                };
                Ok(Some(
                    format!("[{},{}]", web("a1", "one"), web("b2", "two")).into_bytes(),
                ))
            }
        };
        let projects = Docker::new().read_projects(ask).unwrap();
        assert_eq!(
            projects.iter().map(|project| project.name.as_str()).collect::<Vec<_>>(),
            ["two"]
        );
    }

    #[test]
    fn reads_the_state_of_the_addon() {
        let on =
            "OTEL_PHP_ENABLED=\"true\"\nOTEL_PHP_USER_BOOTSTRAP_PHP_FILE=\"/mnt/ddev_config/otel-apm/insights.php\"\n";
        let state = |file: &str, env| {
            let state = AddonState::from_file(file, &environment(env));
            (state.tracing, state.insights)
        };
        assert_eq!(state(on, &[]), (true, true));
        assert_eq!(
            state(&on.replace("true", "false"), &[("OTEL_PHP_ENABLED", "true")]),
            (false, false)
        );
        assert_eq!(
            state("OTEL_PHP_ENABLED=true\nOTEL_PHP_USER_BOOTSTRAP_PHP_FILE=\"\"", &[]),
            (true, false)
        );
        assert_eq!(state("", &[("OTEL_PHP_ENABLED", "false")]), (false, false));
        assert_eq!(state("", &[]), (true, false));
    }

    #[test]
    fn no_socket_or_one_that_nobody_listens_to_means_that_docker_is_off() {
        let folder = tempfile::tempdir().unwrap();
        let abandoned = folder.path().join("docker.sock");
        drop(std::os::unix::net::UnixListener::bind(&abandoned).unwrap());
        assert!(matches!(
            connect(&[folder.path().join("none"), abandoned]),
            Err(DockerError::Off)
        ));
        assert!(matches!(connect(&[]), Err(DockerError::Off)));
    }

    #[test]
    fn reads_the_address_of_jaeger() {
        let address = jaeger_address(&environment(&[
            ("VIRTUAL_HOST", "shop.test,www.shop.test"),
            ("HTTP_EXPOSE", "4318:4318,16686:16686"),
            ("HTTPS_EXPOSE", "16687:16686"),
        ]));
        assert_eq!(
            address,
            Some(JaegerAddress {
                host: "shop.test".into(),
                http_port: 16686,
                https_port: Some(16687)
            })
        );
        assert_eq!(jaeger_address(&environment(&[("VIRTUAL_HOST", "")])), None);
    }
}
