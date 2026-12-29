//! A newer version of Flatline: the button for it in the toolbar, and making way for it.

use rune::{El, Tx};

use crate::controls::{Look, button, icons};
use crate::state::State;
use crate::toast::Toast;

/// The newer version that there is, if any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    None,
    /// It is downloaded and checked. It takes the place of this one when Flatline quits, or at once when asked to.
    Ready(String),
    /// This copy can't be replaced, so the new version has to be downloaded by hand.
    ByHand(String),
}

/// What an update asks of the window, after a press on the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// The new version opens by itself once this one is gone.
    Quit,
    /// The new version is in place already, and has to be opened.
    Restart,
    /// It didn't work, and this version goes on.
    Stay,
}

const FAILED: &str = "The update didn’t work. This version goes on, and tries again later";

fn downloaded(version: &str) -> String {
    format!("Flatline {version} is downloaded")
}

/// Runs at the start of every frame. True when there is something else to show.
pub(crate) fn poll(state: &mut State, tx: &mut Tx) -> bool {
    match state.source.leave() {
        Some(Leave::Quit) => tx.quit(),
        Some(Leave::Restart) => tx.relaunch(),
        Some(Leave::Stay) => state.toast = Some(Toast::new(FAILED, false, tx)),
        None => {
            let update = state.source.update();
            if update == state.update {
                return false;
            }
            if let Update::Ready(version) = &update {
                let words = format!(
                    "{}. It installs when you close Flatline, or now with Update",
                    downloaded(version)
                );
                state.toast = Some(Toast::long(words, tx));
            }
            state.update = update;
        }
    }
    true
}

/// In the toolbar, while there is a newer version.
pub(crate) fn toolbar_button(state: &State) -> Option<El> {
    let help = match &state.update {
        Update::None => return None,
        Update::Ready(version) => {
            format!(
                "{}. Click to install it now, or close Flatline and it installs by itself",
                downloaded(version)
            )
        }
        Update::ByHand(version) => {
            format!("Download Flatline {version}, and put it in Applications. From there it updates itself")
        }
    };
    let install = |state: &mut State, _: &mut Tx| state.source.install();
    Some(button(
        "update",
        Some(&icons::UP),
        "Update",
        &help,
        Look::Normal,
        install,
    ))
}
