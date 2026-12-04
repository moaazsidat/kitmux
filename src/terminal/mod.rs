//! The terminals tabmux works with. Each has its own module for capturing its
//! state into the shared snapshot model, carrying out a restore plan, and
//! naming tabs.

pub mod iterm;
pub mod kitty;

use anyhow::Result;

use crate::snapshot::Instance;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Kind {
    Kitty,
    #[value(name = "iterm2", alias = "iterm")]
    Iterm2,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Kitty => "kitty",
            Kind::Iterm2 => "iterm2",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        match name {
            "kitty" => Some(Kind::Kitty),
            "iterm2" => Some(Kind::Iterm2),
            _ => None,
        }
    }

    /// The terminal tabmux is running in, if it can tell.
    pub fn current() -> Option<Kind> {
        let set = |v: &str| std::env::var_os(v).is_some_and(|x| !x.is_empty());
        if set("KITTY_WINDOW_ID") {
            Some(Kind::Kitty)
        } else if set("ITERM_SESSION_ID") || std::env::var("TERM_PROGRAM").is_ok_and(|v| v == "iTerm.app") {
            Some(Kind::Iterm2)
        } else {
            None
        }
    }

    /// The terminal a command about one terminal acts on: `choice`, else the
    /// one tabmux runs in, else iTerm2 on macOS when it runs and kitty doesn't,
    /// else kitty.
    pub fn pick(choice: Option<Kind>, socket: Option<&str>) -> Kind {
        choice.or_else(Kind::current).unwrap_or_else(|| {
            let kitty = !kitty::discover::find(socket).unwrap_or_default().is_empty();
            if !kitty && iterm_running() {
                Kind::Iterm2
            } else {
                Kind::Kitty
            }
        })
    }
}

fn iterm_running() -> bool {
    cfg!(target_os = "macos") && iterm::Client::new().is_running().unwrap_or(false)
}

/// Captures every running terminal, or only those of kind `only`. One that
/// fails to answer is skipped with a warning rather than failing the rest.
pub fn capture_all(only: Option<Kind>, socket: Option<&str>) -> Result<Vec<Instance>> {
    let mut out: Vec<Instance> = Vec::new();
    if only.is_none_or(|k| k == Kind::Kitty) {
        for c in kitty::discover::find(socket)? {
            match kitty::capture::capture(&c) {
                Ok(i) => {
                    // One kitty can be reachable on more than one socket.
                    let dup = i.process.is_some() && out.iter().any(|o| o.process == i.process);
                    if !dup {
                        out.push(i);
                    }
                }
                Err(e) => eprintln!("tabmux: skipping kitty at {}: {e:#}", c.addr),
            }
        }
    }
    if only.is_none_or(|k| k == Kind::Iterm2) && iterm_running() {
        match iterm::capture::capture(&iterm::Client::new()) {
            Ok(i) => out.push(i),
            Err(e) => eprintln!("tabmux: skipping iTerm2: {e:#}"),
        }
    }
    Ok(out)
}
