//! Saving on a schedule: a systemd user timer on Linux, a launchd user agent
//! on macOS.

mod launchd;
mod systemd;

use anyhow::Result;

pub fn install(every: &str, keep: usize) -> Result<()> {
    if cfg!(target_os = "macos") {
        launchd::install(every, keep)
    } else {
        systemd::install(every, keep)
    }
}

pub fn remove() -> Result<()> {
    if cfg!(target_os = "macos") {
        launchd::remove()
    } else {
        systemd::remove()
    }
}

pub fn status() -> Result<()> {
    if cfg!(target_os = "macos") {
        launchd::status()
    } else {
        systemd::status()
    }
}
