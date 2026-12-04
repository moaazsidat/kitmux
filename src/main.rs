//! tabmux: save and restore terminal tabs, split panes, and the coding agent
//! sessions running in them, in kitty and iTerm2.

mod agent;
mod cmd;
mod layout;
mod legacy;
mod platform;
mod restore;
mod scheduler;
mod snapshot;
mod store;
mod terminal;

use clap::{Parser, Subcommand};

use terminal::Kind;

#[derive(Parser)]
#[command(version, about, long_about = None)]
struct Cli {
    /// Only this terminal. By default `save` and `resume` cover every
    /// terminal, and `tab` the one tabmux runs in.
    #[arg(long, global = true, value_enum)]
    terminal: Option<Kind>,

    /// kitty's remote control address, e.g. unix:/tmp/kitty-1234. By default
    /// every kitty that answers is used.
    #[arg(long, global = true, env = "TABMUX_KITTY_SOCKET")]
    socket: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Save the current tabs, layouts, and agent sessions.
    Save {
        /// For the timer: skip a snapshot identical to the last one, print
        /// nothing, and succeed when no terminal is running.
        #[arg(long)]
        timer: bool,
        /// How many snapshots to keep; older ones are deleted.
        #[arg(long, default_value_t = 168, env = "TABMUX_KEEP")]
        keep: usize,
    },
    /// List saved snapshots, newest first.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Show what a snapshot holds and how each agent would be resumed.
    Show {
        /// A path, a number from `tabmux ls`, or `latest`.
        #[arg(default_value = "latest")]
        snapshot: String,
        /// Print the whole snapshot, including each terminal's raw state.
        #[arg(long)]
        json: bool,
    },
    /// Restore a snapshot's tabs and layouts, resuming its agent sessions.
    ///
    /// Tabs are added to the running terminal, leaving the ones open now alone;
    /// with none running, one is started. Tabs whose agent sessions are
    /// already running are skipped.
    Resume {
        /// A path, a number from `tabmux ls`, or `latest`. By default, the newest
        /// snapshot of terminals that are no longer running.
        snapshot: Option<String>,
        /// Restore the layout only: every pane gets a shell.
        #[arg(long)]
        no_agents: bool,
        /// Also continue turns that were cut off, where the agent supports
        /// it (omp --restore).
        #[arg(long)]
        continue_turns: bool,
        /// Restore tabs even if their agent sessions are running elsewhere;
        /// those panes get a shell rather than a second copy.
        #[arg(long)]
        force: bool,
        /// Show what would be restored without doing it.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Change tabs in ways tabmux remembers.
    Tab {
        #[command(subcommand)]
        action: TabAction,
    },
    /// Save automatically on a schedule (a systemd user timer on Linux, a
    /// launchd agent on macOS).
    Timer {
        #[command(subcommand)]
        action: TimerAction,
    },
}

#[derive(Subcommand)]
enum TabAction {
    /// Name a tab. The name is its title from now on and is restored by
    /// `tabmux resume`.
    #[command(visible_alias = "set")]
    Name {
        /// The name. Without one, tabmux asks for it.
        #[arg(conflicts_with = "clear")]
        name: Option<String>,
        #[arg(long = "name", hide = true, conflicts_with_all = ["name", "clear"])]
        name_flag: Option<String>,
        /// Remove the tab's name.
        #[arg(long)]
        clear: bool,
        /// The tab: its position in its window (1 is leftmost), or `id:N` for
        /// the terminal's id for it. By default, the tab tabmux runs in, else
        /// the active tab.
        #[arg(long, short)]
        tab: Option<String>,
    },
    /// List the open tabs and their names.
    Ls,
}

#[derive(Subcommand)]
enum TimerAction {
    /// Install and start the timer.
    Install {
        /// How often to save, such as 1h, 30min, or 2h 30min.
        #[arg(long, default_value = "1h")]
        every: String,
        /// How many snapshots to keep.
        #[arg(long, default_value_t = 168)]
        keep: usize,
    },
    /// Stop and remove the timer. Snapshots are kept.
    Remove,
    /// Show when it last ran and runs next.
    Status,
}

/// kitmux's and imux's environment variables, for the tabmux ones they became.
const OLD_ENV: &[(&str, &str)] = &[
    ("KITMUX_KITTY_SOCKET", "TABMUX_KITTY_SOCKET"),
    ("KITMUX_KEEP", "TABMUX_KEEP"),
    ("IMUX_KEEP", "TABMUX_KEEP"),
    ("KITMUX_STATE_DIR", "TABMUX_STATE_DIR"),
    ("IMUX_STATE_DIR", "TABMUX_STATE_DIR"),
];

fn main() {
    // Exit quietly when output is cut off (`tabmux ls | head`), as other tools do.
    // SAFETY: restoring a signal's default action has no preconditions.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    for (old, new) in OLD_ENV {
        if std::env::var_os(new).is_none()
            && let Some(v) = std::env::var_os(old)
        {
            // SAFETY: nothing else runs yet; tabmux starts no threads before this.
            unsafe { std::env::set_var(new, v) };
        }
    }
    let cli = Cli::parse();
    let only = cli.terminal;
    let socket = cli.socket.as_deref();
    let result = match cli.command {
        Command::Save { timer, keep } => cmd::save::run(only, socket, cmd::save::Options { timer, keep }),
        Command::Ls { json } => cmd::ls::list(json),
        Command::Show { snapshot, json } => cmd::ls::show(&snapshot, json),
        Command::Resume {
            snapshot,
            no_agents,
            continue_turns,
            force,
            dry_run,
        } => cmd::resume::run(
            only,
            socket,
            cmd::resume::Options {
                snapshot,
                restore: restore::Options {
                    agents: !no_agents,
                    resume: agent::ResumeOptions {
                        continue_turn: continue_turns,
                    },
                    force,
                },
                dry_run,
            },
        ),
        Command::Tab { action } => match action {
            TabAction::Name {
                name,
                name_flag,
                clear,
                tab,
            } => {
                let name = if clear { Some(String::new()) } else { name.or(name_flag) };
                cmd::tab::name(only, socket, tab.as_deref(), name)
            }
            TabAction::Ls => cmd::tab::ls(only, socket),
        },
        Command::Timer { action } => match action {
            TimerAction::Install { every, keep } => scheduler::install(&every, keep),
            TimerAction::Remove => scheduler::remove(),
            TimerAction::Status => scheduler::status(),
        },
    };
    if let Err(e) = result {
        eprintln!("tabmux: {e:#}");
        std::process::exit(1);
    }
}
