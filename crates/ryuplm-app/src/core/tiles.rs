//! The window's tiles by id, with their tab titles, in the order View >
//! Panels lists them (design 938, The window). `ui::tiles` draws them.

pub const TILES: [(&str, &str); 13] = [
    ("navigator", "Navigator"),
    ("items", "Items"),
    ("item", "Item"),
    ("eco", "ECO"),
    ("bom", "BOM"),
    ("where_used", "Where used"),
    ("findings", "Findings"),
    ("changes", "Changes"),
    ("ecos", "ECOs"),
    ("releases", "Releases"),
    ("imports", "Imports"),
    ("documents", "Documents"),
    ("activity", "Activity"),
];
