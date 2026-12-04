//! Naming and listing iTerm2's tabs.

use anyhow::{Result, anyhow, bail};

use super::capture::regular_windows;
use super::{Client, ls};
use crate::cmd::tab::ask;
use crate::cmd::tilde;
use crate::platform::tty::ProcessTable;

/// Names a tab. The name becomes the tab's title (`tab.titleOverride`) and is
/// recorded in `user.tabmux_tab_name` on its sessions so `tabmux save` knows it
/// was chosen and `tabmux resume` gives it back. An empty name clears it; no
/// name asks for one.
pub fn name(tab: Option<&str>, name: Option<String>) -> Result<()> {
    let client = require_running()?;
    let state = ls::parse(&client.ls()?)?;
    let here = ls::current_session_id();
    let target = find(&state.windows, tab, here.as_deref())?;

    let name = match name {
        Some(name) => name,
        None => match ask(&current(target))? {
            Some(name) => name,
            None => return Ok(()),
        },
    };

    client.set_tab_name(&target.id, &name)?;
    if name.is_empty() {
        println!("tab {} unnamed", target.id);
    } else {
        println!("tab {} named {name:?}", target.id);
    }
    Ok(())
}

/// Lists the open tabs by position, with their names.
pub fn ls() -> Result<()> {
    let client = require_running()?;
    let state = ls::parse(&client.ls()?)?;
    let table = ProcessTable::capture();
    let windows = regular_windows(&state.windows);

    for (i, w) in windows.iter().enumerate() {
        if windows.len() > 1 {
            println!("window {}", i + 1);
        }
        for (pos, t) in w.tabs.iter().enumerate() {
            let active = w.active_tab_index == Some(t.index);
            let mark = if active { '*' } else { ' ' };
            let name = match named(t) {
                Some(n) => format!("{n:?}"),
                None => format!("({})", t.title),
            };
            let focused_sess = t
                .sessions
                .iter()
                .find(|s| s.id == t.active_session_id)
                .or(t.sessions.first());
            let cwd = focused_sess
                .and_then(|s| {
                    let tp = table.for_tty(&s.tty);
                    tp.foreground
                        .first()
                        .map(|p| p.cwd.clone())
                        .filter(|c| !c.is_empty())
                        .or(tp.shell_cwd)
                })
                .map(|c| tilde(&c))
                .unwrap_or_default();
            println!("{mark} {:>2}  id:{:<4} {name}  {cwd}", pos + 1, t.id);
        }
    }
    Ok(())
}

fn require_running() -> Result<Client> {
    let client = Client::new();
    if !client.is_running()? {
        bail!("iTerm2 is not running");
    }
    Ok(client)
}

/// The tab `spec` picks: a 1-based position in its window or `id:N`. Without
/// one, the tab holding session `here`, else the frontmost window's active tab.
fn find<'a>(windows: &'a [ls::Window], spec: Option<&str>, here: Option<&str>) -> Result<&'a ls::Tab> {
    let all = || windows.iter().flat_map(|w| &w.tabs);
    let home = || {
        here.and_then(|sid| {
            windows
                .iter()
                .find(|w| w.tabs.iter().any(|t| t.sessions.iter().any(|s| s.id == sid)))
        })
        .or_else(|| windows.iter().find(|w| w.frontmost && !w.is_hotkey_window))
        .or_else(|| windows.iter().find(|w| !w.is_hotkey_window))
        .or(windows.first())
    };
    let tab = match spec {
        Some(spec) => {
            if let Some(id) = spec.strip_prefix("id:") {
                if id.is_empty() {
                    bail!("bad tab id {id:?}");
                }
                all().find(|t| t.id == id)
            } else {
                let pos: usize = spec
                    .parse()
                    .ok()
                    .filter(|&p| p > 0)
                    .ok_or_else(|| anyhow!("--tab takes a position like 2 or an id like id:7, not {spec:?}"))?;
                home().and_then(|w| w.tabs.get(pos - 1))
            }
        }
        None => here
            .and_then(|sid| all().find(|t| t.sessions.iter().any(|s| s.id == sid)))
            .or_else(|| {
                home().and_then(|w| {
                    w.tabs
                        .iter()
                        .find(|t| w.active_tab_index == Some(t.index))
                        .or(w.tabs.first())
                })
            }),
    };
    tab.ok_or_else(|| anyhow!("no such tab"))
}

/// The name the tab was given, if any.
fn named(t: &ls::Tab) -> Option<&str> {
    ls::tab_name(t)
}

fn current(t: &ls::Tab) -> String {
    named(t).unwrap_or(&t.title).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows() -> Vec<ls::Window> {
        ls::parse(&serde_json::from_str(include_str!("../../../tests/fixtures/iterm-ls.json")).unwrap())
            .unwrap()
            .windows
    }

    #[test]
    fn finds_tabs() {
        let wins = windows();
        let id = |spec, here| find(&wins, spec, here).map(|t| t.id.as_str()).ok();
        assert_eq!(id(None, None), Some("2"));
        assert_eq!(id(None, Some("S-5")), Some("3"));
        assert_eq!(id(Some("1"), None), Some("1"));
        assert_eq!(id(Some("3"), Some("S-1")), Some("3"));
        assert_eq!(id(Some("id:3"), None), Some("3"));
        assert_eq!(id(Some("4"), None), None);
        assert_eq!(id(Some("0"), None), None);
        assert_eq!(id(Some("api"), None), None);
    }

    #[test]
    fn reads_names() {
        let wins = windows();
        let names: Vec<_> = wins[0].tabs.iter().map(named).collect();
        assert_eq!(names, [None, Some("api"), None]);
    }
}
