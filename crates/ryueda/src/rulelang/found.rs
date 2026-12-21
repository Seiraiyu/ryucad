//! A rule's finding (ryueda 18.D): code `user_<id>`, the sheet it is on,
//! what it names, and what it costs that sheet's score.

use super::layers::Effective;
use super::rule::Severity;
use super::subjects::Item;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    /// `user_<id>`.
    pub code: String,
    /// The sheet's ID, or `""` when the item is on none.
    pub sheet: String,
    pub message: String,
    pub refs: Vec<String>,
    /// `rule` (its full ID), `layer`, and what the requirement found.
    pub details: Value,
    pub points: i64,
    pub severity: Severity,
    pub what: String,
    pub why: String,
    pub fix: String,
    /// Batches of instructions that would make it hold (placement and
    /// drawing findings).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<Vec<ryusch::layout::Instruction>>,
}

/// How a finding names an item: a pin as `U3/49 (IOVDD)`.
pub fn label(item: &Item) -> String {
    match &item.pin_name {
        Some(n) if *n != item.name.rsplit('/').next().unwrap_or("") => {
            format!("{} ({n})", item.name)
        }
        _ => item.name.clone(),
    }
}

/// `e`'s finding on `item`, with `more` in its details.
pub fn on(e: &Effective, item: &Item, more: Value) -> Found {
    let mut details = json!({"rule": e.full, "layer": e.layer.name()});
    if let Value::Object(m) = more {
        for (k, v) in m {
            details[k] = v;
        }
    }
    Found {
        code: format!("user_{}", e.rule.id),
        sheet: item.sheet.clone().unwrap_or_default(),
        message: format!("{}: {}", e.rule.what, label(item)),
        refs: vec![item.key.clone()],
        details,
        points: e.weight,
        severity: e.severity,
        what: e.rule.what.clone(),
        why: e.rule.why.clone(),
        fix: e.rule.fix.clone(),
        fixes: Vec::new(),
    }
}
