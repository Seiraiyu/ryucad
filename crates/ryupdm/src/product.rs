//! What ryupdm reads of a product's projects. Every core function that
//! reads a project is generic over a [`Product`] (`…_for::<P>`); ryucad's
//! is `crate::cad::Cad` (feature `cad`), ryueda's `ryueda::pdm::Eda`.
//! ryupdm's own files (`ryupdm.json`, `releases/`) sit beside any
//! product's manifest; where a part's properties live is the product's.

use ryu_doc::error::Result;
use ryu_doc::id::{Id, ProjectId};
use ryu_doc::source::Source;
use ryu_doc::units::Unit;
use serde_json::Value;
use std::collections::BTreeMap;

/// What a project's manifest says that the core reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    /// The project's ID, from its first PDM write on.
    pub project: Option<ProjectId>,
    /// The ID the project had before `pdm new-id` gave it a new one:
    /// records naming it are its upstream's history.
    pub forked_from: Option<ProjectId>,
    /// The unit a part's quantities default to.
    pub unit: Unit,
}

/// The files one part's revision reads at a commit, besides the files at
/// the project's root and `ryupdm.json` (`history::part_files_for`):
/// single files, and folders read whole. Paths are relative to the
/// project, `/`-separated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartFiles {
    pub files: Vec<String>,
    pub folders: Vec<String>,
}

/// What a part is, as its product says (design 629): ryucad's parts and
/// assemblies, ryueda's designs and library components, and ryuplm's
/// `item` (design 734). Written by name (`part`, `assembly`, `design`,
/// `component`, `item`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Part,
    Assembly,
    Design,
    Component,
    /// ryuplm's: an item of a catalogue (design 734).
    Item,
    /// ryuplm's: a controlled document of a catalogue (design 937).
    Document,
    /// ryueda's: a design project's bare board (design 1035, plan 14.D).
    Board,
}

impl PartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PartKind::Part => "part",
            PartKind::Assembly => "assembly",
            PartKind::Design => "design",
            PartKind::Component => "component",
            PartKind::Item => "item",
            PartKind::Document => "document",
            PartKind::Board => "board",
        }
    }

    /// The kind `s` names, `None` for any other text.
    pub fn parse(s: &str) -> Option<PartKind> {
        [
            PartKind::Part,
            PartKind::Assembly,
            PartKind::Design,
            PartKind::Component,
            PartKind::Item,
            PartKind::Document,
            PartKind::Board,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// A part as a release record saw it ([`Product::judged`]): what the
/// record's `content` is compared with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    /// The part's content hash, by the rule the record was written under.
    pub content: String,
    /// The part holds something that rule left out (a ryueda 0.2.0
    /// design's boards): the record never covered it. A matching record is
    /// sound, but the part isn't wholly what was released.
    pub left_out: bool,
}

impl Judged {
    /// By today's rule, which leaves nothing out.
    pub fn today(content: String) -> Judged {
        Judged {
            content,
            left_out: false,
        }
    }
}

/// A product whose projects ryupdm manages.
pub trait Product: ryu_git::Layout {
    /// The folders below the project holding its parts' files, which a
    /// revision's files (`history::files_for`) and the commit guard read
    /// besides the root files and `releases/`.
    const PART_FOLDERS: &'static [&'static str];

    /// The folders below the project that working a part's results out
    /// again reads besides [`Product::PART_FOLDERS`], such as files its
    /// parts import (#2327): the content hash covers their files by the
    /// hashes the parts name them with, never by reading them, so only
    /// `release_result_changed` reads them at a commit.
    const RESULT_FOLDERS: &'static [&'static str] = &[];

    /// The project's releasable parts and their kinds, in ID order.
    fn parts(src: &dyn Source) -> Result<Vec<(Id, PartKind)>>;

    /// Where `part`'s properties live, relative to the project.
    fn properties_path(part: &Id) -> String;

    /// Where `part`'s properties live in `src`: [`Product::properties_path`]
    /// unless the product's parts of several kinds share one ID space
    /// (ryuplm's items and documents, design 937), when only the files say
    /// which kind `part` is.
    fn properties_path_in(src: &dyn Source, part: &Id) -> String {
        let _ = src;
        Self::properties_path(part)
    }

    /// The files `part`'s revision reads at a commit.
    fn part_files(part: &Id) -> PartFiles;

    /// The part a project file (relative to the project) belongs to, if
    /// any: what a commit touching it may make stale.
    fn part_of(path: &str) -> Option<Id>;

    /// `part`'s content hash: what a release record says was released.
    /// A part that can't be read has none, the error saying which file.
    fn content(src: &dyn Source, part: &Id) -> Result<String>;

    /// `part`'s content hash by the rule the official release `record` was
    /// written under, when the product's rule has changed since (ryueda,
    /// #2266); today's ([`Product::content`]) by default. One rule only:
    /// the one the record's build used, or today's when the record can't
    /// say which. Trying others until one matched would let a changed
    /// record choose its judge. A record official on the release branch is
    /// judged by this alone; a proposal must hold by today's rule too.
    fn judged(src: &dyn Source, part: &Id, record: &crate::record::Release) -> Result<Judged> {
        let _ = record;
        Self::content(src, part).map(Judged::today)
    }

    /// What the manifest (as `read_json` read it) says; `None` when it
    /// doesn't read as the product's manifest.
    fn identity(manifest: &Value) -> Option<Identity>;

    /// Properties the product's own files give `part` where its
    /// properties file doesn't set them (design 629): read, never
    /// written, never revising. None by default.
    fn defaults(src: &dyn Source, part: &Id) -> Result<BTreeMap<String, Value>> {
        let _ = (src, part);
        Ok(BTreeMap::new())
    }

    /// Whether a project file (relative to the project) may belong to
    /// any part: one a commit staging it may make every part with records
    /// stale (a ryueda block, footprint or `erc.json`). None by default.
    fn shared(path: &str) -> bool {
        let _ = path;
        false
    }

    /// The part's properties read from the file at
    /// [`Product::properties_path`] when that file is the product's own
    /// and not a `ryupdm.properties` file (ryuplm's items hold theirs in
    /// the item file, design 734). `None`, the default, reads it as
    /// `ryupdm.properties`.
    fn properties_from(v: &Value) -> Option<Result<crate::props::Properties>> {
        let _ = v;
        None
    }

    /// The label `part`'s first release takes (design 935): the scheme's
    /// first by default. ryuplm continues an item's legacy label, so its
    /// first release follows its last legacy revision. The next label of
    /// a part with no records ([`crate::state::of_for`]) and
    /// `release_sequence`'s expected first label read it.
    fn first_label(src: &dyn Source, part: &Id, scheme: crate::config::Scheme) -> String {
        let _ = (src, part);
        crate::label::first(scheme)
    }
}

/// The project's parts' IDs alone ([`Product::parts`]).
pub fn part_ids<P: Product>(src: &dyn Source) -> Result<Vec<Id>> {
    Ok(P::parts(src)?.into_iter().map(|(id, _)| id).collect())
}

/// The identity of the project `src` holds, `None` when it has no
/// manifest or the manifest doesn't read (a conflicted one included:
/// `read_json` refuses it).
pub fn identity<P: Product>(src: &dyn Source) -> Option<Identity> {
    crate::read_json(src, P::MANIFEST)
        .ok()
        .flatten()
        .and_then(|v| P::identity(&v))
}

#[cfg(test)]
mod tests {
    use super::PartKind;

    #[test]
    fn a_board_is_a_kind_of_part() {
        assert_eq!(PartKind::Board.as_str(), "board");
        assert_eq!(PartKind::parse("board"), Some(PartKind::Board));
    }

    #[test]
    fn part_kinds_read_and_write_by_name() {
        for (k, s) in [
            (PartKind::Part, "part"),
            (PartKind::Assembly, "assembly"),
            (PartKind::Design, "design"),
            (PartKind::Component, "component"),
            (PartKind::Item, "item"),
            (PartKind::Document, "document"),
        ] {
            assert_eq!(k.as_str(), s);
            assert_eq!(PartKind::parse(s), Some(k));
            assert_eq!(serde_json::to_value(k).unwrap(), s);
        }
        assert_eq!(PartKind::parse("drawing"), None);
    }

    #[test]
    fn properties_live_where_the_product_says_in_a_snapshot() {
        use crate::product::Product;
        use crate::testing::Toy;
        let files: std::collections::BTreeMap<String, Vec<u8>> = Default::default();
        let a = ryu_doc::id::Id::parse("a", "part").unwrap();
        assert_eq!(
            Toy::properties_path_in(&files, &a),
            Toy::properties_path(&a)
        );
    }
}
