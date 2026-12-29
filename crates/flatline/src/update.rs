//! Keeps Flatline up to date from its releases on GitHub.
//!
//! The window downloads a new version in the background and puts it in place when it quits, or at once when asked to.
//! `flatline web` has no window to ask, so it puts it in place for the next start. `rune-update` does the work. It only
//! takes an app that Apple has checked, with our name and signed by our team, so a stranger's file on GitHub isn't enough.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use flatline_ui::{Leave, Snapshot, Source, Update, Waker};
use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::{Feed, GitHubReleasesFeed};
use rune_update::hooks::UpdateHooks;
use rune_update::machine::{Target, View};
use rune_update::macos::{MacPlatform, MacUpdateConfig, SupervisorOptions, receipt, run_if_asked_with};
use rune_update::platform::Platform;
use rune_update::service::{Answer, QuitDecision, Ticket, UpdaterService};
use rune_update::store::FileUpdateStore;
use rune_update::transport::UreqTransport;
use rune_update::trust::{MacTeamPolicy, SignatureMode, TrustPolicy};

const APP: &str = "nl.jensderond.flatline";
/// Signs the releases: Redkiwi B.V. An app of another team never takes the place of this one.
const TEAM: &str = "7ZBFS4P4K2";
const RELEASES: (&str, &str) = ("Jensderond", "flatline");
/// Only for a build of `scripts/release.sh`. What someone built from the source stays as they built it.
const IS_RELEASE: bool = option_env!("FLATLINE_RELEASE").is_some();
const EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// The name of the program in the app, which is also that of `flatline web`.
const PROGRAM: &str = "flatline";

/// The first thing in `main`. During an update the new version runs once on its own, to take the place of the old one.
pub fn take_over() {
    let options = SupervisorOptions {
        excluded_sibling_binaries: vec![PROGRAM.to_owned()],
        ..SupervisorOptions::default()
    };
    run_if_asked_with(|| None, options);
    flatline_ui::take_over();
}

fn config() -> UpdaterConfig {
    UpdaterConfig {
        bundle_id: APP.to_owned(),
        check_interval: EVERY,
        install_on_quit: true,
        // Or an update stops a `flatline web` that is running, which is the same program.
        excluded_sibling_binaries: vec![PROGRAM.to_owned()],
        trust: TrustPolicy {
            // Apple's signature says who made it. A key of our own would be one more thing to lose.
            signature_mode: SignatureMode::Disabled,
            mac_team: MacTeamPolicy::TeamId(TEAM.to_owned()),
            ..TrustPolicy::default()
        },
        ..UpdaterConfig::new("Flatline", env!("CARGO_PKG_VERSION"))
    }
}

struct Quietly;

impl UpdateHooks for Quietly {
    /// Being offline is no news for someone in a terminal.
    fn on_log(&self, _: bool, _: &str) {}
}

/// `None` when this program isn't in an app.
fn platform(program: &Path, config: &UpdaterConfig) -> Option<MacPlatform> {
    let (owner, name) = RELEASES;
    let feed = GitHubReleasesFeed::latest_download(owner, name);
    let mac = MacUpdateConfig::default();
    #[cfg(debug_assertions)]
    let (feed, mac) = tried_out(feed, mac);
    let feed: Arc<dyn Feed> = Arc::new(feed);
    let store = receipt::default_updates_dir(APP).join("updater-store.json");
    let engine = UpdateEngine::new(
        config.clone(),
        feed,
        Arc::new(UreqTransport::new()),
        Arc::new(FileUpdateStore::new(store)),
    );
    MacPlatform::with_engine(program, config.clone(), mac, Arc::new(engine), Arc::new(Quietly))
}

/// To try an update without GitHub and Apple: `scripts/try-update.sh`. A release doesn't have this.
#[cfg(debug_assertions)]
fn tried_out(feed: GitHubReleasesFeed, mac: MacUpdateConfig) -> (GitHubReleasesFeed, MacUpdateConfig) {
    match std::env::var("FLATLINE_RELEASES_AT") {
        Ok(address) => {
            let mac = MacUpdateConfig {
                require_gatekeeper: Some(false),
                auto_install_env: Some("FLATLINE_PRESS_UPDATE".to_owned()),
                ..mac
            };
            (feed.with_web_base(address), mac)
        }
        Err(_) => (feed, mac),
    }
}

// ---------------------------------------------------------------- the window

/// The window's data, and the newer versions of Flatline.
pub struct Updating<S> {
    source: S,
    service: Option<UpdaterService>,
    asked: Option<Ticket>,
    /// The new version is in place already, and was asked for.
    leaving: bool,
    /// The new version waits until this one is gone.
    left: bool,
}

impl<S: Source> Updating<S> {
    pub fn new(source: S) -> Self {
        Self {
            source,
            service: None,
            asked: None,
            leaving: false,
            left: false,
        }
    }

    fn view(&self) -> Option<&View> {
        self.service.as_ref().map(|service| &service.snapshot().state)
    }
}

/// What the window shows of it. That something is being looked up or downloaded is no news.
fn update_of(view: &View) -> Update {
    match view {
        View::Ready(version) | View::Installed(version) | View::Installing(version) => Update::Ready(version.clone()),
        View::DownloadRequired(version) => Update::ByHand(version.clone()),
        _ => Update::None,
    }
}

impl<S: Source> Source for Updating<S> {
    fn start(&mut self, waker: Waker) {
        self.source.start(waker.clone());
        if !IS_RELEASE {
            return;
        }
        let config = config();
        let made = config.clone();
        let make = move || {
            let platform = platform(&std::env::current_exe().ok()?, &made)?;
            Some(Arc::new(platform) as Arc<dyn Platform>)
        };
        self.service = Some(UpdaterService::start(
            &config,
            Box::new(make),
            Some(Arc::new(FileUpdateStore::new(
                receipt::default_updates_dir(APP).join("updater-store.json"),
            ))),
            Some(Arc::new(Quietly)),
            // There is nothing here to save first.
            Some(Arc::new(|_, answer| answer(QuitDecision::Approved))),
            Some(waker),
        ));
    }

    fn latest(&mut self) -> Option<Snapshot> {
        self.source.latest()
    }

    fn open(&mut self, project: &str) {
        self.source.open(project);
    }

    fn pin(&mut self, project: &str, trace_id: Option<&str>, seen: Option<&str>) {
        self.source.pin(project, trace_id, seen);
    }

    fn update(&mut self) -> Update {
        self.view().map_or(Update::None, update_of)
    }

    fn install(&mut self) {
        if matches!(self.view(), Some(View::Installed(_))) {
            // `flatline web` has put it in place already.
            self.leaving = true;
        } else if let Some(service) = self.service.as_mut().filter(|_| self.asked.is_none()) {
            self.asked = Some(service.install());
        }
    }

    fn leave(&mut self) -> Option<Leave> {
        if std::mem::take(&mut self.leaving) {
            return Some(Leave::Restart);
        }
        let service = self.service.as_mut()?;
        service.poll();
        if service.handoff_quit() && !self.left {
            self.left = true;
            return Some(Leave::Quit);
        }
        let answer = service.take_answer(self.asked?)?;
        self.asked = None;
        // Without an error, the page to download it from is open, or this one is on its way out.
        matches!(answer, Answer::Installed(Err(_))).then_some(Leave::Stay)
    }

    fn quit(&mut self) {
        if let Some(service) = &mut self.service {
            service.quitting();
            service.finish_quit();
        }
        self.source.quit();
    }
}

// ---------------------------------------------------------------- `flatline web`

/// Puts new versions in place while `flatline web` runs, and says so.
pub fn in_the_background() {
    if !IS_RELEASE {
        return;
    }
    std::thread::spawn(|| {
        let config = config();
        let program = std::env::current_exe().ok();
        let Some(platform) = program.and_then(|program| platform(&program, &config)) else {
            return;
        };
        loop {
            // Without an answer, or when it can't be put in place, there is a next time.
            if let Ok(Some(version)) = replace(&platform) {
                println!("Flatline {version} is in place. Stop this one with Ctrl+C and start it again to use it.");
                return;
            }
            std::thread::sleep(EVERY);
        }
    });
}

/// The version that is in place now, if it is newer than this one.
fn replace(platform: &MacPlatform) -> Result<Option<String>, String> {
    match platform.check()? {
        Some(Target::Restart(version)) => {
            platform.stage(&|_, _, _| {})?;
            platform.apply_sync()?;
            Ok(Some(version))
        }
        Some(Target::Installed(version)) => Ok(Some(version)),
        Some(Target::External { .. }) | None => Ok(None),
    }
}

/// After an update the skill for coding agents is of the version before it. Only when it was installed.
pub fn renew_skill() {
    if IS_RELEASE {
        crate::skill::renew();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_takes_our_own_apps_and_leaves_flatline_web_alone() {
        let config = config();
        config.validate().unwrap();
        config.trust.mac_team.validate().unwrap();
        assert!(config.trust.mac_team.should_check_gatekeeper(None, false));
        assert_eq!(config.excluded_sibling_binaries, ["flatline"]);
        let bundle = include_str!("../../../scripts/bundle.sh");
        assert!(bundle.contains(&format!("<string>{APP}</string>")));
        assert!(bundle.contains(&format!("Contents/MacOS/{PROGRAM}")));
        assert!(include_str!("../../../scripts/release.sh").contains(&format!("team={TEAM}\n")));
    }

    #[test]
    fn a_build_from_the_source_is_left_alone() {
        assert_eq!(option_env!("FLATLINE_RELEASE"), None);
        // And outside an app there is nothing to replace.
        assert!(platform(&std::env::current_exe().unwrap(), &config()).is_none());
    }

    #[test]
    fn only_says_what_there_is_to_do() {
        let version = || "0.2.0".to_owned();
        for (view, update) in [
            (View::Checking, Update::None),
            (View::Downloading(version()), Update::None),
            (View::Error("offline".to_owned()), Update::None),
            (View::Ready(version()), Update::Ready(version())),
            (View::Installed(version()), Update::Ready(version())),
            (View::DownloadRequired(version()), Update::ByHand(version())),
        ] {
            assert_eq!(update_of(&view), update, "{view:?}");
        }
    }
}
