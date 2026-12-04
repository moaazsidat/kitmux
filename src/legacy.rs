//! Reading format 1 snapshots, the ones kitmux (for kitty) and imux (for
//! iTerm2) took before they became tabmux. They are upgraded on load, so
//! `ls`, `show`, and `resume` treat them like any other.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::layout::Split;
use crate::snapshot::Snapshot;
use crate::terminal::iterm::capture::summary;

/// Upgrades a format 1 snapshot.
pub fn upgrade(mut v: Value) -> Result<Snapshot> {
    let version = ["kitmux_version", "kit_version", "imux_version"]
        .iter()
        .find_map(|k| v.get(*k)?.as_str())
        .unwrap_or("0")
        .to_string();
    let instances = if v.get("instances").is_some() {
        kitmux(&mut v)?
    } else if v.get("imux_version").is_some() {
        vec![imux(&mut v)?]
    } else {
        bail!("not a kitmux or imux snapshot");
    };
    let out = json!({
        "format": crate::snapshot::FORMAT,
        "version": version,
        "taken_at": v["taken_at"],
        "hostname": v["hostname"],
        "reason": v["reason"],
        "instances": instances,
    });
    serde_json::from_value(out).context("upgrading a format 1 snapshot")
}

/// kitmux: kitty instances, with windows where tabmux has panes.
fn kitmux(v: &mut Value) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for inst in take_array(v, "instances") {
        let mut inst = inst;
        let mut os_windows = Vec::new();
        for mut o in take_array(&mut inst, "os_windows") {
            stringify(&mut o, "id");
            let mut tabs = Vec::new();
            for mut t in take_array(&mut o, "tabs") {
                stringify(&mut t, "id");
                let mut panes = take_array(&mut t, "windows");
                for p in &mut panes {
                    stringify(p, "id");
                }
                let layout_state = t["layout_state"].take();
                let parsed: Vec<crate::snapshot::Pane> = serde_json::from_value(Value::Array(panes.clone()))?;
                let layout = t["layout"].as_str().unwrap_or_default().to_string();
                t["split"] = json!(crate::terminal::kitty::capture::split(&layout, &layout_state, &parsed));
                t["native"] = layout_state;
                t["panes"] = Value::Array(panes);
                tabs.push(t);
            }
            o["tabs"] = Value::Array(tabs);
            os_windows.push(o);
        }
        inst["os_windows"] = Value::Array(os_windows);
        inst["terminal"] = json!("kitty");
        out.push(inst);
    }
    Ok(out)
}

/// imux: one iTerm2, described at the top level.
fn imux(v: &mut Value) -> Result<Value> {
    let mut os_windows = Vec::new();
    for mut o in take_array(v, "os_windows") {
        stringify(&mut o, "id");
        let mut tabs = Vec::new();
        for mut t in take_array(&mut o, "tabs") {
            let split: Option<Split> = serde_json::from_value(t["split_tree"].take()).unwrap_or(None);
            let panes = t["panes"].as_array().map_or(0, Vec::len);
            t["layout"] = json!(summary(split.as_ref(), panes));
            t["split"] = json!(split);
            tabs.push(t);
        }
        o["tabs"] = Value::Array(tabs);
        os_windows.push(o);
    }
    Ok(json!({
        "terminal": "iterm2",
        "process": v["process"],
        "os_windows": os_windows,
        "raw": v["raw"],
    }))
}

fn take_array(v: &mut Value, key: &str) -> Vec<Value> {
    match v[key].take() {
        Value::Array(a) => a,
        _ => Vec::new(),
    }
}

/// Ids were numbers in kitmux and imux, and are strings now.
fn stringify(v: &mut Value, key: &str) {
    if let Some(n) = v.get(key).filter(|x| x.is_number()).map(Value::to_string) {
        v[key] = json!(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_kitmux_snapshots() {
        let raw: Value = serde_json::from_str(include_str!("../tests/fixtures/kitmux-v1.json")).unwrap();
        let s = upgrade(raw).unwrap();
        assert_eq!(s.version, "0.1.0");
        assert_eq!(s.terminals(), "kitty");
        let i = &s.instances[0];
        assert_eq!(i.socket.as_deref(), Some("unix:/tmp/kitty-100"));
        assert_eq!(i.process.as_ref().unwrap().start, 12345);
        let t = &i.os_windows[0].tabs[0];
        assert_eq!(t.id, "3");
        assert_eq!(t.name.as_deref(), Some("web"));
        assert_eq!(t.panes.len(), 2);
        assert_eq!(t.panes[1].id, "5");
        assert_eq!(t.split.as_ref().unwrap().summary(), "2v");
        assert_eq!(s.agents().next().unwrap().session_id, "c-1");
    }

    #[test]
    fn upgrades_imux_snapshots() {
        let raw: Value = serde_json::from_str(include_str!("../tests/fixtures/imux-v1.json")).unwrap();
        let s = upgrade(raw).unwrap();
        assert_eq!(s.terminals(), "iterm2");
        let i = &s.instances[0];
        assert_eq!(i.process.as_ref().unwrap().start, 1767323045000000);
        let t = &i.os_windows[0].tabs[0];
        assert_eq!(i.os_windows[0].id, "100");
        assert_eq!(t.layout, "2v");
        assert_eq!(t.panes[0].profile, "Default");
        assert_eq!(s.agents().next().unwrap().kind, "omp");
    }
}
