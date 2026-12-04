//! Planning a restore.
//!
//! [`plan`] turns a snapshot into the panes to create and where each goes,
//! without touching any terminal; each terminal's backend then carries out its
//! part (`terminal::kitty::restore`, `terminal::iterm::restore`). The plan is
//! what `tabmux resume --dry-run` prints and what the tests check.

use std::collections::{HashMap, HashSet};

use crate::agent::{self, ResumeOptions};
use crate::cmd::shell_join;
use crate::layout::Split;
use crate::snapshot::{Snapshot, Tab};

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Resume the agent sessions; otherwise every pane gets a plain shell.
    pub agents: bool,
    pub resume: ResumeOptions,
    /// Restore tabs whose agent sessions are already running somewhere,
    /// giving those panes a plain shell instead of a second copy.
    pub force: bool,
}

#[derive(Debug, PartialEq)]
pub struct Plan {
    pub instances: Vec<InstancePlan>,
    /// Tabs left out, with why.
    pub skipped: Vec<String>,
}

/// What to restore into one terminal.
#[derive(Debug, PartialEq)]
pub struct InstancePlan {
    pub terminal: String,
    pub os_windows: Vec<OsWindowPlan>,
}

#[derive(Debug, PartialEq)]
pub struct OsWindowPlan {
    pub tabs: Vec<TabPlan>,
    /// Index into `tabs` of the tab to leave active.
    pub active_tab: usize,
    pub is_active: bool,
}

#[derive(Debug, PartialEq)]
pub struct TabPlan {
    pub layout: String,
    /// Set only for a tab that was given a name.
    pub title: Option<String>,
    /// In creation order; `Place` refers to earlier entries by index.
    pub panes: Vec<PanePlan>,
    /// Index into `panes` of the pane to focus.
    pub focus: usize,
}

#[derive(Debug, PartialEq)]
pub struct PanePlan {
    pub cwd: String,
    /// iTerm2's profile name.
    pub profile: String,
    /// The shell the pane runs.
    pub shell: String,
    /// What the shell runs first, then itself: resuming an agent. None is a
    /// plain shell.
    pub script: Option<String>,
    pub env: Vec<String>,
    pub place: Place,
    /// The pane's share of the tab's width and height (0.0..=1.0).
    pub width_frac: f64,
    pub height_frac: f64,
    /// The agent session this pane resumes, as `kind id`.
    pub resumes: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    /// The tab's first pane.
    First,
    /// After an earlier pane, in the layout's own order (kitty's layouts other
    /// than splits).
    After(usize),
    /// Splitting an earlier pane, side by side (`vertical`) or stacked.
    /// `bias` is the new pane's share of the space, in percent.
    Split { of: usize, vertical: bool, bias: u8 },
}

impl Plan {
    #[cfg(test)]
    pub fn tabs(&self) -> usize {
        self.instances.iter().map(InstancePlan::tabs).sum()
    }

    #[cfg(test)]
    pub fn agents(&self) -> usize {
        self.instances.iter().map(InstancePlan::agents).sum()
    }
}

impl InstancePlan {
    pub fn tabs(&self) -> usize {
        self.os_windows.iter().map(|o| o.tabs.len()).sum()
    }

    /// How many agent sessions it resumes.
    pub fn agents(&self) -> usize {
        self.os_windows
            .iter()
            .flat_map(|o| &o.tabs)
            .flat_map(|t| &t.panes)
            .filter(|p| p.resumes.is_some())
            .count()
    }
}

impl PanePlan {
    /// The command line that runs this pane, with `flag` to make the shell run
    /// a script (`-ic`, `-ilc`). None is the terminal's default shell.
    pub fn argv(&self, flag: &str) -> Option<Vec<String>> {
        let script = self.script.as_ref()?;
        Some(vec![self.shell.clone(), flag.to_string(), script.clone()])
    }
}

/// What restoring `snap` would create. `running` is the agent sessions running
/// now, as `(kind, id)`; tabs holding one are left out unless forced.
pub fn plan(snap: &Snapshot, running: &HashSet<(String, String)>, opts: Options) -> Plan {
    let mut out = Plan {
        instances: Vec::new(),
        skipped: Vec::new(),
    };
    for inst in &snap.instances {
        let mut os_windows = Vec::new();
        for o in &inst.os_windows {
            let mut tabs = Vec::new();
            let mut active_tab = 0;
            for t in &o.tabs {
                let live: Vec<String> = t
                    .panes
                    .iter()
                    .filter_map(|p| p.agent.as_ref())
                    .filter(|a| running.contains(&(a.kind.clone(), a.session_id.clone())))
                    .map(|a| format!("{} {}", a.kind, a.session_id))
                    .collect();
                if !live.is_empty() && !opts.force {
                    out.skipped.push(format!(
                        "tab {:?}: {} already running (--force restores it with a shell in its place)",
                        t.name.as_deref().unwrap_or(&t.title),
                        live.join(", ")
                    ));
                    continue;
                }
                if t.is_active {
                    active_tab = tabs.len();
                }
                tabs.push(plan_tab(t, &inst.terminal, running, opts));
            }
            if !tabs.is_empty() {
                os_windows.push(OsWindowPlan {
                    tabs,
                    active_tab,
                    is_active: o.is_active,
                });
            }
        }
        if !os_windows.is_empty() {
            out.instances.push(InstancePlan {
                terminal: inst.terminal.clone(),
                os_windows,
            });
        }
    }
    out
}

fn plan_tab(t: &Tab, terminal: &str, running: &HashSet<(String, String)>, opts: Options) -> TabPlan {
    // kitty's own layouts place windows in order; iTerm2 only splits.
    let order = pane_order(t, terminal == "kitty");
    let focused_id = t.focused().map(|p| p.id.as_str());
    let mut panes = Vec::new();
    let mut focus = 0;
    for step in order {
        let p = &t.panes[step.pane];
        if Some(p.id.as_str()) == focused_id {
            focus = panes.len();
        }
        let shell = shell_for(&p.cmdline);
        let agent = p
            .agent
            .as_ref()
            .filter(|_| opts.agents)
            .filter(|a| !running.contains(&(a.kind.clone(), a.session_id.clone())));
        let (script, env, resumes) = match agent {
            Some(a) => {
                let cmd = shell_join(&a.resume_command(opts.resume));
                (
                    Some(format!("{cmd}; exec {}", shell_join(std::slice::from_ref(&shell)))),
                    a.env.clone(),
                    Some(format!("{} {}", a.kind, a.session_id)),
                )
            }
            None => (None, Vec::new(), None),
        };
        panes.push(PanePlan {
            cwd: p.cwd.clone(),
            profile: p.profile.clone(),
            shell,
            script,
            env,
            place: step.place,
            width_frac: step.width_frac,
            height_frac: step.height_frac,
            resumes,
        });
    }
    TabPlan {
        layout: t.layout.clone(),
        title: t.name.clone(),
        panes,
        focus,
    }
}

/// The shell to run an agent under: the pane's own if it was started with a
/// known shell, else `$SHELL`. A login shell's leading `-` is dropped.
fn shell_for(cmdline: &[String]) -> String {
    const SHELLS: &[&str] = &["bash", "zsh", "fish", "sh", "dash", "ksh"];
    let own = cmdline
        .first()
        .filter(|c| SHELLS.contains(&c.rsplit('/').next().unwrap_or(c).trim_start_matches('-')));
    match own {
        Some(s) => s.trim_start_matches('-').to_string(),
        None => std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string()),
    }
}

struct Step {
    /// Index into the tab's panes.
    pane: usize,
    place: Place,
    width_frac: f64,
    height_frac: f64,
}

/// The order to create a tab's panes in, with where each goes. A split tree is
/// rebuilt split by split; panes outside it go after the last pane (`after`)
/// or split off beside it.
fn pane_order(t: &Tab, after: bool) -> Vec<Step> {
    let index: HashMap<&str, usize> = t.panes.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
    let mut out: Vec<Step> = Vec::new();
    let mut pos: HashMap<usize, usize> = HashMap::new();

    if let Some(tree) = t.split.as_ref().and_then(|s| Node::resolve(s, &index)) {
        let mut fracs = HashMap::new();
        tree.fracs(1.0, 1.0, &mut fracs);
        let first = tree.first();
        let (width_frac, height_frac) = fracs.get(&first).copied().unwrap_or((1.0, 1.0));
        pos.insert(first, 0);
        out.push(Step {
            pane: first,
            place: Place::First,
            width_frac,
            height_frac,
        });
        tree.emit(first, &fracs, &mut pos, &mut out);
    }

    for i in 0..t.panes.len() {
        if pos.contains_key(&i) {
            continue;
        }
        let place = match out.len() {
            0 => Place::First,
            n if after => Place::After(n - 1),
            n => Place::Split {
                of: n - 1,
                vertical: true,
                bias: 50,
            },
        };
        pos.insert(i, out.len());
        out.push(Step {
            pane: i,
            place,
            width_frac: 1.0 / (t.panes.len().max(1) as f64),
            height_frac: 1.0,
        });
    }
    out
}

/// A split tree with leaves resolved to pane indexes.
enum Node {
    Leaf(usize),
    Split {
        vertical: bool,
        bias: f64,
        first: Box<Node>,
        second: Box<Node>,
    },
}

impl Node {
    /// Resolves leaves, dropping those for panes that are gone.
    fn resolve(tree: &Split, index: &HashMap<&str, usize>) -> Option<Node> {
        match tree {
            Split::Leaf { pane } => index.get(pane.as_str()).map(|&i| Node::Leaf(i)),
            Split::Split {
                vertical,
                bias,
                first,
                second,
            } => match (Node::resolve(first, index), Node::resolve(second, index)) {
                (Some(a), Some(b)) => Some(Node::Split {
                    vertical: *vertical,
                    bias: *bias,
                    first: Box::new(a),
                    second: Box::new(b),
                }),
                (Some(n), None) | (None, Some(n)) => Some(n),
                (None, None) => None,
            },
        }
    }

    fn first(&self) -> usize {
        match self {
            Node::Leaf(i) => *i,
            Node::Split { first, .. } => first.first(),
        }
    }

    /// Each pane's share of the tab's width and height.
    fn fracs(&self, w: f64, h: f64, out: &mut HashMap<usize, (f64, f64)>) {
        match self {
            Node::Leaf(i) => {
                out.insert(*i, (w, h));
            }
            Node::Split {
                vertical,
                bias,
                first,
                second,
            } => {
                if *vertical {
                    first.fracs(w * bias, h, out);
                    second.fracs(w * (1.0 - bias), h, out);
                } else {
                    first.fracs(w, h * bias, out);
                    second.fracs(w, h * (1.0 - bias), out);
                }
            }
        }
    }

    /// Emits the panes of this subtree after its first, which already exists.
    /// Splitting the first pane of `first` makes the split; each side then
    /// grows from its own first pane. `pos` maps panes to their place in `out`.
    fn emit(
        &self,
        first_pane: usize,
        fracs: &HashMap<usize, (f64, f64)>,
        pos: &mut HashMap<usize, usize>,
        out: &mut Vec<Step>,
    ) {
        if let Node::Split {
            vertical,
            bias,
            first,
            second,
        } = self
        {
            let second_pane = second.first();
            let share = ((1.0 - bias) * 100.0).round().clamp(1.0, 99.0) as u8;
            let (width_frac, height_frac) = fracs.get(&second_pane).copied().unwrap_or((1.0, 1.0));
            pos.insert(second_pane, out.len());
            out.push(Step {
                pane: second_pane,
                place: Place::Split {
                    of: pos[&first_pane],
                    vertical: *vertical,
                    bias: share,
                },
                width_frac,
                height_frac,
            });
            first.emit(first_pane, fracs, pos, out);
            second.emit(second_pane, fracs, pos, out);
        }
    }
}

/// The agent sessions running on this machine now.
pub fn running_sessions() -> HashSet<(String, String)> {
    agent::running().into_iter().map(|s| (s.kind, s.session_id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::tests::fixture;
    use serde_json::json;

    const OPTS: Options = Options {
        agents: true,
        resume: ResumeOptions { continue_turn: false },
        force: false,
    };

    fn with_agents() -> Snapshot {
        let mut s = fixture();
        let tabs = &mut s.instances[0].os_windows[0].tabs;
        tabs[1].panes[0].agent = Some(agent::Session {
            kind: "claude".into(),
            session_id: "c-1".into(),
            pid: 1,
            cmdline: vec!["claude".into(), "--model".into(), "opus".into()],
            env: vec!["CLAUDE_CONFIG_DIR=/home/user/.claude-work".into()],
            resume: vec![],
        });
        tabs[2].panes[0].agent = Some(agent::Session {
            kind: "omp".into(),
            session_id: "o-1".into(),
            pid: 2,
            cmdline: vec!["omp".into()],
            env: vec![],
            resume: vec![],
        });
        s.instances[1].os_windows[0].tabs[1].panes[0].agent = Some(agent::Session {
            kind: "claude".into(),
            session_id: "c-2".into(),
            pid: 3,
            cmdline: vec!["claude".into()],
            env: vec![],
            resume: vec![],
        });
        s
    }

    fn kitty(p: &Plan) -> &OsWindowPlan {
        &p.instances[0].os_windows[0]
    }

    fn iterm(p: &Plan) -> &OsWindowPlan {
        &p.instances[1].os_windows[0]
    }

    #[test]
    fn plans_every_terminal_tab_and_pane() {
        let p = plan(&with_agents(), &HashSet::new(), OPTS);
        assert!(p.skipped.is_empty());
        assert_eq!(p.instances.len(), 2);
        assert_eq!(p.instances[0].terminal, "kitty");
        assert_eq!(p.instances[1].terminal, "iterm2");
        assert_eq!(p.tabs(), 6);
        assert_eq!(p.agents(), 3);

        let o = kitty(&p);
        assert_eq!(o.active_tab, 1);
        assert_eq!(
            o.tabs.iter().map(|t| t.layout.as_str()).collect::<Vec<_>>(),
            ["fat", "grid", "splits"]
        );
        // Only a named tab gets a title.
        assert_eq!(o.tabs[0].title, None);
        assert_eq!(o.tabs[1].title.as_deref(), Some("api"));
        assert_eq!(iterm(&p).tabs[1].title.as_deref(), Some("api"));
    }

    #[test]
    fn resumes_agents_under_a_shell() {
        let p = plan(&with_agents(), &HashSet::new(), OPTS);
        let w = &kitty(&p).tabs[1].panes[0];
        assert_eq!(w.resumes.as_deref(), Some("claude c-1"));
        assert_eq!(
            w.argv("-ic").unwrap(),
            ["/bin/zsh", "-ic", "claude --model opus --resume c-1; exec /bin/zsh"]
        );
        assert_eq!(w.env, ["CLAUDE_CONFIG_DIR=/home/user/.claude-work"]);
        // A pane with no agent gets the default shell.
        assert_eq!(kitty(&p).tabs[1].panes[1].argv("-ic"), None);

        let restore = Options {
            resume: ResumeOptions { continue_turn: true },
            ..OPTS
        };
        let p = plan(&with_agents(), &HashSet::new(), restore);
        let w = &kitty(&p).tabs[2].panes[0];
        assert_eq!(w.script.as_deref(), Some("omp --restore o-1; exec /bin/zsh"));
    }

    #[test]
    fn without_agents_every_pane_is_a_shell() {
        let p = plan(&with_agents(), &HashSet::new(), Options { agents: false, ..OPTS });
        assert_eq!(p.agents(), 0);
        let all: Vec<_> = p
            .instances
            .iter()
            .flat_map(|i| &i.os_windows)
            .flat_map(|o| &o.tabs)
            .flat_map(|t| &t.panes)
            .collect();
        assert_eq!(all.len(), 12);
        assert!(all.iter().all(|w| w.script.is_none()));
    }

    #[test]
    fn skips_tabs_whose_agents_are_running() {
        let running: HashSet<_> = [("claude".to_string(), "c-1".to_string())].into();
        let p = plan(&with_agents(), &running, OPTS);
        assert_eq!(kitty(&p).tabs.len(), 2);
        assert_eq!(p.skipped.len(), 1);
        assert!(p.skipped[0].contains("claude c-1"), "{}", p.skipped[0]);

        let p = plan(&with_agents(), &running, Options { force: true, ..OPTS });
        let tab = &kitty(&p).tabs[1];
        assert_eq!(tab.panes[0].script, None, "a running session is never started twice");
    }

    fn places(t: &TabPlan) -> Vec<(&str, Place)> {
        t.panes.iter().map(|w| (w.cwd.as_str(), w.place.clone())).collect()
    }

    #[test]
    fn rebuilds_kitty_split_trees() {
        let p = plan(&with_agents(), &HashSet::new(), OPTS);
        let tab = &kitty(&p).tabs[2];
        // pairs: { one: 4, two: { horizontal: false, bias: 0.7, one: 5, two: 6 } }
        assert_eq!(
            places(tab),
            [
                ("/home/user/src/web", Place::First),
                (
                    "/home/user/src/web",
                    Place::Split {
                        of: 0,
                        vertical: true,
                        bias: 50
                    }
                ),
                (
                    "/home/user/src/web/docs",
                    Place::Split {
                        of: 1,
                        vertical: false,
                        bias: 30
                    }
                ),
            ]
        );
        assert_eq!(tab.focus, 2);
    }

    #[test]
    fn other_kitty_layouts_keep_window_order() {
        let p = plan(&with_agents(), &HashSet::new(), OPTS);
        let tab = &kitty(&p).tabs[1];
        assert_eq!(tab.panes[0].place, Place::First);
        assert_eq!(tab.panes[1].place, Place::After(0));
        assert_eq!(tab.focus, 0);
    }

    #[test]
    fn rebuilds_iterm_split_trees() {
        let p = plan(&with_agents(), &HashSet::new(), OPTS);
        let tab = &iterm(&p).tabs[1];
        assert_eq!(tab.panes.len(), 2);
        assert!(matches!(
            tab.panes[1].place,
            Place::Split {
                of: 0,
                vertical: true,
                ..
            }
        ));
        assert_eq!(
            tab.panes[0].script.as_deref(),
            Some("claude --resume c-2; exec /bin/zsh")
        );
        let fracs: f64 = tab.panes.iter().map(|p| p.width_frac).sum();
        assert!((fracs - 1.0).abs() < 0.01, "{fracs}");
    }

    #[test]
    fn nested_splits_grow_from_each_side() {
        // A 2x2 grid of splits: columns first, then each column split in two.
        let mut s = fixture();
        let tab = &mut s.instances[0].os_windows[0].tabs[2];
        let mut extra = tab.panes[0].clone();
        extra.id = "7".into();
        tab.panes.push(extra);
        tab.native["pairs"] = json!({
            "one": { "horizontal": false, "one": 4, "two": 5 },
            "two": { "horizontal": false, "one": 6, "two": 7 },
        });
        tab.split = crate::terminal::kitty::capture::split(&tab.layout, &tab.native, &tab.panes);
        let order: Vec<(usize, Place)> = pane_order(tab, true).into_iter().map(|s| (s.pane, s.place)).collect();
        let split = |of, vertical| Place::Split { of, vertical, bias: 50 };
        // Each split names the pane it splits by when that pane was created:
        // the right column's bottom pane splits the right column's top, the
        // second pane created.
        assert_eq!(
            order,
            [
                (0, Place::First),
                (2, split(0, true)),
                (1, split(0, false)),
                (3, split(1, false)),
            ]
        );
    }
}
