//! IPC-2581 revision C (the IPC-2581 Consortium's schema, namespace
//! `http://webstds.ipc.org/2581`) written from integer nanometres: exact
//! decimals in millimetres, no float formatting, the same bytes on every
//! machine (design 1037). The caller says what each shape is; this crate
//! knows no product, as `ryu-gerber` knows none.

pub mod doc;
mod fmt;
mod geom;
pub mod parse;
#[cfg(feature = "testing")]
pub mod read;
mod xml;

pub use doc::write;
pub use fmt::mm;

use ryu_board::geom::{Nm, Point, Region};
use ryu_board::shape::Shape;

/// The file's sender: `SoftwarePackage` and `HistoryRecord@software`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Software {
    pub vendor: String,
    pub name: String,
    pub version: String,
}

/// A whole board, as IPC-2581 describes one step of it.
#[derive(Clone, Debug, Default)]
pub struct Board {
    /// The step's, the BOM's and the AVL's name: the board's name.
    pub name: String,
    /// `xsd:dateTime` in UTC (`2026-11-30T12:00:00Z`), for every date.
    pub time: String,
    pub profile: Option<Region>,
    pub layers: Vec<Layer>,
    pub stackup: Vec<StackLayer>,
    pub packages: Vec<Package>,
    pub components: Vec<Component>,
    pub bom: Vec<BomLine>,
    pub drills: Vec<DrillLayer>,
}

/// What a layer is: `Layer@layerFunction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Signal,
    Plane,
    SolderMask,
    SolderPaste,
    Silkscreen,
    BoardOutline,
}

/// `Layer@side`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Internal,
    All,
    None,
}

/// One layer and its features in drawing order.
#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub function: Function,
    pub side: Side,
    pub items: Vec<Item>,
}

/// One object on a layer.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub shape: Shape,
    pub usage: Usage,
    pub net: Option<String>,
    /// The component's reference designator and its pin's number.
    pub pin: Option<(String, String)>,
}

/// `Set@padUsage`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Usage {
    Termination,
    Via,
    #[default]
    None,
}

/// A stackup layer, top to bottom: a copper layer (by its `Layer`'s
/// name) or a dielectric between two.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StackLayer {
    Copper {
        layer: String,
        thickness: Nm,
    },
    Dielectric {
        name: String,
        thickness: Nm,
        material: Option<String>,
        er_ppm: Option<i64>,
        loss_ppm: Option<i64>,
    },
}

/// A footprint as a package: its outline (courtyard or box) and pins in
/// its own frame.
#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    pub outline: Region,
    pub pins: Vec<Pin>,
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub number: String,
    pub through: bool,
    pub at: Point,
    /// Its copper in the package's frame.
    pub shape: Shape,
}

/// A placed part.
#[derive(Clone, Debug)]
pub struct Component {
    pub refdes: String,
    pub package: String,
    /// `Component@part`: its MPN, else its value, else its package.
    pub part: String,
    pub at: Point,
    pub rotation_mdeg: i64,
    pub bottom: bool,
    pub through: bool,
    /// Fitted: false for a part marked do-not-populate (`RefDes@populate`).
    pub populate: bool,
    /// Each pin's net, by pin number.
    pub nets: Vec<(String, String)>,
}

/// A BOM line: its key, designators, value and MPN. The schema keys
/// every component to a designator in the BOM, so the writer adds a line
/// for each component no line names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BomLine {
    pub key: String,
    pub refdes: Vec<String>,
    pub value: String,
    pub mpn: String,
}

/// A drill layer: its holes, and the copper layers it spans.
#[derive(Clone, Debug)]
pub struct DrillLayer {
    pub name: String,
    pub from: String,
    pub to: String,
    pub holes: Vec<Hole>,
}

#[derive(Clone, Debug)]
pub struct Hole {
    pub at: Point,
    /// A slot's other end; `None` for a round hole.
    pub to: Option<Point>,
    pub diameter: Nm,
    pub plated: bool,
    pub via: bool,
    /// A via filled and capped (IPC-2581C's `VIA_CAPPED`; ryueda 16.B).
    pub capped: bool,
}

/// Why a board can't be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A piece the writer doesn't draw, saying which (as `ryu-gerber`'s).
    Unsupported(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unsupported(what) => write!(f, "{what} isn't written to IPC-2581"),
        }
    }
}

impl std::error::Error for Error {}
