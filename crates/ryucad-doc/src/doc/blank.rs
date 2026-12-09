//! A board blank (ryueda 9.B, design 1037): the bare printed board a
//! PCBA document describes, built by ryukei from its outline, cutouts and
//! holes, extruded by its thickness. Written only by `import` of a PCBA
//! document, never by `feature.add`; it reads the stored document.

use super::files::{Obj, invalid};
use super::import::{FileRef, ImportKind, import_kind, is_blake3};
use crate::error::Result;
use serde_json::{Value, json};

/// The feature format a board blank, and an instance's `pcba` usage,
/// are written at.
pub const FORMAT: u64 = 28;

/// The bare board of a PCBA document under `imports/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardBlank {
    pub file: FileRef,
}

impl BoardBlank {
    pub fn fields(&self) -> Value {
        json!({"file": {"blake3": self.file.blake3, "path": self.file.path}})
    }

    #[doc(hidden)]
    pub fn from_fields(o: &mut Obj) -> Result<BoardBlank> {
        let file = o.take("file")?;
        let mut f = Obj::new(&file, "/file")?;
        let path = f
            .take("path")?
            .as_str()
            .filter(|p| import_kind(p) == Some(ImportKind::Pcba))
            .map(str::to_owned)
            .ok_or_else(|| {
                invalid(
                    "/file/path",
                    "file.path must be imports/<id>.pcba.json, a PCBA document",
                )
            })?;
        let blake3 = f
            .take("blake3")?
            .as_str()
            .filter(|h| is_blake3(h))
            .ok_or_else(|| {
                invalid(
                    "/file/blake3",
                    "file.blake3 must be 64 lowercase hex digits",
                )
            })?
            .to_owned();
        f.finish()?;
        Ok(BoardBlank {
            file: FileRef { path, blake3 },
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::doc::files::Feature;
    use crate::expr::Env;
    use crate::units::Unit;
    use serde_json::json;

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn a_board_blank_reads_and_writes_at_format_28() {
        let v = json!({"format": 28, "kind": "ryucad.feature", "type": "board_blank",
            "file": {"blake3": HASH, "path": "imports/b.pcba.json"}});
        let f = Feature::from_json(&v, Unit::Mm, &Env::empty()).unwrap();
        assert_eq!(f.format(), 28);
        assert_eq!(f.to_json(), v);
        assert_eq!(crate::doc::files::feature_format(&v), 28);
        assert_eq!(f.read_file().unwrap().path, "imports/b.pcba.json");
        let step = json!({"format": 28, "kind": "ryucad.feature", "type": "board_blank",
            "file": {"blake3": HASH, "path": "imports/b.step"}});
        assert!(Feature::from_json(&step, Unit::Mm, &Env::empty()).is_err());
    }
}
