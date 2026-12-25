//! Every page can have another project open. Pages with the same one share what follows it, so more tabs don't ask
//! Docker and Jaeger more.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use flatline_core::Problem;
use flatline_ui::{Snapshot, Source};
use tokio::sync::broadcast::{self, error::RecvError};

/// So long a project is followed without a page, so that a page that is loaded again has its requests at once.
const KEEP: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
/// Of those without a page, only the last ones stay that long.
const MOST_EMPTY: usize = 3;
/// With more projects open than this, a page gets one that is followed already.
const MOST: usize = 32;
/// News that a page hasn't taken yet. One that is further behind misses the oldest, and never the last.
const MOST_WAITING: usize = 16;

type AnySource = Box<dyn Source + Send>;
/// Makes one that starts at this project, or at the one with the newest request.
type Start = Box<dyn Fn(Option<&str>) -> AnySource + Send + Sync>;

pub struct Hub {
    source: Start,
    followers: Mutex<Vec<Arc<Follower>>>,
}

struct Follower {
    /// The project it was started for.
    project: Option<String>,
    news: broadcast::Sender<Snapshot>,
    last: Mutex<Option<Snapshot>>,
    /// Stops looking when it is dropped.
    source: Mutex<AnySource>,
}

/// The place of one page.
pub struct Seat {
    /// What was said before this page came, once.
    first: Option<Snapshot>,
    news: broadcast::Receiver<Snapshot>,
    follower: Arc<Follower>,
    hub: Weak<Hub>,
}

fn lock<T: ?Sized>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hub {
    pub fn new(source: impl Fn(Option<&str>) -> AnySource + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            source: Box::new(source),
            followers: Mutex::default(),
        })
    }

    /// Without a project, the one with the newest request.
    pub fn sit(self: &Arc<Self>, project: Option<&str>) -> Seat {
        let mut followers = lock(&self.followers);
        let newest = followers
            .iter()
            .find_map(|follower| newest_project(lock(&follower.last).as_ref()?));
        let project = project.map(str::to_owned).or(newest);
        let there = followers.iter().find(|follower| follower.is_at(project.as_deref()));
        let there = there.or(followers.last().filter(|_| followers.len() >= MOST));
        let follower = there.cloned().unwrap_or_else(|| {
            let follower = Follower::start(project.as_deref(), (self.source)(project.as_deref()));
            followers.push(follower.clone());
            follower
        });
        // In this order nothing is missed; the same news twice does no harm.
        let news = follower.news.subscribe();
        let first = lock(&follower.last).clone();
        Seat {
            first,
            news,
            follower,
            hub: Arc::downgrade(self),
        }
    }

    /// Somebody left this one just now. Of those without a page the last ones stay a while.
    fn left(&self, follower: &Arc<Follower>) {
        let mut followers = lock(&self.followers);
        if let Some(at) = followers.iter().position(|other| Arc::ptr_eq(other, follower)) {
            let last = followers.remove(at);
            followers.push(last);
        }
        let is_empty = |follower: &Arc<Follower>| follower.news.receiver_count() == 0;
        let empty = followers.iter().filter(|follower| is_empty(follower)).count();
        let mut too_many = empty.saturating_sub(MOST_EMPTY);
        followers.retain(|follower| {
            let goes = too_many > 0 && is_empty(follower);
            too_many -= usize::from(goes);
            !goes
        });
    }

    fn leave_if_empty(&self, follower: &Arc<Follower>) {
        let mut followers = lock(&self.followers);
        if follower.news.receiver_count() == 0 {
            followers.retain(|other| !Arc::ptr_eq(other, follower));
        }
    }
}

/// By the same rule as `live.rs` has for the first project: only one that runs. If this follower doesn't know, a new one
/// finds out, also when a project starts later.
fn newest_project(snapshot: &Snapshot) -> Option<String> {
    let absent = match snapshot.problem {
        Some(Problem::DockerOff) => return None,
        Some(Problem::ProjectStopped | Problem::UnknownProject) => snapshot.open.as_ref(),
        _ => None,
    };
    let rank = |listed: &&flatline_ui::Listed| (listed.newest_ms, listed.project.problem().is_none());
    let running = snapshot.projects.iter();
    let newest = running
        .filter(|listed| Some(&listed.project.name) != absent)
        .max_by_key(rank);
    newest.map(|listed| listed.project.name.clone())
}

impl Follower {
    fn start(project: Option<&str>, source: AnySource) -> Arc<Self> {
        let follower = Arc::new(Self {
            project: project.map(str::to_owned),
            news: broadcast::Sender::new(MOST_WAITING),
            last: Mutex::default(),
            source: Mutex::new(source),
        });
        let told = Arc::downgrade(&follower);
        let waker = move || {
            if let Some(follower) = told.upgrade()
                && let Some(snapshot) = lock(&follower.source).latest()
            {
                *lock(&follower.last) = Some(snapshot.clone());
                // Without a page there is nobody to tell.
                follower.news.send(snapshot).ok();
            }
        };
        lock(&follower.source).start(Arc::new(waker));
        follower
    }

    /// Whether it follows this project. Without one it chooses itself, once there is one.
    fn is_at(&self, project: Option<&str>) -> bool {
        match &*lock(&self.last) {
            Some(snapshot) if snapshot.open.is_some() => snapshot.open.as_deref() == project,
            _ => self.project.as_deref() == project,
        }
    }
}

impl Seat {
    /// Waits for something that this page hasn't seen.
    pub async fn news(&mut self) -> Snapshot {
        if let Some(first) = self.first.take() {
            return first;
        }
        loop {
            match self.news.recv().await {
                Ok(snapshot) => return snapshot,
                Err(RecvError::Lagged(_)) => {}
                // It can't stop while someone sits here.
                Err(RecvError::Closed) => std::future::pending().await,
            }
        }
    }

    pub fn pin(&self, project: &str, wanted: Option<&str>, seen: Option<&str>) {
        lock(&self.follower.source).pin(project, wanted, seen);
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let (hub, follower) = (self.hub.clone(), Arc::downgrade(&self.follower));
        // By then this seat isn't counted any more. Waiting doesn't keep the follower.
        tokio::spawn(async move {
            if let (Some(hub), Some(follower)) = (hub.upgrade(), follower.upgrade()) {
                hub.left(&follower);
            }
            tokio::time::sleep(KEEP).await;
            if let (Some(hub), Some(follower)) = (hub.upgrade(), follower.upgrade()) {
                hub.leave_if_empty(&follower);
            }
        });
    }
}
