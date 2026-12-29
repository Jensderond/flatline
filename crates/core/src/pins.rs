//! Pinned requests on disk: one for each project, shared by the app and the browser version.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::analysis::Analysis;
use crate::private;
use crate::site::Site;
use crate::trace::{Trace, TraceError};

/// The trace itself is kept, not its analysis, so both sides of a comparison follow the same rules.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pin {
    pub site: Site,
    /// Milliseconds since 1970.
    pub pinned_at_ms: u64,
    trace: Box<RawValue>,
}

#[derive(Debug, thiserror::Error)]
pub enum PinError {
    #[error("the pinned request can’t be read or saved: {0}")]
    Disk(#[from] std::io::Error),
    /// Pinning again replaces the file.
    #[error("the pinned request is damaged: {0}")]
    Damaged(String),
}

impl Pin {
    /// From the JSON that Jaeger sent.
    pub fn new(site: Site, json: &[u8]) -> Result<Self, TraceError> {
        Trace::from_json(json)?;
        let trace = RawValue::from_string(String::from_utf8_lossy(json).into_owned())?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Ok(Self {
            site,
            pinned_at_ms: now.as_millis() as u64,
            trace,
        })
    }

    pub fn trace(&self) -> Result<Trace, TraceError> {
        Trace::from_json(self.trace.get().as_bytes())
    }

    pub fn analysis(&self) -> Result<Analysis, TraceError> {
        Ok(Analysis::new(&self.trace()?, &self.site))
    }
}

/// The folder with pinned requests.
pub struct Pins {
    folder: PathBuf,
}

impl Pins {
    /// `~/Library/Application Support/Flatline/pins`. `None` without a home folder.
    pub fn of_user() -> Option<Self> {
        Some(Self::at(
            std::env::home_dir()?.join("Library/Application Support/Flatline/pins"),
        ))
    }

    pub fn at(folder: impl Into<PathBuf>) -> Self {
        Self { folder: folder.into() }
    }

    /// The pinned request of a project, if there is one.
    pub fn load(&self, project: &str) -> Result<Option<Pin>, PinError> {
        let bytes = match std::fs::read(self.file(project)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let pin: Pin = serde_json::from_slice(&bytes).map_err(|error| PinError::Damaged(error.to_string()))?;
        pin.trace().map_err(|error| PinError::Damaged(error.to_string()))?;
        Ok(Some(pin))
    }

    /// Replaces the pinned request of the project. Other readers see the old or the new one, never a half.
    pub fn save(&self, pin: &Pin) -> Result<(), PinError> {
        let json = serde_json::to_vec(pin).map_err(std::io::Error::from)?;
        Ok(private::write(&self.folder, &self.file(&pin.site.name), &json)?)
    }

    /// While this is held, no other Flatline that asks for it changes a pin.
    pub fn lock(&self) -> Result<File, PinError> {
        private::make_folder(&self.folder)?;
        let mut options = OpenOptions::new();
        let file = options.write(true).create(true).truncate(false).mode(0o600);
        let file = file.open(self.folder.join(".lock"))?;
        file.lock()?;
        Ok(file)
    }

    /// Another one after every change, also by another Flatline: each has a file of its own.
    pub fn version(&self, project: &str) -> Option<(u64, SystemTime)> {
        let file = std::fs::metadata(self.file(project)).ok()?;
        Some((file.ino(), file.modified().ok()?))
    }

    pub fn remove(&self, project: &str) -> Result<(), PinError> {
        match std::fs::remove_file(self.file(project)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn file(&self, project: &str) -> PathBuf {
        self.folder.join(private::file_name(project) + ".json")
    }
}
