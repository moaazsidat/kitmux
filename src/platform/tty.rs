//! The processes on a terminal's tty, for terminals that report a pane's tty
//! rather than what runs in it (iTerm2).

use std::collections::{HashMap, HashSet};

use super::{all_entries, cmdline, cwd, exe_path};

/// Summary of one running process from `libproc`.
#[derive(Debug, Clone)]
pub struct ProcEntry {
    pub pid: u32,
    pub ppid: u32,
    pub pgid: u32,
    pub tdev: u32,
    pub tpgid: u32,
    /// Start time in microseconds since the Unix epoch.
    pub start_time_us: u64,
    pub is_zombie: bool,
}

/// A point-in-time snapshot of the system's process table.
#[derive(Debug, Default)]
pub struct ProcessTable {
    entries: Vec<ProcEntry>,
}

/// Processes associated with one terminal tty.
#[derive(Debug, Default)]
pub struct TtyProcesses {
    /// The shell (or root command) started in the pane, if found.
    pub shell_cmdline: Vec<String>,
    pub shell_cwd: Option<String>,
    /// Processes in the tty's foreground process group, outermost first.
    pub foreground: Vec<ForegroundProc>,
}

#[derive(Debug, Clone)]
pub struct ForegroundProc {
    pub pid: u32,
    pub cmdline: Vec<String>,
    pub cwd: String,
}

impl ProcessTable {
    pub fn capture() -> ProcessTable {
        ProcessTable { entries: all_entries() }
    }

    /// Finds the shell and foreground process group attached to `tty` (e.g. `/dev/ttys001`).
    pub fn for_tty(&self, tty: &str) -> TtyProcesses {
        let Some(rdev) = tty_rdev(tty) else {
            return TtyProcesses::default();
        };
        let on_tty: Vec<&ProcEntry> = self.entries.iter().filter(|e| !e.is_zombie && e.tdev == rdev).collect();
        if on_tty.is_empty() {
            return TtyProcesses::default();
        }

        let tty_pids: HashSet<u32> = on_tty.iter().map(|e| e.pid).collect();

        // Pick the foreground process group reported by the kernel for this tty.
        let tpgid = on_tty.iter().map(|e| e.tpgid).find(|&g| g > 0).unwrap_or(0);

        let fg_entries: Vec<&ProcEntry> = if tpgid > 0 {
            on_tty.iter().copied().filter(|e| e.pgid == tpgid).collect()
        } else {
            Vec::new()
        };
        let ordered_fg = order_outermost_first(&fg_entries);
        let foreground: Vec<ForegroundProc> = ordered_fg
            .into_iter()
            .filter_map(|e| {
                let cmdline = cmdline(e.pid)?;
                let cwd = cwd(e.pid).unwrap_or_default();
                Some(ForegroundProc {
                    pid: e.pid,
                    cmdline,
                    cwd,
                })
            })
            .collect();

        // Find the pane's shell: the root process on the tty whose parent is
        // outside the tty (not orphaned to launchd/pid 1). If that root is
        // `/usr/bin/login`, step down to its child shell.
        let mut roots: Vec<&ProcEntry> = on_tty
            .iter()
            .copied()
            .filter(|e| e.ppid != 1 && !tty_pids.contains(&e.ppid))
            .collect();
        roots.sort_by_key(|e| (e.start_time_us, e.pid));

        let shell_entry = roots.first().copied().map(|root| {
            let root_cmd = cmdline(root.pid).unwrap_or_default();
            let is_login = root_cmd
                .first()
                .map(|a| a.rsplit('/').next().unwrap_or(a) == "login")
                .unwrap_or(false);
            if is_login {
                let mut children: Vec<&ProcEntry> = on_tty.iter().copied().filter(|e| e.ppid == root.pid).collect();
                children.sort_by_key(|e| (e.start_time_us, e.pid));
                children.first().copied().unwrap_or(root)
            } else {
                root
            }
        });

        let (shell_cmdline, shell_cwd) = match shell_entry {
            Some(s) => {
                let mut cmd = cmdline(s.pid).unwrap_or_default();
                // On macOS, login shells have argv[0] = "-zsh" without a path;
                // resolve the executable path so resuming works even with a
                // minimal PATH.
                if let Some(first) = cmd.first_mut()
                    && !first.contains('/')
                    && let Some(exe) = exe_path(s.pid)
                {
                    *first = exe;
                }
                (cmd, cwd(s.pid))
            }
            None => (Vec::new(), None),
        };

        TtyProcesses {
            shell_cmdline,
            shell_cwd,
            foreground,
        }
    }
}

/// Orders processes outermost-first (ancestors before descendants), breaking ties
/// by start time then pid.
fn order_outermost_first<'a>(procs: &[&'a ProcEntry]) -> Vec<&'a ProcEntry> {
    let by_pid: HashMap<u32, &'a ProcEntry> = procs.iter().map(|e| (e.pid, *e)).collect();
    let depth = |mut pid: u32| -> usize {
        let mut d = 0;
        let mut seen = HashSet::new();
        while let Some(e) = by_pid.get(&pid) {
            if !by_pid.contains_key(&e.ppid) || !seen.insert(e.ppid) {
                break;
            }
            d += 1;
            pid = e.ppid;
        }
        d
    };
    let mut out = procs.to_vec();
    out.sort_by_key(|e| (depth(e.pid), e.start_time_us, e.pid));
    out
}

fn tty_rdev(tty: &str) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    if tty.is_empty() {
        return None;
    }
    let meta = std::fs::metadata(tty).ok()?;
    Some(meta.rdev() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_foreground_outermost_first() {
        let child = ProcEntry {
            pid: 20,
            ppid: 10,
            pgid: 10,
            tdev: 1,
            tpgid: 10,
            start_time_us: 200,
            is_zombie: false,
        };
        let parent = ProcEntry {
            pid: 10,
            ppid: 5,
            pgid: 10,
            tdev: 1,
            tpgid: 10,
            start_time_us: 100,
            is_zombie: false,
        };
        let grandchild = ProcEntry {
            pid: 30,
            ppid: 20,
            pgid: 10,
            tdev: 1,
            tpgid: 10,
            start_time_us: 300,
            is_zombie: false,
        };
        let ordered = order_outermost_first(&[&grandchild, &child, &parent]);
        let pids: Vec<u32> = ordered.into_iter().map(|e| e.pid).collect();
        assert_eq!(pids, [10, 20, 30]);
    }
}
