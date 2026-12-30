//! Loads of a project's pages, saved under a name to compare later ones with. They outlive Jaeger, which forgets its
//! traces at every `ddev restart`.

use std::io::ErrorKind;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::analysis::Analysis;
use crate::compare::Load;
use crate::private;
use crate::site::Site;
use crate::trace::{Trace, TraceError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSet {
    pub name: String,
    pub site: Site,
    /// Milliseconds since 1970.
    pub saved_at_ms: u64,
    pub pages: Vec<SavedPage>,
}

/// The loads of one page. Of the one in the middle the whole trace is kept, because that is what a comparison needs. Of
/// the others only the figures: a trace can take megabytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPage {
    /// From quick to slow.
    pub loads: Vec<Load>,
    /// When the last of them started, in milliseconds since 1970.
    pub newest_ms: u64,
    /// The change doesn't touch this page.
    #[serde(default)]
    pub unchanged: bool,
    trace: Box<RawValue>,
}

/// What a list of sets shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SetInfo {
    pub name: String,
    pub saved_at_ms: u64,
    pub pages: usize,
    pub loads: usize,
    pub bytes: u64,
}

#[derive(Debug, Default)]
pub struct SetList {
    /// The newest first.
    pub sets: Vec<SetInfo>,
    /// The names of those that can't be read.
    pub damaged: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum SetError {
    #[error("the saved set can’t be read or saved: {0}")]
    Disk(#[from] std::io::Error),
    #[error("the saved set {name} is damaged: {why}")]
    Damaged { name: String, why: String },
}

impl SavedPage {
    /// `json`: what Jaeger sent for the load in the middle.
    pub fn new(loads: Vec<Load>, newest_ms: u64, json: &[u8]) -> Result<Self, TraceError> {
        Trace::from_json(json)?;
        Ok(Self {
            loads,
            newest_ms,
            unchanged: false,
            trace: RawValue::from_string(String::from_utf8_lossy(json).into_owned())?,
        })
    }

    /// Of the load in the middle.
    pub fn analysis(&self, site: &Site) -> Result<Analysis, TraceError> {
        Ok(Analysis::new(&Trace::from_json(self.trace.get().as_bytes())?, site))
    }
}

/// The folder with saved sets, which has one folder for each project.
pub struct Sets {
    folder: PathBuf,
}

impl Sets {
    /// `~/Library/Application Support/Flatline/sets`. `None` without a home folder.
    pub fn of_user() -> Option<Self> {
        Some(Self::at(
            std::env::home_dir()?.join("Library/Application Support/Flatline/sets"),
        ))
    }

    pub fn at(folder: impl Into<PathBuf>) -> Self {
        Self { folder: folder.into() }
    }

    /// Letters, digits, `-`, `_` and `.`. Not only the letters and digits of a trace ID, so that a command can tell the two
    /// apart, and not the word for the pinned request.
    pub fn is_name(text: &str) -> bool {
        const LONGEST: usize = 60;
        text.len() <= LONGEST
            && text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            && !text.bytes().all(|byte| byte.is_ascii_hexdigit())
            && !text.eq_ignore_ascii_case("pinned")
    }

    pub fn exists(&self, project: &str, name: &str) -> bool {
        self.file(project, name).exists()
    }

    pub fn load(&self, project: &str, name: &str) -> Result<Option<SavedSet>, SetError> {
        let bytes = match std::fs::read(self.file(project, name)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let damaged = |why: String| SetError::Damaged {
            name: name.to_owned(),
            why,
        };
        let set: SavedSet = serde_json::from_slice(&bytes).map_err(|error| damaged(error.to_string()))?;
        if set.pages.is_empty() || set.pages.iter().any(|page| page.loads.is_empty()) {
            return Err(damaged("a page has no loads".to_owned()));
        }
        Ok(Some(set))
    }

    /// Replaces the set of this name.
    pub fn save(&self, project: &str, set: &SavedSet) -> Result<(), SetError> {
        let json = serde_json::to_vec(set).map_err(std::io::Error::from)?;
        let file = self.file(project, &set.name);
        Ok(private::write(&self.project(project), &file, &json)?)
    }

    pub fn list(&self, project: &str) -> Result<SetList, SetError> {
        let entries = match std::fs::read_dir(self.project(project)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(SetList::default()),
            Err(error) => return Err(error.into()),
        };
        let mut list = SetList::default();
        for entry in entries {
            let entry = entry?;
            let file = entry.file_name();
            let Some(name) = file.to_str().and_then(|file| file.strip_suffix(".json")) else {
                continue;
            };
            let set = match self.load(project, name) {
                Ok(Some(set)) => set,
                Ok(None) => continue,
                Err(_) => {
                    list.damaged.push(name.to_owned());
                    continue;
                }
            };
            list.sets.push(SetInfo {
                saved_at_ms: set.saved_at_ms,
                pages: set.pages.len(),
                loads: set.pages.iter().map(|page| page.loads.len()).sum(),
                bytes: entry.metadata()?.len(),
                name: set.name,
            });
        }
        list.sets.sort_by_key(|set| std::cmp::Reverse(set.saved_at_ms));
        list.damaged.sort();
        Ok(list)
    }

    /// Whether there was one.
    pub fn remove(&self, project: &str, name: &str) -> Result<bool, SetError> {
        match std::fs::remove_file(self.file(project, name)) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    fn project(&self, project: &str) -> PathBuf {
        self.folder.join(private::file_name(project))
    }

    /// Only for a name that `is_name` knows: another one could lead out of the folder.
    fn file(&self, project: &str, name: &str) -> PathBuf {
        self.project(project).join(format!("{name}.json"))
    }
}
