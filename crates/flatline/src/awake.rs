//! Keeps macOS from slowing Flatline down while other windows cover it, which is just when pages are loaded.

#[cfg(target_os = "macos")]
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

/// From here until the app ends, App Nap leaves it alone. The Mac itself can still go to sleep.
#[cfg(target_os = "macos")]
pub fn stay_awake() {
    let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep;
    let reason = NSString::from_str("Shows page loads as they happen");
    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &reason);
    // The activity ends when this is released.
    std::mem::forget(activity);
}

#[cfg(not(target_os = "macos"))]
pub fn stay_awake() {}
