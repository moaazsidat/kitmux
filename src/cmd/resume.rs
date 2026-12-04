//! `tabmux resume`: rebuild a snapshot's tabs and split panes and resume its
//! agent sessions.

use anyhow::{Result, bail};

use super::tilde;
use crate::restore::{self, Place, Plan};
use crate::store::{Entry, Store};
use crate::terminal::{Kind, iterm, kitty};

pub struct Options {
    pub snapshot: Option<String>,
    pub restore: restore::Options,
    pub dry_run: bool,
}

pub fn run(only: Option<Kind>, socket: Option<&str>, opts: Options) -> Result<()> {
    let entry = pick(opts.snapshot.as_deref())?;
    let running = restore::running_sessions();
    let mut plan = restore::plan(&entry.snapshot, &running, opts.restore);
    if let Some(k) = only {
        plan.instances.retain(|i| i.terminal == k.name());
    }

    println!("from {}", entry.path.display());
    for s in &plan.skipped {
        println!("  skipping {s}");
    }
    if plan.instances.is_empty() {
        println!("nothing to restore");
        return Ok(());
    }
    if opts.dry_run {
        print_plan(&plan);
        return Ok(());
    }

    let mut tabs = 0;
    let mut agents = 0;
    for inst in &plan.instances {
        match Kind::from_name(&inst.terminal) {
            Some(Kind::Kitty) => kitty::restore::execute(inst, &kitty::restore::target(socket)?)?,
            Some(Kind::Iterm2) if cfg!(target_os = "macos") => {
                iterm::restore::execute(inst, &iterm::restore::target()?)?
            }
            _ => {
                eprintln!(
                    "tabmux: can't restore {} tabs on this system; skipping them",
                    inst.terminal
                );
                continue;
            }
        }
        tabs += inst.tabs();
        agents += inst.agents();
    }
    println!("restored {tabs} tabs and resumed {agents} agent sessions");
    Ok(())
}

/// The snapshot to restore. By default, the newest one taken of terminals that
/// are no longer running: after a crash or restart, snapshots of the new
/// terminal (often a single empty tab) are not what anyone wants back.
fn pick(reference: Option<&str>) -> Result<Entry> {
    let store = Store::open_default()?;
    if let Some(r) = reference {
        return store.resolve(r);
    }
    let mut all = store.list()?.into_iter();
    let Some(newest) = all.next() else {
        bail!(
            "no snapshots yet in {} — run `tabmux save` first",
            store.dir().display()
        );
    };
    if !newest.snapshot.of_running_terminal() {
        return Ok(newest);
    }
    match all.find(|e| !e.snapshot.of_running_terminal()) {
        Some(e) => {
            println!(
                "(newest snapshot is of the terminal running now; using the last one before it — `tabmux resume latest` for the newest)"
            );
            Ok(e)
        }
        None => Ok(newest),
    }
}

fn print_plan(plan: &Plan) {
    for inst in &plan.instances {
        println!("{}", inst.terminal);
        for (oi, o) in inst.os_windows.iter().enumerate() {
            println!("  os window {}", oi + 1);
            for (ti, t) in o.tabs.iter().enumerate() {
                let active = if ti == o.active_tab { " *" } else { "" };
                let title = t.title.as_deref().map(|n| format!(" {n:?}")).unwrap_or_default();
                println!("    tab {}{active} [{}]{title}", ti + 1, t.layout);
                for (pi, p) in t.panes.iter().enumerate() {
                    let place = match &p.place {
                        Place::First => String::new(),
                        Place::After(i) => format!("after {}", i + 1),
                        Place::Split { of, vertical, bias } => {
                            format!("{} {} ({bias}%)", if *vertical { "beside" } else { "below" }, of + 1)
                        }
                    };
                    let what = match &p.script {
                        Some(s) => s.clone(),
                        None => "shell".to_string(),
                    };
                    let focus = if pi == t.focus { "*" } else { " " };
                    println!("      {focus}{} {:<14} {:<28} {what}", pi + 1, place, tilde(&p.cwd));
                }
            }
        }
    }
}
