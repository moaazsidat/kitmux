//! `tabmux save`: snapshot every running terminal.

use anyhow::Result;

use crate::snapshot::Snapshot;
use crate::store::Store;
use crate::terminal::{self, Kind};

pub struct Options {
    /// Run by the timer: say nothing when there is nothing to do, succeed when
    /// no terminal is running, and skip a snapshot identical to the last.
    pub timer: bool,
    /// How many snapshots to keep.
    pub keep: usize,
}

pub fn run(only: Option<Kind>, socket: Option<&str>, opts: Options) -> Result<()> {
    let instances = terminal::capture_all(only, socket)?;
    if instances.is_empty() {
        if opts.timer {
            return Ok(());
        }
        anyhow::bail!(
            "no terminal to save. tabmux saves kitty, which needs remote control: add \
             `allow_remote_control yes` and `listen_on unix:/tmp/kitty` to kitty.conf and restart \
             kitty, or pass --socket. On macOS it also saves iTerm2."
        );
    }
    let reason = if opts.timer { "timer" } else { "manual" };
    let snap = Snapshot::new(instances, reason);
    let store = Store::open_default()?;

    if opts.timer
        && let Some(last) = store.list()?.first()
        && last.snapshot.fingerprint() == snap.fingerprint()
    {
        return Ok(());
    }

    let path = store.save(&snap)?;
    store.prune(opts.keep.max(1))?;
    if !opts.timer {
        let tabs = snap.tabs().count();
        let agents = snap.agents().count();
        println!(
            "saved {tabs} tabs and {agents} agent sessions from {} to {}",
            snap.terminals(),
            path.display()
        );
    }
    Ok(())
}
