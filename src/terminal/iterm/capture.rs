//! Turning iTerm2's state into a snapshot instance.

use anyhow::Result;
use serde_json::Value;

use super::infer::{self, PaneRect};
use super::{Client, ls};
use crate::layout::Split;
use crate::platform::tty::ProcessTable;
use crate::snapshot::{Instance, OsWindow, Pane, Process, ProcessIdentity, Tab, find_agent};

/// Takes the state of the running iTerm2.
pub fn capture(client: &Client) -> Result<Instance> {
    let raw = client.ls()?;
    let table = ProcessTable::capture();
    let mut inst = from_ls(raw, &table)?;
    inst.process = ls::parse(&inst.raw)?.pid.and_then(ProcessIdentity::of);
    anyhow::ensure!(!inst.os_windows.is_empty(), "iTerm2 has no open windows or tabs");
    Ok(inst)
}

fn from_ls(raw: Value, table: &ProcessTable) -> Result<Instance> {
    let parsed = ls::parse(&raw)?;
    let os_windows = regular_windows(&parsed.windows)
        .into_iter()
        .filter(|w| !w.tabs.is_empty())
        .map(|w| os_window(w, table))
        .collect();
    Ok(Instance {
        terminal: "iterm2".into(),
        socket: None,
        process: None,
        os_windows,
        raw,
    })
}

/// Windows other than the hotkey window, unless that is all there is.
pub fn regular_windows(windows: &[ls::Window]) -> Vec<&ls::Window> {
    let regular: Vec<_> = windows.iter().filter(|w| !w.is_hotkey_window).collect();
    if regular.is_empty() {
        windows.iter().collect()
    } else {
        regular
    }
}

fn os_window(w: &ls::Window, table: &ProcessTable) -> OsWindow {
    OsWindow {
        id: w.id.to_string(),
        is_active: w.frontmost,
        wm_class: String::new(),
        tabs: w
            .tabs
            .iter()
            .map(|t| tab(t, w.active_tab_index == Some(t.index), table))
            .collect(),
    }
}

fn tab(t: &ls::Tab, is_active: bool, table: &ProcessTable) -> Tab {
    let panes: Vec<Pane> = t
        .sessions
        .iter()
        .map(|s| pane(s, s.id == t.active_session_id, table))
        .collect();
    let rects: Vec<PaneRect<'_>> = panes
        .iter()
        .map(|p| PaneRect {
            id: &p.id,
            cols: p.cols,
            rows: p.rows,
        })
        .collect();
    let split = infer::infer(&rects);
    let layout = summary(split.as_ref(), panes.len());
    Tab {
        id: t.id.clone(),
        title: t.title.clone(),
        name: ls::tab_name(t).map(str::to_string),
        is_active,
        layout,
        split,
        native: Value::Null,
        panes,
    }
}

/// A short description of a tab's layout, such as `single`, `2v`, or `splits`.
pub fn summary(split: Option<&Split>, panes: usize) -> String {
    match split {
        Some(tree) => tree.summary(),
        None if panes <= 1 => "single".to_string(),
        None => format!("{panes} panes"),
    }
}

fn pane(s: &ls::Session, is_focused: bool, table: &ProcessTable) -> Pane {
    let tty = table.for_tty(&s.tty);
    let foreground: Vec<Process> = tty
        .foreground
        .into_iter()
        .map(|p| Process {
            pid: p.pid,
            cmdline: p.cmdline,
            cwd: p.cwd,
        })
        .collect();
    let (agent, agent_cwd) = find_agent(&foreground);
    // Without an agent, the foreground process's directory, else the shell's.
    let cwd = agent_cwd
        .or_else(|| foreground.first().map(|p| p.cwd.clone()).filter(|c| !c.is_empty()))
        .or_else(|| tty.shell_cwd.filter(|c| !c.is_empty()))
        .or_else(|| std::env::var("HOME").ok())
        .unwrap_or_default();
    Pane {
        id: s.id.clone(),
        title: s.name.clone(),
        cwd,
        cmdline: tty.shell_cmdline,
        is_focused,
        profile: s.profile.clone(),
        cols: s.cols,
        rows: s.rows,
        foreground,
        user_vars: Default::default(),
        agent,
    }
}

/// An instance from the canned iTerm2 query, with made-up directories.
#[cfg(test)]
pub fn fixture() -> Instance {
    let raw: Value = serde_json::from_str(include_str!("../../../tests/fixtures/iterm-ls.json")).unwrap();
    let mut inst = from_ls(raw, &ProcessTable::default()).unwrap();
    let cwds = [
        (0, 0, "/Users/user"),
        (1, 0, "/Users/user/src/api"),
        (1, 1, "/Users/user/src/api"),
        (2, 0, "/Users/user/src/web"),
        (2, 1, "/Users/user/src/web"),
        (2, 2, "/Users/user/src/web/docs"),
    ];
    for (ti, pi, cwd) in cwds {
        let pane = &mut inst.os_windows[0].tabs[ti].panes[pi];
        pane.cwd = cwd.to_string();
        pane.cmdline = vec!["/bin/zsh".to_string()];
    }
    inst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_iterm_and_infers_layouts() {
        let i = fixture();
        let tabs = &i.os_windows[0].tabs;
        assert_eq!(tabs.len(), 3);
        assert_eq!(tabs[0].layout, "single");
        assert_eq!(tabs[1].name.as_deref(), Some("api"));
        assert!(tabs[1].is_active);
        assert_eq!(tabs[1].layout, "2v");
        assert_eq!(tabs[2].layout, "splits");
        assert!(tabs[1].panes[0].is_focused);
    }

    #[test]
    fn prefers_the_live_title_override() {
        let raw = ls::Tab {
            id: "1".into(),
            title: "renamed".into(),
            title_override: Some("renamed".into()),
            tab_name: Some("stale".into()),
            ..Default::default()
        };
        let t = tab(&raw, false, &ProcessTable::default());
        assert_eq!(t.name.as_deref(), Some("renamed"));
    }
}
