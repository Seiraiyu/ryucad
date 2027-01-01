//! The desktop shell every ryu product's window shares (design 519, The
//! app's home): fonts, icons, looks, keys, the command registry's types,
//! the palette's matching, the tile layout, toasts, people and the status
//! line's parts, the daemon link and the 2D canvas. Nothing here names a
//! product. A product's app fills in its commands, tiles, words and
//! requests through the traits here, and names the generic types for
//! itself (`ryucad_app::core::keys::Keymap` is `Keymap<Ryucad>`), so its
//! own code keeps its paths.

pub mod about;
pub mod band;
pub mod buttons;
pub mod canvas;
pub mod closing;
pub mod command;
pub mod fonts;
pub mod icon;
pub mod keys;
pub mod layout;
pub mod link;
pub mod links;
pub mod number;
pub mod palette;
pub mod panel;
pub mod people;
mod pool;
mod quit;
pub mod sheet;
pub mod shell;
pub mod status;
pub mod style;
pub mod tabs;
#[cfg(feature = "testing")]
pub mod testing;
pub mod toast;
