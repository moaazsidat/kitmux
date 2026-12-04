//! A snapshot: everything needed to rebuild each terminal's windows, tabs, and
//! split panes and resume the agents in them, plus each terminal's own report
//! verbatim, so nothing it said is lost even if tabmux does not use it yet.
//!
//! The model is the same for every terminal. What only one terminal
//! understands (kitty's layout state, iTerm2's profiles) rides along in fields
//! the others leave empty.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::agent;
use crate::layout::Split;
use crate::platform;

/// Bumped when a change would stop an older tabmux from reading a snapshot.
/// Format 1 is kitmux's and imux's; see [`crate::legacy`].
pub const FORMAT: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub format: u32,
    /// The tabmux version that took it.
    pub version: String,
    pub taken_at: DateTime<Utc>,
    #[serde(default)]
    pub hostname: Option<String>,
    /// What took it: `manual` or `timer`.
    pub reason: String,
    pub instances: Vec<Instance>,
}

/// One running terminal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instance {
    /// `kitty` or `iterm2`.
    pub terminal: String,
    /// kitty's remote control address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket: Option<String>,
    /// The terminal's process, when it could be identified.
    #[serde(default)]
    pub process: Option<ProcessIdentity>,
    pub os_windows: Vec<OsWindow>,
    /// The terminal's own report, unmodified.
    pub raw: Value,
}

/// A process, named so that a reused pid or a reboot never matches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    /// When it started, in the platform's own units.
    #[serde(alias = "start_ticks", alias = "start_time_us")]
    pub start: u64,
    pub boot_id: String,
}

impl ProcessIdentity {
    pub fn of(pid: u32) -> Option<ProcessIdentity> {
        Some(ProcessIdentity {
            pid,
            start: platform::start_time(pid)?,
            boot_id: platform::boot_id()?,
        })
    }

    /// Whether this exact process is still running.
    pub fn is_running(&self) -> bool {
        ProcessIdentity::of(self.pid).as_ref() == Some(self)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsWindow {
    pub id: String,
    pub is_active: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wm_class: String,
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    /// The title the terminal showed. Informational: only `name` is restored.
    pub title: String,
    /// A name the tab was given, restored as its title.
    #[serde(default)]
    pub name: Option<String>,
    pub is_active: bool,
    /// kitty's layout name; for iTerm2, a summary of the split tree.
    pub layout: String,
    /// How the tab is split, where that is known.
    #[serde(default)]
    pub split: Option<Split>,
    /// What only this terminal understands, such as kitty's layout state.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub native: Value,
    pub panes: Vec<Pane>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pane {
    pub id: String,
    pub title: String,
    pub cwd: String,
    /// What the terminal started in the pane, usually a shell.
    pub cmdline: Vec<String>,
    pub is_focused: bool,
    /// iTerm2's profile name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default)]
    pub cols: u32,
    #[serde(default)]
    pub rows: u32,
    /// What was running in it, outermost first.
    #[serde(default)]
    pub foreground: Vec<Process>,
    /// kitty's user variables.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub user_vars: Map<String, Value>,
    /// The agent session running in the pane, if any.
    #[serde(default)]
    pub agent: Option<agent::Session>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Process {
    pub pid: u32,
    pub cmdline: Vec<String>,
    pub cwd: String,
}

impl Snapshot {
    pub fn new(instances: Vec<Instance>, reason: &str) -> Snapshot {
        Snapshot {
            format: FORMAT,
            version: env!("CARGO_PKG_VERSION").to_string(),
            taken_at: Utc::now(),
            hostname: platform::hostname(),
            reason: reason.to_string(),
            instances,
        }
    }

    pub fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.instances.iter().flat_map(|i| &i.os_windows).flat_map(|o| &o.tabs)
    }

    pub fn panes(&self) -> impl Iterator<Item = &Pane> {
        self.tabs().flat_map(|t| &t.panes)
    }

    pub fn agents(&self) -> impl Iterator<Item = &agent::Session> {
        self.panes().filter_map(|p| p.agent.as_ref())
    }

    /// The terminals in it, such as `kitty` or `kitty, iterm2`.
    pub fn terminals(&self) -> String {
        let mut kinds: Vec<&str> = self.instances.iter().map(|i| i.terminal.as_str()).collect();
        kinds.dedup();
        kinds.join(", ")
    }

    /// Whether this snapshot was taken of a terminal that is still running.
    pub fn of_running_terminal(&self) -> bool {
        self.instances
            .iter()
            .filter_map(|i| i.process.as_ref())
            .any(ProcessIdentity::is_running)
    }

    /// What a restore would rebuild, without ids, timestamps, or titles, so two
    /// snapshots of unchanged terminals compare equal.
    pub fn fingerprint(&self) -> Value {
        let tabs: Vec<Value> = self
            .tabs()
            .map(|t| {
                let panes: Vec<Value> = t
                    .panes
                    .iter()
                    .map(|p| {
                        json!({
                            "cwd": p.cwd,
                            "profile": p.profile,
                            "agent": p.agent.as_ref().map(|a| (&a.kind, &a.session_id)),
                        })
                    })
                    .collect();
                json!({
                    "name": t.name,
                    "layout": t.layout,
                    "split": t.split.as_ref().map(Split::fingerprint),
                    "panes": panes,
                })
            })
            .collect();
        Value::Array(tabs)
    }
}

impl Tab {
    /// The pane that had focus in this tab.
    pub fn focused(&self) -> Option<&Pane> {
        self.panes.iter().find(|p| p.is_focused).or(self.panes.first())
    }
}

/// The agent running among a pane's foreground processes, and the directory
/// to resume it in: the agent's own, which can differ from the shell's.
pub fn find_agent(foreground: &[Process]) -> (Option<agent::Session>, Option<String>) {
    let agent = foreground.iter().find_map(|p| agent::detect(p.pid, &p.cmdline));
    let cwd = agent
        .as_ref()
        .and_then(|a| foreground.iter().find(|p| p.pid == a.pid))
        .map(|p| p.cwd.clone())
        .filter(|c| !c.is_empty());
    (agent, cwd)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// kitty's canned `ls` and iTerm2's canned query, as one snapshot. Paths
    /// and ids are made up.
    pub fn fixture() -> Snapshot {
        let kitty = crate::terminal::kitty::capture::from_ls(
            serde_json::from_str(include_str!("../tests/fixtures/kitty-ls.json")).unwrap(),
        )
        .unwrap();
        let iterm = crate::terminal::iterm::capture::fixture();
        let mut s = Snapshot::new(vec![kitty, iterm], "manual");
        s.taken_at = "2026-01-02T03:04:05Z".parse().unwrap();
        s.hostname = Some("host".into());
        s
    }

    #[test]
    fn fingerprint_ignores_titles_and_ids() {
        let a = fixture();
        let mut b = fixture();
        b.taken_at = Utc::now();
        b.instances[0].os_windows[0].tabs[0].title = "something else".into();
        b.instances[0].os_windows[0].tabs[0].panes[0].id = "999".into();
        b.instances[1].os_windows[0].tabs[0].panes[0].id = "OTHER".into();
        assert_eq!(a.fingerprint(), b.fingerprint());

        b.instances[1].os_windows[0].tabs[0].panes[0].cwd = "/elsewhere".into();
        assert_ne!(a.fingerprint(), b.fingerprint());
    }

    #[test]
    fn round_trips_through_json() {
        let s = fixture();
        let back: Snapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.fingerprint(), s.fingerprint());
        assert_eq!(back.instances[0].raw, s.instances[0].raw);
        assert_eq!(back.terminals(), "kitty, iterm2");
    }
}
