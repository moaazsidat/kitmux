//! Turning kitty's `ls` into a snapshot instance.

use anyhow::Result;
use serde_json::Value;

use super::{Client, ls};
use crate::layout::{self, Split};
use crate::platform;
use crate::snapshot::{Instance, OsWindow, Pane, Process, ProcessIdentity, Tab, find_agent};

/// The tab name `tabmux tab name` records, as a kitty user variable on the
/// tab's windows. A tab's title is otherwise whatever its program last set, so
/// only a name given this way is restored.
pub const TAB_NAME_VAR: &str = "tabmux_tab_name";
/// What kitmux called it.
const OLD_TAB_NAME_VAR: &str = "kitmux_tab_name";

/// Takes the state of the kitty `client` talks to.
pub fn capture(client: &Client) -> Result<Instance> {
    let mut inst = from_ls(client.ls()?)?;
    inst.socket = Some(client.addr.to_string());
    // kitty is the parent of the process it starts in each window.
    inst.process = ls::parse(&inst.raw)?
        .iter()
        .flat_map(|o| &o.tabs)
        .flat_map(|t| &t.windows)
        .find_map(|w| platform::ppid(w.pid))
        .and_then(ProcessIdentity::of);
    Ok(inst)
}

/// An instance from kitty's `ls` output alone.
pub fn from_ls(raw: Value) -> Result<Instance> {
    let os_windows = ls::parse(&raw)?.into_iter().map(os_window).collect();
    Ok(Instance {
        terminal: "kitty".into(),
        socket: None,
        process: None,
        os_windows,
        raw,
    })
}

fn os_window(o: ls::OsWindow) -> OsWindow {
    OsWindow {
        id: o.id.to_string(),
        is_active: o.is_active || o.is_focused,
        wm_class: o.wm_class,
        tabs: o.tabs.into_iter().map(tab).collect(),
    }
}

fn tab(t: ls::Tab) -> Tab {
    let panes: Vec<Pane> = t.windows.into_iter().map(pane).collect();
    let name = panes
        .iter()
        .find_map(|p| tab_name(&p.user_vars))
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    Tab {
        id: t.id.to_string(),
        title: t.title,
        name,
        is_active: t.is_active,
        split: split(&t.layout, &t.layout_state, &panes),
        layout: t.layout,
        native: t.layout_state,
        panes,
    }
}

/// The name kitty's user variables give a tab, if any.
pub fn tab_name(vars: &serde_json::Map<String, Value>) -> Option<&str> {
    [TAB_NAME_VAR, OLD_TAB_NAME_VAR]
        .iter()
        .find_map(|k| vars.get(*k)?.as_str())
}

/// The split tree of a splits layout. Other layouts arrange windows by their
/// order alone.
pub fn split(layout: &str, layout_state: &Value, panes: &[Pane]) -> Option<Split> {
    if layout != "splits" {
        return None;
    }
    let groups = layout::kitty_groups(layout_state);
    let group_pane = |g: u64| {
        let id = groups.get(&g).copied().unwrap_or(g).to_string();
        panes.iter().any(|p| p.id == id).then_some(id)
    };
    layout::from_kitty_pairs(layout_state.get("pairs")?, &group_pane)
}

fn pane(w: ls::Window) -> Pane {
    let foreground: Vec<Process> = w
        .foreground_processes
        .into_iter()
        .map(|p| Process {
            pid: p.pid,
            cmdline: p.cmdline,
            cwd: p.cwd,
        })
        .collect();
    let (agent, agent_cwd) = find_agent(&foreground);
    Pane {
        id: w.id.to_string(),
        title: w.title,
        cwd: agent_cwd.unwrap_or(w.cwd),
        cmdline: w.cmdline,
        is_focused: w.is_focused || w.is_active,
        profile: String::new(),
        cols: 0,
        rows: 0,
        foreground,
        user_vars: w.user_vars,
        agent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance() -> Instance {
        from_ls(serde_json::from_str(include_str!("../../../tests/fixtures/kitty-ls.json")).unwrap()).unwrap()
    }

    #[test]
    fn reads_kittys_ls() {
        let i = instance();
        let tabs = &i.os_windows[0].tabs;
        assert_eq!(tabs.len(), 3);
        assert_eq!(tabs[0].layout, "fat");
        assert_eq!(tabs[0].split, None);
        assert_eq!(tabs[1].name.as_deref(), Some("api"));
        assert!(tabs[1].is_active);
        assert_eq!(tabs[2].layout, "splits");
        assert_eq!(tabs[2].split.as_ref().unwrap().summary(), "splits");
        let p = &tabs[1].panes[0];
        assert_eq!(p.cwd, "/home/user/src/api");
        assert!(p.is_focused);
    }
}
