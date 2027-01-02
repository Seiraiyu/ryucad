//! The window: a thin view over `core`.

pub mod annotate;
pub mod app;
pub mod bom;
pub mod commands;
pub mod cube;
pub mod deps;
pub mod dialogs;
pub mod doctor;
pub mod export;
pub mod feedback;
/// The faces, `ryu_app`'s (ryueda 3.C).
pub use ryu_app::fonts;
pub mod form;
pub mod help;
/// Icons and the glyph table, `ryu_app`'s (ryueda 3.C).
pub use ryu_app::icon;
pub mod exits;
pub mod markup;
pub mod mate;
pub mod menu;
pub mod modes;
pub mod opened;
pub mod palette;
pub mod panels;
pub mod path;
pub mod platform;
pub mod scene;
pub mod shell;
pub mod shortcuts;
pub mod smoke;
pub mod spacemouse;
pub mod start;
pub mod step;
pub mod style;
pub mod tiles;
pub mod toolbar;
pub mod view;
