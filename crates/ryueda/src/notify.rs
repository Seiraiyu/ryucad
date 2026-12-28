//! What subscribers hear: the topics a subscription asks for, and what
//! the daemon last told them, so it says only what moved.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a subscription can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// `project.changed`: the project's and its libraries' revisions.
    Project,
    /// `participant.changed`: who is attached and what they do.
    Participants,
    /// `activity.appended`: the activity log.
    Activity,
    /// `progress`: long requests' progress, any participant's.
    Progress,
    /// `merge.changed`: a merge in progress started, ended, or what it
    /// leaves to settle changed (design 518).
    Merge,
    /// `pdm.changed`: parts' release states or tags changed (design 629).
    Pdm,
    /// `board.checked`: a board's findings changed (design 924).
    Boards,
    /// `sim.ran`: a testbench run answered (design 1144, 12.C), from the
    /// engine or a cache. Runs are asked for, never started by an edit.
    Sims,
    /// `comment.changed`: a comment, request or assumption made, changed
    /// or deleted (ryueda 19.A).
    Comments,
    /// `model3d.meshed`: a footprint model meshed for the 3D board, or
    /// failed (ryueda 19.F).
    Models,
}

impl ryu_session::notify::Topics for Topic {
    const ALL: &'static [Topic] = &[
        Topic::Project,
        Topic::Participants,
        Topic::Activity,
        Topic::Progress,
        Topic::Merge,
        Topic::Pdm,
        Topic::Boards,
        Topic::Sims,
        Topic::Comments,
        Topic::Models,
    ];
    const PARTICIPANTS: Topic = Topic::Participants;
    const ACTIVITY: Topic = Topic::Activity;
    const PROGRESS: Option<Topic> = Some(Topic::Progress);
}

/// What subscribers were last told: the project's revision and each
/// library's (`null` for one that can't be used), by `project` and
/// `lib/<alias>`. `None` until the first telling.
#[derive(Debug, Default)]
pub struct Seen {
    pub revisions: Option<BTreeMap<String, serde_json::Value>>,
    /// The merge status's key last told ([`crate::validate::key`]).
    pub merge: Option<String>,
    /// Git's waiting files when the last status told failed: told again
    /// once they move.
    pub merge_failed: Option<String>,
    /// The key the parts' release states were last read at (the PDM
    /// revision and the release branch's refs), and each part's value.
    pub pdm: Option<(String, BTreeMap<String, serde_json::Value>)>,
    /// Each board's revision and findings last told (ryueda 7.E): told
    /// again when its findings move.
    pub boards: BTreeMap<
        String,
        (
            String,
            Vec<crate::board::drc::Finding>,
            Option<crate::board::lint::Sums>,
        ),
    >,
    /// Each comment's hash last told (ryueda 19.A), by ID; `None` until
    /// the first look.
    pub comments: Option<BTreeMap<String, String>>,
}
