//! `tabmux tab`: name tabs in a way tabmux remembers, in whichever terminal
//! tabmux runs in.

use std::io::{IsTerminal, Write};

use anyhow::{Result, bail};

use crate::terminal::{Kind, iterm, kitty};

pub fn name(only: Option<Kind>, socket: Option<&str>, tab: Option<&str>, name: Option<String>) -> Result<()> {
    match Kind::pick(only, socket) {
        Kind::Kitty => kitty::tab::name(socket, tab, name),
        Kind::Iterm2 => iterm::tab::name(tab, name),
    }
}

pub fn ls(only: Option<Kind>, socket: Option<&str>) -> Result<()> {
    match Kind::pick(only, socket) {
        Kind::Kitty => kitty::tab::ls(socket),
        Kind::Iterm2 => iterm::tab::ls(),
    }
}

/// Asks for a name on the terminal. Nothing typed keeps the tab as it is.
pub fn ask(current: &str) -> Result<Option<String>> {
    if !std::io::stdin().is_terminal() {
        bail!("give a name, or run in a terminal to be asked for one");
    }
    eprint!("name [{current}]: ");
    std::io::stderr().flush()?;
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let line = line.trim();
    Ok((!line.is_empty()).then(|| line.to_string()))
}
