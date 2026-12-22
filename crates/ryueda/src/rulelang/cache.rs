//! The rules in effect, read once per state of their files (ryueda
//! 18.D): every request that judges a block asks for them, and a
//! project's 200 rules aren't gathered again for each. Keyed by what
//! they come from: the project's revision and rule files, each library's
//! revision, the organisation's style, and the person's rules. Process
//! wide, as `schem`'s laid-out outcomes are, so the daemon's requests
//! and a one-shot run alike share it.

use super::layers::Layers;
use crate::project::Project;
use std::sync::{Arc, Mutex};

/// How many states are kept.
const KEPT: usize = 4;

static KEPT_LAYERS: Mutex<Vec<(blake3::Hash, Arc<Layers>)>> = Mutex::new(Vec::new());

fn key(p: &Project, personal: Option<&serde_json::Value>) -> blake3::Hash {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.rules.1\0");
    h.update(p.root.to_string_lossy().as_bytes());
    h.update(b"\0");
    h.update(p.revision.as_bytes());
    for (id, l) in &p.rules {
        h.update(id.as_str().as_bytes());
        match &l.item {
            Ok(r) => h.update(serde_json::to_string(r).unwrap_or_default().as_bytes()),
            Err(e) => h.update(e.message.as_bytes()),
        };
        h.update(b"\0");
    }
    for (alias, lib) in p.libraries.iter() {
        h.update(alias.as_bytes());
        match lib {
            Ok(l) => h.update(l.revision.as_bytes()),
            Err(e) => h.update(e.message.as_bytes()),
        };
        h.update(b"\0");
    }
    if let Some(o) = &p.org_style {
        h.update(o.path.as_bytes());
        if let Ok(s) = &o.style.item {
            h.update(serde_json::to_string(s).unwrap_or_default().as_bytes());
        }
    }
    h.update(b"\0lint\0");
    if let Ok(l) = &p.lint.item {
        h.update(serde_json::to_string(l).unwrap_or_default().as_bytes());
    }
    h.update(b"\0me\0");
    if let Some(v) = personal {
        h.update(v.to_string().as_bytes());
    }
    h.finalize()
}

/// [`Layers::of`], kept for the state it was read at.
pub fn layers(p: &Project, personal: Option<&serde_json::Value>) -> Arc<Layers> {
    let k = key(p, personal);
    if let Ok(kept) = KEPT_LAYERS.lock()
        && let Some((_, l)) = kept.iter().find(|(x, _)| *x == k)
    {
        return l.clone();
    }
    let l = Arc::new(Layers::of(p, personal));
    if let Ok(mut kept) = KEPT_LAYERS.lock() {
        kept.insert(0, (k, l.clone()));
        kept.truncate(KEPT);
    }
    l
}
