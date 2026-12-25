//! Pinned requests on disk: one for each project, shared by the app and the browser version.

use std::fs::{DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::analysis::Analysis;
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
        static NEXT: AtomicU32 = AtomicU32::new(0);
        // A trace can hold customer data: for this user only.
        DirBuilder::new().recursive(true).mode(0o700).create(&self.folder)?;
        let unique = format!(".{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let temporary = self.folder.join(unique);
        let json = serde_json::to_vec(pin).map_err(std::io::Error::from)?;
        let written = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)
            .and_then(|mut file| file.write_all(&json).and_then(|()| file.sync_all()))
            .and_then(|()| std::fs::rename(&temporary, self.file(&pin.site.name)));
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary); // the first error is the one that counts
        }
        Ok(written?)
    }

    pub fn remove(&self, project: &str) -> Result<(), PinError> {
        match std::fs::remove_file(self.file(project)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn file(&self, project: &str) -> PathBuf {
        let mut name = String::new();
        for byte in project.bytes() {
            if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
                name.push(byte as char);
            } else {
                name.push_str(&format!("%{byte:02X}"));
            }
        }
        self.folder.join(name + ".json")
    }
}
