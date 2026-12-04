# tabmux

Save and restore terminal tabs, split panes, and the coding agent sessions running in them, in
[kitty](https://sw.kovidgoyal.net/kitty/) (Linux and macOS) and [iTerm2](https://iterm2.com/)
(macOS).

Restart your machine, or have it crash, and get every tab back where it was, with each
Claude Code, omp, or Antigravity conversation resumed in the pane it was in.

```console
$ tabmux save
saved 5 tabs and 4 agent sessions from kitty to ~/.local/state/tabmux/snapshots/2026-01-02T03-04-05Z.json

$ tabmux ls
  #  TAKEN               AGE  TERMINAL        TABS  PANES  AGENTS                    BY
  1  2026-01-02 03:04     2m  kitty              5      8  3 claude, 1 omp           timer
  2  2026-01-02 02:04    62m  kitty              5      8  3 claude, 1 omp           timer

$ tabmux resume          # after a restart: the last snapshot of the terminal that is gone
restored 5 tabs and resumed 4 agent sessions
```

tabmux was kitmux (for kitty) and imux (for iTerm2). It reads their snapshots, and moves them
over the first time it runs.

## Why not the terminal's own sessions?

kitty can save a session (`save_as_session --use-foreground-process`), and iTerm2 has window
arrangements, but both record what was started, not which conversation it was in. That doesn't
bring an agent back: `claude` starts a new conversation, and `claude --resume` opens a picker.
They also save only when you ask, so nothing has been saved when the machine crashes.

tabmux finds the session ID each agent is actually writing, saves on a timer, and resumes each
session in its own pane, with the same flags it was started with.

## Install

```bash
brew install moaazsidat/tap/tabmux    # or: cargo install tabmux
tabmux timer install                  # save every hour
```

Prebuilt binaries for Linux and macOS are also on the
[releases page](https://github.com/moaazsidat/tabmux/releases).

The timer is a systemd user timer on Linux and a launchd agent on macOS. Installing it replaces
kitmux's or imux's timer if there is one.

### kitty

tabmux talks to kitty over remote control. If you haven't already, add this to `kitty.conf` and
restart kitty:

```conf
allow_remote_control yes
listen_on unix:/tmp/kitty
```

kitty adds its pid to that path (`/tmp/kitty-1234`). tabmux finds it either way.

Optionally, bind keys to save right away, and to name the current tab. The second replaces
kitty's own tab rename (`set_tab_title`), whose names tabmux can't tell apart from titles
programs set:

```conf
map kitty_mod+s launch --type=background tabmux save
map kitty_mod+alt+t launch --type=overlay tabmux tab name
```

### iTerm2

tabmux talks to iTerm2 through macOS Automation (`osascript`). macOS asks once to let your
terminal, or tabmux, control iTerm2 (**System Settings → Privacy & Security → Automation**).

To set tab titles the way *Session → Edit Tab Title* does, tabmux also uses iTerm2's API socket.
Turn it on once in **iTerm2 → Settings → General → Magic → Enable Python API**. No Python is
needed; tabmux speaks to the socket directly. Tab names you set in iTerm2 itself are restored too.

## Commands

| | |
|---|---|
| `tabmux save` | Snapshot every running terminal now. |
| `tabmux ls` | List snapshots, newest first. `--json` for scripts. |
| `tabmux show [snapshot]` | What a snapshot holds, and the command each agent resumes with. `--json` prints all of it. |
| `tabmux resume [snapshot]` | Restore tabs and split panes and resume agent sessions. `-n` shows the plan without running it. |
| `tabmux tab name [name]` | Name the current tab; the name is restored with it. Asks for a name if you don't give one. `--tab 2` names the second tab, `--clear` removes the name. |
| `tabmux tab ls` | List open tabs by position, with their names. |
| `tabmux timer install \| remove \| status` | Save on a schedule. `--every 30min`, `--keep 168`. |

A `snapshot` is a number from `tabmux ls`, `latest`, or a path to a snapshot file.

`--terminal kitty` or `--terminal iterm2` limits any command to one terminal. By default `save`
and `resume` cover every terminal, and `tab` acts on the one tabmux runs in.

### What `resume` does

- **Adds tabs to the running terminal** and leaves the open ones alone. If the terminal isn't
  running, tabmux starts it, and closes the window it opens with once the restore is done.
- **Restores each tab's layout.** kitty's layouts (`tall`, `grid`, …) come back by name, and
  split layouts are rebuilt split by split with their proportions, in kitty and iTerm2 alike.
  Focus goes back to the pane, tab, and window that had it.
- **Restores tab names**: those set with `tabmux tab name`, and in iTerm2 also those set with
  *Edit Tab Title*.
- **Resumes agents by default.** Each agent runs under your shell, and you're back at that
  shell when it exits. `--no-agents` restores the layout with plain shells.
- **Never runs a session twice.** A tab whose agent session is already running is skipped.
  `--force` restores it anyway and opens a shell where the running agent would have gone.
- **Picks the right snapshot.** With no snapshot given, tabmux uses the newest one taken of
  terminals that are no longer running. After a restart the timer may already have saved the
  new, nearly empty terminal, and that isn't the one you want back.
- **Doesn't rerun other programs.** Panes that weren't running an agent get a shell in the
  same directory. tabmux never reruns arbitrary commands.

Each terminal in a snapshot is restored into the same terminal.

### Agents

| Agent | How tabmux finds the session | Resumed with |
|---|---|---|
| [Claude Code](https://claude.com/claude-code) | `sessionId` in `<config dir>/sessions/<pid>.json` | `claude <flags> --resume <id>` |
| omp | the session `.jsonl` the process holds open | `omp <flags> --resume <id>` (`--continue-turns`: `--restore`) |
| [Antigravity CLI](https://antigravity.google) (`agy`) | the `presence/<id>.lock` the process holds open | `agy <flags> --conversation <id>` |

The session ID comes from the running process, not from its command line. A session picked
with `claude --resume` is restored correctly, and `CLAUDE_CONFIG_DIR` is carried over.

Flags the agent was started with are kept, such as `--model` and the permission mode. The
original prompt and resume flags are dropped, so the prompt isn't sent again and the right
session is picked.

Adding an agent means implementing `agent::Adapter` (see `src/agent/`).

## Snapshots

Snapshots are JSON files in `$TABMUX_STATE_DIR`, or else `$XDG_STATE_HOME/tabmux`, or else
`~/.local/state/tabmux`. The newest 168 are kept, a week of hourly saves (`--keep`,
`TABMUX_KEEP`). kitmux's and imux's environment variables still work.

Each one holds what tabmux restores from (terminals, windows, tabs, split trees, panes,
directories, foreground processes, agent sessions) plus each terminal's own report, unchanged.
Command lines and agent environment variables can contain secrets, so the files are readable
only by you (`0600`).

The timer skips a save when nothing has changed since the last snapshot.

## Limitations

- Linux and macOS only. Process details come from `/proc` on Linux and from `sysctl` and
  `libproc` on macOS.
- kitty's remote control has to be unencrypted, so a `remote_control_password` isn't supported.
- In kitty, a tab's title is restored only if you named it with `tabmux tab name`. Otherwise it's
  whatever the tab's program last set, which tabmux leaves alone.
- iTerm2 doesn't report its split layout, so tabmux works it out from each pane's size. A 2×2
  grid of equal panes may come back split columns-first rather than rows-first, which looks the
  same.
- Scrollback isn't saved.

## License

MIT
