//! Carrying out a restore plan in kitty, over remote control.

use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::json;

use super::capture::TAB_NAME_VAR;
use super::{Addr, Client, discover};
use crate::restore::{InstancePlan, Place};

/// Where restored tabs go.
pub struct Target {
    pub client: Client,
    /// A window in the OS window that gets the snapshot's first OS window, if
    /// not whichever is active.
    pub window: Option<u64>,
    /// Windows to close once done: the shell a kitty tabmux started opens with.
    pub bootstrap: Vec<u64>,
}

/// Creates what `plan` describes.
pub fn execute(plan: &InstancePlan, target: &Target) -> Result<()> {
    let c = &target.client;
    // Focus the snapshot's active OS window last, so it ends up on top.
    let mut order: Vec<usize> = (0..plan.os_windows.len()).collect();
    order.sort_by_key(|i| plan.os_windows[*i].is_active);

    for oi in order {
        let o = &plan.os_windows[oi];
        let mut anchor: Option<u64> = None;
        // The first OS window's tabs join the target's; others get their own.
        let into_target = oi == 0;
        let mut focus_ids = Vec::new();
        for (ti, tab) in o.tabs.iter().enumerate() {
            let mut ids: Vec<u64> = Vec::new();
            for (wi, w) in tab.panes.iter().enumerate() {
                let mut p = json!({ "cwd": w.cwd });
                if let Some(args) = w.argv("-ic") {
                    p["args"] = json!(args);
                }
                if !w.env.is_empty() {
                    p["env"] = json!(w.env);
                }
                if let Some(title) = &tab.title {
                    p["var"] = json!([format!("{TAB_NAME_VAR}={title}")]);
                }
                match &w.place {
                    Place::First => {
                        match anchor {
                            // Further tabs go into the OS window the first made.
                            Some(a) => {
                                p["type"] = json!("tab");
                                p["match"] = json!(format!("window_id:{a}"));
                            }
                            None if into_target => {
                                p["type"] = json!("tab");
                                if let Some(win) = target.window {
                                    p["match"] = json!(format!("window_id:{win}"));
                                }
                            }
                            None => p["type"] = json!("os-window"),
                        }
                        if let Some(title) = &tab.title {
                            p["tab_title"] = json!(title);
                        }
                    }
                    Place::After(i) => {
                        p["type"] = json!("window");
                        p["next_to"] = json!(format!("id:{}", ids[*i]));
                        p["location"] = json!("after");
                    }
                    Place::Split { of, vertical, bias } => {
                        p["type"] = json!("window");
                        p["next_to"] = json!(format!("id:{}", ids[*of]));
                        p["location"] = json!(if *vertical { "vsplit" } else { "hsplit" });
                        p["bias"] = json!(bias);
                    }
                }
                let id = c.launch(p)?;
                if wi == 0 {
                    anchor.get_or_insert(id);
                    // The layout must be in place before windows join it, or
                    // splits would be laid out by another layout's rules.
                    if let Err(e) = c.call(
                        "goto-layout",
                        json!({ "layout": tab.layout, "match": format!("window_id:{id}") }),
                    ) {
                        eprintln!("tabmux: keeping kitty's default layout for a tab: {e:#}");
                    }
                }
                ids.push(id);
            }
            if let Some(id) = ids.get(tab.focus) {
                focus_ids.push((ti == o.active_tab, *id));
            }
        }
        // Each tab's focused window, then the active tab's last.
        focus_ids.sort_by_key(|(active, _)| *active);
        for (_, id) in focus_ids {
            let _ = c.call("focus-window", json!({ "match": format!("id:{id}") }));
        }
    }
    for id in &target.bootstrap {
        let _ = c.call("close-window", json!({ "match": format!("id:{id}") }));
    }
    Ok(())
}

/// The kitty to restore into. With none running, one is started.
pub fn target(socket: Option<&str>) -> Result<Target> {
    let clients = discover::find(socket)?;
    let here = std::env::var("KITTY_LISTEN_ON").ok().and_then(|v| Addr::parse(&v).ok());
    let window = std::env::var("KITTY_WINDOW_ID").ok().and_then(|v| v.parse().ok());

    if let Some(c) = here.as_ref().and_then(|h| clients.iter().find(|c| &c.addr == h)) {
        // Run from inside kitty: tabs go next to the window tabmux was run in.
        return Ok(Target {
            client: c.clone(),
            window,
            bootstrap: Vec::new(),
        });
    }
    match clients.len() {
        0 => spawn(),
        1 => Ok(Target {
            client: clients[0].clone(),
            window: None,
            bootstrap: Vec::new(),
        }),
        _ => {
            let list: Vec<String> = clients.iter().map(|c| c.addr.to_string()).collect();
            bail!(
                "more than one kitty is running; choose one with --socket: {}",
                list.join(", ")
            )
        }
    }
}

/// Starts kitty with remote control on, and waits for it to answer.
fn spawn() -> Result<Target> {
    let mut cmd = Command::new("kitty");
    cmd.arg("--detach");
    let remote_ok = discover::conf_option("allow_remote_control")
        .is_some_and(|v| matches!(v.as_str(), "yes" | "y" | "true" | "socket-only" | "socket"));
    if !remote_ok {
        cmd.args(["-o", "allow_remote_control=socket-only"]);
    }
    let own_socket = if discover::conf_option("listen_on").is_some_and(|v| v != "none") {
        None
    } else {
        let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
        let addr = format!("unix:{dir}/kitty-tabmux-{}", std::process::id());
        cmd.args(["--listen-on", &addr]);
        Some(addr)
    };
    println!("starting kitty");
    cmd.status().context("starting kitty (is it on PATH?)")?;

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let found = discover::find(own_socket.as_deref()).unwrap_or_default();
        if let Some(c) = found.into_iter().find(|c| c.ls().is_ok()) {
            let bootstrap = c
                .ls()?
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|o| o["tabs"].as_array().cloned().unwrap_or_default())
                .flat_map(|t| t["windows"].as_array().cloned().unwrap_or_default())
                .filter_map(|w| w["id"].as_u64())
                .collect();
            return Ok(Target {
                client: c,
                window: None,
                bootstrap,
            });
        }
        if Instant::now() > deadline {
            bail!("started kitty, but it did not answer remote control within 10s");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
