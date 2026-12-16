//! The DRC findings an import's source carried (ryueda 22.C, #1552):
//! recorded at import and update, judged on the boards as the import
//! planned them (never the project's, so the user's own findings are
//! never the source's), and marked on every list of findings after.

use super::record::{Carried, Options};
use crate::error::{Code, Result};
use crate::id::Id;

/// The findings of every board `planned` holds for import `name`, as the
/// import writes them, sorted by ID; `None` for an import with no board.
pub fn of_planned(
    session: &crate::session::Session,
    name: &Id,
    m: &super::model::Import,
    opts: &Options,
    planned: &super::write::Planned,
) -> Result<Option<Vec<Carried>>> {
    if m.boards.is_empty() {
        return Ok(None);
    }
    let view = crate::write::proposed_with(session, &planned.writes, &planned.blobs)?;
    let mut out = Vec::new();
    for (n, k) in m.boards.keys().enumerate() {
        let bid = super::write::board_id(name, k, n, opts)?;
        let Some(b) = view.boards.get(&bid) else {
            continue;
        };
        for f in crate::board::drc::check(&view, b)?.findings {
            if f.code == Code::WaiverUnused {
                continue;
            }
            out.push(Carried {
                measured: crate::board::rules::measurement(f.code, &f.details).map(|(v, _)| v),
                id: f.id,
                code: f.code,
                refs: f.refs,
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    Ok(Some(out))
}
