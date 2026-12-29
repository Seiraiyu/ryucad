//! A board document's title block revision and date (design 1357): the
//! board's PDM label when released at its current content, the label and
//! `*` while modified (question 2), nothing in work with no release. The
//! date is the release's official commit's day, as ryucad's drawings
//! show it.

use ryupdm::state::Status;

pub fn revision(s: &Status) -> String {
    match s {
        Status::Released(l) | Status::Obsolete(l) => l.clone(),
        Status::Modified(l) => format!("{l}*"),
        Status::InWork | Status::Unknown(_) => String::new(),
    }
}

/// `board`'s revision and its release's date, read through the session.
pub fn of(session: &mut crate::session::Session, board: &crate::id::Id) -> (String, String) {
    let releases = crate::pdm::releases_or_none(session);
    let state = ryupdm::state::derive_for::<crate::Eda>(
        &session.rooted(&session.snapshot()),
        board,
        &releases,
    );
    let rev = revision(&state.status);
    let date = match &state.status {
        Status::Released(l) => releases
            .official
            .get(&ryupdm::record::path(
                board,
                l,
                ryupdm::record::Kind::Release,
            ))
            .map(|o| crate::git::commit_date_at(session.root(), &o.commit))
            .unwrap_or_default(),
        _ => String::new(),
    };
    (rev, date)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryupdm::state::Status;

    #[test]
    fn a_released_board_shows_its_label_and_a_modified_one_marks_it() {
        assert_eq!(revision(&Status::Released("B".into())), "B");
        assert_eq!(revision(&Status::Modified("B".into())), "B*");
        assert_eq!(revision(&Status::InWork), "");
        assert_eq!(revision(&Status::Obsolete("C".into())), "C");
    }
}
