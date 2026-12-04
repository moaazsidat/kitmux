//! A tab's split layout, the same for every terminal: a binary tree of
//! splits with panes at its leaves.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A tab's split tree: each split divides its space between two subtrees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Split {
    Leaf {
        /// The pane's id. imux's snapshots called it `session_id`.
        #[serde(alias = "session_id")]
        pane: String,
    },
    Split {
        /// True for a vertical divider (side by side panes), false for a
        /// horizontal one (stacked panes).
        vertical: bool,
        /// Fraction of space belonging to `first`, in `0.0..1.0`.
        bias: f64,
        first: Box<Split>,
        second: Box<Split>,
    },
}

impl Split {
    /// Structure-only fingerprint (omitting session IDs) so snapshots of an
    /// unchanged layout compare equal.
    pub fn fingerprint(&self) -> Value {
        match self {
            Split::Leaf { .. } => json!("leaf"),
            Split::Split {
                vertical,
                bias,
                first,
                second,
            } => {
                // Bucket bias to whole percents so 1-cell jitter does not count
                // as a layout change.
                let pct = (bias * 100.0).round() as u8;
                json!({
                    "v": vertical,
                    "b": pct,
                    "1": first.fingerprint(),
                    "2": second.fingerprint(),
                })
            }
        }
    }

    /// Short human-readable description for `tabmux show` and `tabmux resume -n`.
    pub fn summary(&self) -> String {
        match self {
            Split::Leaf { .. } => "single".to_string(),
            Split::Split { .. } => {
                let (v, h) = self.counts();
                match (v, h) {
                    (_, 0) => format!("{}v", v + 1),
                    (0, _) => format!("{}h", h + 1),
                    _ => "splits".to_string(),
                }
            }
        }
    }

    fn counts(&self) -> (usize, usize) {
        match self {
            Split::Leaf { .. } => (0, 0),
            Split::Split {
                vertical,
                first,
                second,
                ..
            } => {
                let (v1, h1) = first.counts();
                let (v2, h2) = second.counts();
                if *vertical {
                    (v1 + v2 + 1, h1 + h2)
                } else {
                    (v1 + v2, h1 + h2 + 1)
                }
            }
        }
    }
}

/// Converts kitty's splits layout (`layout_state.pairs`) into a split tree.
/// kitty names window groups in it; `group_pane` gives the pane id of a
/// group's first window. Leaves for windows that are gone are dropped.
pub fn from_kitty_pairs(pairs: &Value, group_pane: &dyn Fn(u64) -> Option<String>) -> Option<Split> {
    if let Some(g) = pairs.as_u64() {
        return group_pane(g).map(|pane| Split::Leaf { pane });
    }
    let one = pairs.get("one").and_then(|x| from_kitty_pairs(x, group_pane));
    let two = pairs.get("two").and_then(|x| from_kitty_pairs(x, group_pane));
    match (one, two) {
        (Some(first), Some(second)) => Some(Split::Split {
            // kitty omits these when they are the defaults: a horizontal
            // layout of the pair is side by side, so the divider is vertical.
            vertical: pairs.get("horizontal").and_then(Value::as_bool).unwrap_or(true),
            bias: pairs.get("bias").and_then(Value::as_f64).unwrap_or(0.5),
            first: Box::new(first),
            second: Box::new(second),
        }),
        (Some(n), None) | (None, Some(n)) => Some(n),
        (None, None) => None,
    }
}

/// kitty's window groups, each to the id of its first window.
pub fn kitty_groups(layout_state: &Value) -> HashMap<u64, u64> {
    let mut out = HashMap::new();
    let groups = layout_state
        .pointer("/all_windows/window_groups")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for g in groups {
        let id = g.get("id").and_then(Value::as_u64);
        let first = g.pointer("/window_ids/0").and_then(Value::as_u64);
        if let (Some(id), Some(first)) = (id, first) {
            out.insert(id, first);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(p: &str) -> Split {
        Split::Leaf { pane: p.into() }
    }

    #[test]
    fn converts_kitty_pairs() {
        let pairs = json!({ "one": 4, "two": { "bias": 0.7, "horizontal": false, "one": 5, "two": 6 } });
        let tree = from_kitty_pairs(&pairs, &|g| (g != 9).then(|| g.to_string())).unwrap();
        assert_eq!(
            tree,
            Split::Split {
                vertical: true,
                bias: 0.5,
                first: Box::new(leaf("4")),
                second: Box::new(Split::Split {
                    vertical: false,
                    bias: 0.7,
                    first: Box::new(leaf("5")),
                    second: Box::new(leaf("6")),
                }),
            }
        );
        assert_eq!(tree.summary(), "splits");

        // A pair that lost a side collapses to the other.
        let gone = json!({ "one": 4, "two": 9 });
        assert_eq!(
            from_kitty_pairs(&gone, &|g| (g != 9).then(|| g.to_string())),
            Some(leaf("4"))
        );
    }

    #[test]
    fn reads_imux_trees() {
        let v = json!({ "type": "split", "vertical": true, "bias": 0.5,
            "first": { "type": "leaf", "session_id": "S-1" }, "second": { "type": "leaf", "pane": "S-2" } });
        let tree: Split = serde_json::from_value(v).unwrap();
        assert_eq!(tree.summary(), "2v");
    }
}
