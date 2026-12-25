//! Which request of each project is pinned. On disk, so that it survives quitting and `ddev restart`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use flatline_core::{Analysis, Pin, PinError, Pins, Site};

/// The pinned request of a project, as the window needs it.
#[derive(Default, Clone)]
pub struct Pinned {
    pub request: Option<Arc<Analysis>>,
    /// Why the last change didn't work.
    refusal: Option<String>,
    /// Why it can't be read.
    damage: Option<String>,
    version: Version,
}

/// Tells whether the file has changed since it was read.
type Version = Option<(u64, SystemTime)>;

/// Said when somebody pinned another request in the app or another tab, and this window didn't know yet.
pub const OTHER: &str = "Another window just pinned another request, so nothing was changed here";

impl Pinned {
    pub fn problem(self) -> Option<String> {
        self.refusal.or(self.damage)
    }
}

pub struct Keeper {
    /// `None` without a home folder.
    pins: Option<Pins>,
    known: HashMap<String, Pinned>,
    /// What the last change replaced, to undo it.
    replaced: HashMap<String, Pin>,
}

impl Keeper {
    pub fn new(pins: Option<Pins>) -> Self {
        Self {
            pins,
            known: HashMap::new(),
            replaced: HashMap::new(),
        }
    }

    /// Reads the pinned request of a project from disk again.
    pub fn open(&mut self, project: &str) {
        // The version comes first: what changes after it is read again.
        let version = self.version(project);
        let pinned = match self.read(project) {
            Ok(pin) => Pinned {
                request: pin.map(|(_, request)| request),
                version,
                ..Pinned::default()
            },
            Err(damage) => Pinned {
                damage: Some(damage),
                version,
                ..Pinned::default()
            },
        };
        self.known.insert(project.to_owned(), pinned);
    }

    /// Looks whether another Flatline has changed it: the app, or the one of the browser.
    pub fn look(&mut self, project: &str) -> bool {
        let version = self.version(project);
        let Some(pinned) = self.known.get_mut(project) else {
            return false;
        };
        if pinned.version == version {
            return false;
        }
        let refusal = pinned.refusal.take();
        self.open(project);
        self.known.entry(project.to_owned()).or_default().refusal = refusal;
        true
    }

    fn version(&self, project: &str) -> Version {
        self.pins.as_ref()?.version(project)
    }

    pub fn of(&self, project: &str) -> Pinned {
        self.known.get(project).cloned().unwrap_or_default()
    }

    /// True when there was one.
    pub fn forget_refusal(&mut self, project: &str) -> bool {
        let pinned = self.known.get_mut(project);
        pinned.is_some_and(|pinned| pinned.refusal.take().is_some())
    }

    /// Pins this request, as Jaeger sent it, instead of the one that was `seen`.
    pub fn pin(&mut self, site: &Site, trace: Result<Vec<u8>, String>, seen: Option<&str>) {
        let unreadable = || "This request can’t be pinned: its trace can’t be read".to_owned();
        let pin = trace.and_then(|trace| Pin::new(site.clone(), &trace).map_err(|_| unreadable()));
        let changed = pin.and_then(|pin| self.replace(&site.name, Some(pin), seen));
        self.remember(&site.name, changed);
    }

    /// Pins the request that the last change replaced, if it is this one. That needs no Jaeger.
    pub fn restore(&mut self, project: &str, trace_id: &str, seen: Option<&str>) -> bool {
        let replaced = self.replaced.get(project);
        let replaced = replaced.filter(|pin| pin.trace().is_ok_and(|trace| trace.id() == trace_id));
        let Some(pin) = replaced.cloned() else { return false };
        let changed = self.replace(project, Some(pin), seen);
        self.remember(project, changed);
        true
    }

    pub fn unpin(&mut self, project: &str, seen: Option<&str>) {
        let changed = self.replace(project, None, seen);
        self.remember(project, changed);
    }

    /// What is on disk by now is known after this, also when nothing was changed.
    fn remember(&mut self, project: &str, changed: Result<(), String>) {
        match changed {
            Ok(()) => self.open(project),
            Err(refusal) => {
                self.look(project);
                self.known.entry(project.to_owned()).or_default().refusal = Some(refusal);
            }
        }
    }

    /// On disk. The one that was there can be restored.
    fn replace(&mut self, project: &str, new: Option<Pin>, seen: Option<&str>) -> Result<(), String> {
        let pins = self.pins()?;
        let _until_done = pins.lock().map_err(|error| cannot("changed", &error))?;
        // A damaged one can't come back, so it isn't in the way of a new one.
        let old = self.read(project).ok().flatten();
        let there = old.as_ref().map(|(_, request)| request.request.trace_id.as_str());
        let wanted = match &new {
            Some(pin) => Some(pin.trace().map_err(|error| error.to_string())?.id().to_owned()),
            None => None,
        };
        if there.is_some() && there == wanted.as_deref() {
            // Asked twice.
            return Ok(());
        }
        if there.is_some() && there != seen {
            return Err(OTHER.to_owned());
        }
        match new {
            None => pins.remove(project).map_err(|error| cannot("changed", &error))?,
            Some(pin) => pins.save(&pin).map_err(|error| cannot("saved", &error))?,
        }
        if let Some((old, _)) = old {
            self.replaced.insert(project.to_owned(), old);
        }
        Ok(())
    }

    fn read(&self, project: &str) -> Result<Option<(Pin, Arc<Analysis>)>, String> {
        let damaged = || "The pinned request is damaged and can’t be read".to_owned();
        let pin = self.pins()?.load(project).map_err(|error| match error {
            PinError::Damaged(_) => damaged(),
            error => cannot("read", &error),
        })?;
        pin.map(|pin| {
            let request = pin.analysis().map_err(|_| damaged())?;
            Ok((pin, Arc::new(request)))
        })
        .transpose()
    }

    fn pins(&self) -> Result<&Pins, String> {
        let without = "Without a home folder there is no place for a pinned request";
        self.pins.as_ref().ok_or_else(|| without.to_owned())
    }
}

fn cannot(what: &str, error: &PinError) -> String {
    let reason = match error {
        PinError::Disk(error) => error.to_string(),
        PinError::Damaged(reason) => reason.clone(),
    };
    format!("The pinned request can’t be {what}: {reason}")
}
