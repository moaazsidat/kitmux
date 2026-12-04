//! Carrying out a restore plan in iTerm2, through its scripting interface.

use anyhow::Result;
use serde_json::{Value, json};

use super::{Client, ls};
use crate::restore::{InstancePlan, PanePlan, Place};

/// Where restored tabs go.
pub struct Target {
    pub client: Client,
    /// The window that gets the snapshot's first OS window, if not whichever
    /// is frontmost.
    pub window_id: Option<i64>,
    /// Sessions to close once done: the blank window an iTerm2 tabmux started
    /// opens with.
    pub bootstrap: Vec<String>,
}

/// The iTerm2 to restore into. If it isn't running, it is started.
pub fn target() -> Result<Target> {
    let client = Client::new();
    if !client.is_running()? {
        println!("starting iTerm2");
        let bootstrap = client.launch_iterm2()?;
        return Ok(Target {
            client,
            window_id: None,
            bootstrap,
        });
    }
    // Run from inside iTerm2: tabs go into the window tabmux was run in.
    let window_id = ls::current_session_id().and_then(|sid| {
        let state = ls::parse(&client.ls().ok()?).ok()?;
        state
            .windows
            .iter()
            .find(|w| w.tabs.iter().any(|t| t.sessions.iter().any(|s| s.id == sid)))
            .map(|w| w.id)
    });
    Ok(Target {
        client,
        window_id,
        bootstrap: Vec::new(),
    })
}

/// Creates what `plan` describes.
pub fn execute(plan: &InstancePlan, target: &Target) -> Result<()> {
    // Focus the snapshot's active OS window last, so it ends up on top.
    let mut order: Vec<usize> = (0..plan.os_windows.len()).collect();
    order.sort_by_key(|i| plan.os_windows[*i].is_active);

    let os_windows: Vec<Value> = order
        .into_iter()
        .map(|oi| {
            let o = &plan.os_windows[oi];
            let tabs: Vec<Value> = o
                .tabs
                .iter()
                .map(|t| {
                    let panes: Vec<Value> = t
                        .panes
                        .iter()
                        .map(|p| {
                            let place = match &p.place {
                                Place::First => json!({ "kind": "first" }),
                                Place::Split { of, vertical, bias } => json!({
                                    "kind": "split",
                                    "of": of,
                                    "vertical": vertical,
                                    "bias": bias,
                                }),
                                // iTerm2 has no layouts of its own to place by.
                                Place::After(of) => json!({
                                    "kind": "split",
                                    "of": of,
                                    "vertical": true,
                                    "bias": 50,
                                }),
                            };
                            json!({
                                "profile": if p.profile.is_empty() { Value::Null } else { json!(p.profile) },
                                "command": launch_command(p),
                                "place": place,
                                "width_frac": p.width_frac,
                                "height_frac": p.height_frac,
                            })
                        })
                        .collect();
                    json!({
                        "title": t.title,
                        "focus": t.focus,
                        "panes": panes,
                    })
                })
                .collect();
            json!({
                "into_target": oi == 0,
                "active_tab": o.active_tab,
                "tabs": tabs,
            })
        })
        .collect();

    let spec = json!({
        "target_window_id": target.window_id,
        "os_windows": os_windows,
    });
    target.client.restore(&spec)?;
    // Closing the blank window iTerm2 opened with.
    let _ = target.client.close_sessions(&target.bootstrap);
    Ok(())
}

/// The shell flag for running a script: interactive, and login where the shell
/// supports it, so macOS login profiles (`~/.zprofile`, Homebrew's PATH) load.
fn shell_flag(shell: &str) -> &'static str {
    let base = shell.rsplit('/').next().unwrap_or(shell);
    if matches!(base, "zsh" | "bash" | "fish") {
        "-ilc"
    } else {
        "-ic"
    }
}

/// The command iTerm2 runs for one pane.
///
/// iTerm2 splits `command` with its own whitespace and quote rules, not a
/// shell's, so the `/bin/sh -c` script stays constant and the directory, shell,
/// and agent command go in as quoted positional arguments.
pub fn launch_command(p: &PanePlan) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !p.env.is_empty() {
        parts.push("/usr/bin/env".to_string());
        parts.extend(p.env.iter().map(|kv| quote(kv)));
    }
    parts.push("/bin/sh".to_string());
    parts.push("-c".to_string());
    let cwd = if p.cwd.is_empty() {
        std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
    } else {
        p.cwd.clone()
    };
    match &p.script {
        Some(script) => {
            let flag = shell_flag(&p.shell);
            parts.push(format!("'cd \"$1\" 2>/dev/null; exec \"$2\" {flag} \"$3\"'"));
            parts.extend(["_".to_string(), quote(&cwd), quote(&p.shell), quote(script)]);
        }
        None => {
            parts.push("'cd \"$1\" 2>/dev/null; exec \"$2\" -l'".to_string());
            parts.extend(["_".to_string(), quote(&cwd), quote(&p.shell)]);
        }
    }
    parts.join(" ")
}

/// Quotes one argument for iTerm2's `command` splitter, which splits on
/// whitespace and reads `"..."`, `'...'`, and `\` escapes without expanding
/// variables.
pub fn quote(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%^".contains(c));
    if safe {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for c in arg.chars() {
        if c == '\\' || c == '"' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(script: Option<&str>, env: &[&str]) -> PanePlan {
        PanePlan {
            cwd: "/Users/user/my app".into(),
            profile: String::new(),
            shell: "/bin/zsh".into(),
            script: script.map(str::to_string),
            env: env.iter().map(|s| s.to_string()).collect(),
            place: Place::First,
            width_frac: 1.0,
            height_frac: 1.0,
            resumes: None,
        }
    }

    #[test]
    fn builds_launch_commands() {
        assert_eq!(
            launch_command(&pane(None, &[])),
            r#"/bin/sh -c 'cd "$1" 2>/dev/null; exec "$2" -l' _ "/Users/user/my app" /bin/zsh"#
        );
        assert_eq!(
            launch_command(&pane(Some("claude --resume c-1; exec /bin/zsh"), &["K=a b"])),
            r#"/usr/bin/env "K=a b" /bin/sh -c 'cd "$1" 2>/dev/null; exec "$2" -ilc "$3"' _ "/Users/user/my app" /bin/zsh "claude --resume c-1; exec /bin/zsh""#
        );
    }

    #[test]
    fn quotes_for_iterm() {
        assert_eq!(quote("/bin/zsh"), "/bin/zsh");
        assert_eq!(quote("/Users/me/my app"), "\"/Users/me/my app\"");
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
        assert_eq!(quote(""), "\"\"");
    }
}
