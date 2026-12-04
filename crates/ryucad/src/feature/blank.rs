//! Board blanks: the bare board of a PCBA document (ryueda 9.B, design
//! 1037), written by `import` of the document, never by feature.add or
//! feature.edit.

use super::{BodyUse, FeatureKind, Given, Place, Write};
use crate::doc::files::Feature;
use crate::doc::project::Part;
use crate::error::Result;
use crate::error::{Code, Error};
use serde_json::{Value, json};

/// `invalid_param` for `feature.add` or `feature.edit` of a board blank.
fn not_written_here(how: &str) -> Error {
    Error::new(
        Code::InvalidParam,
        format!(
            "a board blank can't be {how}ed with feature.{how}: a board blank is written by `import` of a PCBA document (ryueda's `board mcad`)"
        ),
    )
    .with("type", "board_blank")
}

/// Board blanks.
pub(crate) struct Blanks;

impl FeatureKind for Blanks {
    fn types(&self) -> &'static [&'static str] {
        &["board_blank"]
    }

    fn fields(&self, _ty: &str) -> &'static [&'static str] {
        &[]
    }

    fn body(&self, _ty: &str) -> BodyUse {
        BodyUse::FOUNDS
    }

    fn refuse_others(&self, _ty: &str, _given: &Given) -> Result<()> {
        Ok(())
    }

    fn from_given(
        &self,
        _ty: &str,
        _current: Option<&Feature>,
        cx: &mut Write<'_>,
    ) -> Result<Feature> {
        match cx.place {
            Place::New { .. } => Err(not_written_here("add")),
            Place::Edit { id } => Err(not_written_here("edit").with("feature", id)),
        }
    }

    fn report(&self, _part: &Part, _unit: crate::units::Unit, f: &Feature) -> Value {
        match f {
            Feature::BoardBlank(b) => b.fields(),
            _ => json!({}),
        }
    }

    fn rebuild(&self, cx: &super::RebuildCx<'_>, f: &Feature) -> super::Outcome {
        let Feature::BoardBlank(b) = f else {
            unreachable!("a board blank")
        };
        super::founded(cx.id, crate::pcba::blank::build(cx.part, cx.id, b, cx.run))
    }

    fn alone(
        &self,
        _part: &crate::doc::id::Id,
        id: &crate::doc::id::Id,
        f: &Feature,
    ) -> Result<crate::rebuild::Built> {
        Err(super::built_elsewhere(
            id,
            f,
            "is built from its PCBA document",
        ))
    }
}
