//! What `libcomp create --from` makes of a record (#1593): a symbol (the
//! standards' template for a two-pin class, else a box from KiCad's pins
//! for the part number or the agent's pin table), a footprint (the one
//! asked for, else the package table's) and its 3D model, and what a
//! person must still check. Reads this machine's KiCad, never the
//! project; the write is `libcmd::libcomp_create_made`'s.

use crate::error::{Code, Error, Result};
use crate::kicadlib::Libraries;
use crate::standards::Class;
use crate::template::PinSpec;
use ryueda_parts::category::Category;
use ryueda_parts::record::Record;

/// What the call asks to make (`--with`, `--pins`, `--footprint kicad:…`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    #[serde(default = "yes")]
    pub symbol: bool,
    #[serde(default = "yes")]
    pub footprint: bool,
    #[serde(default = "yes")]
    pub model: bool,
    /// The agent's pin table (`--pins FILE`), over KiCad's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Vec<PinSpec>>,
    /// `<lib>:<name>`, from `--footprint kicad:<lib>:<name>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_name: Option<String>,
    /// `<lib>:<name>`, from `--symbol kicad:<lib>:<name>` (#1901).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_name: Option<String>,
    /// Whether the caller names its symbol itself (`--symbol`): then
    /// nothing is said of one KiCad lacks. Never on the wire.
    #[serde(skip)]
    pub has_symbol: bool,
}

fn yes() -> bool {
    true
}

impl Default for Ask {
    fn default() -> Ask {
        Ask {
            symbol: true,
            footprint: true,
            model: true,
            pins: None,
            footprint_name: None,
            symbol_name: None,
            has_symbol: false,
        }
    }
}

/// Where a box's pins came from.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "from")]
pub enum PinsFrom {
    Kicad {
        how: crate::kicadpins::How,
        library: String,
    },
    PinTable,
}

/// The symbol to make.
#[derive(Clone, Debug, PartialEq)]
pub enum SymbolPlan {
    /// Not asked for, or nothing to draw it from.
    None,
    /// A two-pin class's template (or the library's own of the class).
    Template(Class),
    /// A box of these pins.
    Pins {
        name: String,
        class: Class,
        from: PinsFrom,
        pins: Vec<PinSpec>,
    },
}

/// The KiCad footprint to import.
#[derive(Clone, Debug, PartialEq)]
pub struct FootprintPlan {
    pub lib: String,
    pub name: String,
}

/// Its model.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelPlan {
    /// Not asked for, or the footprint names none.
    None,
    /// In the install's models folder, or kept in the cache already.
    OnDisk,
    /// To fetch into the cache: `<Lib>.3dshapes/<file>.step`.
    Fetch(String),
}

/// One thing a person must still check.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Review {
    pub item: &'static str,
    pub reason: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

/// What a record makes.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub symbol: SymbolPlan,
    pub footprint: Option<FootprintPlan>,
    pub model: ModelPlan,
    pub needs_review: Vec<Review>,
}

/// The template class a two-pin category is drawn with.
pub fn two_pin(c: Category) -> Option<Class> {
    Some(match c {
        Category::Resistor => Class::Resistor,
        Category::Capacitor => Class::Capacitor,
        Category::Inductor | Category::FerriteBead => Class::Inductor,
        Category::Diode => Class::Diode,
        Category::Led => Class::Led,
        _ => return None,
    })
}

/// The box class a category's pins are drawn as.
fn box_class(c: Option<Category>) -> Class {
    match c {
        Some(Category::Regulator) => Class::Regulator,
        Some(Category::Connector) => Class::Connector,
        _ => Class::Ic,
    }
}

/// The designator letters a category's parts take.
pub fn prefix_for(c: Option<Category>) -> &'static str {
    match c {
        Some(Category::Resistor) => "R",
        Some(Category::Capacitor) => "C",
        Some(Category::Inductor) => "L",
        Some(Category::FerriteBead) => "FB",
        Some(Category::Diode) | Some(Category::Led) => "D",
        Some(Category::Transistor) => "Q",
        Some(Category::Crystal) => "Y",
        Some(Category::Connector) => "J",
        Some(Category::Switch) => "SW",
        Some(Category::Fuse) => "F",
        _ => "U",
    }
}

/// The model a KiCad footprint file names, as `<Lib>.3dshapes/<file>`
/// with a `.step` extension (KiCad 9 names `.step`; an older `.wrl` has a
/// STEP beside it).
pub fn model_of(footprint_file: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(footprint_file).ok()?;
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with("(model "))?;
    let path = line.split('"').nth(1)?.replace('\\', "/");
    let mut parts = path.rsplit('/');
    let (file, folder) = (parts.next()?, parts.next()?);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    folder
        .ends_with(".3dshapes")
        .then(|| format!("{folder}/{stem}.step"))
}

fn review(
    item: &'static str,
    reason: &'static str,
    message: String,
    fix: Option<String>,
) -> Review {
    Review {
        item,
        reason,
        message,
        fix,
    }
}

/// `package`'s refusal: the candidates `found`, other makers' names for
/// it, and what else the part lacks, so one more command can answer it
/// all (#1901). No candidate is suggested: only the datasheet's exposed
/// pad tells them apart.
fn ambiguous(package: &str, found: &[String], index: &[String], reviews: &[Review]) -> Error {
    let named = |l: &[String]| -> Vec<String> { l.iter().map(|n| format!("kicad:{n}")).collect() };
    let others = named(&ryueda_parts::package::others(package, found, index));
    let mut message = format!(
        "package {package} is {} KiCad footprints: pick one with --footprint, by the datasheet's land pattern",
        found.len()
    );
    if !others.is_empty() {
        message += &format!(" (or one of {} under other names)", others.len());
    }
    let no_symbol = reviews.iter().any(|r| r.reason == "no_pin_source");
    if no_symbol {
        message += "; KiCad has no symbol for it either: give its pins with --pins";
    }
    let mut e = Error::new(Code::PartsFootprintAmbiguous, message)
        .with("package", package)
        .with(
            "fix",
            if no_symbol {
                "--footprint kicad:<LIB>:<NAME> --pins FILE"
            } else {
                "--footprint kicad:<LIB>:<NAME>"
            },
        )
        .with("candidates", named(found));
    if !others.is_empty() {
        e = e.with("others", others);
    }
    if !reviews.is_empty() {
        e = e.with("needs_review", reviews);
    }
    e
}

/// Decides what to make of `r` for `ask` from `libs`. A package of
/// several footprints, none chosen, is `parts_footprint_ambiguous` with
/// the candidates.
pub fn decide(r: &Record, ask: &Ask, libs: &Libraries) -> Result<Decision> {
    let mut reviews = Vec::new();
    let package = r.parameters.get("package").cloned().unwrap_or_default();
    // The symbol.
    let mut kicad_fp = None;
    let symbol = if let Some(n) = &ask.symbol_name {
        if ask.pins.is_some() {
            return Err(Error::new(
                Code::InvalidParam,
                "the pins come from KiCad's symbol or from --pins, not both",
            )
            .with("param", "pins"));
        }
        let f = crate::kicadpins::named(libs, n)?;
        kicad_fp = f.footprint;
        SymbolPlan::Pins {
            name: f.name,
            class: box_class(r.category),
            from: PinsFrom::Kicad {
                how: f.how,
                library: f.library,
            },
            pins: f.pins,
        }
    } else if !ask.symbol {
        SymbolPlan::None
    } else if let Some(pins) = &ask.pins {
        SymbolPlan::Pins {
            name: r.mpn.clone(),
            class: box_class(r.category),
            from: PinsFrom::PinTable,
            pins: pins.clone(),
        }
    } else if let Some(c) = r.category.and_then(two_pin) {
        SymbolPlan::Template(c)
    } else {
        match crate::kicadpins::find(libs, &r.mpn)? {
            Some(f) => {
                if f.how == crate::kicadpins::How::Family && !ask.has_symbol {
                    reviews.push(review(
                        "symbol",
                        "pins_from_family",
                        format!(
                            "pins from KiCad's {} (a family of {}): check names and types against the datasheet",
                            f.name, r.mpn
                        ),
                        None,
                    ));
                }
                kicad_fp = f.footprint.clone();
                SymbolPlan::Pins {
                    name: f.name,
                    class: box_class(r.category),
                    from: PinsFrom::Kicad {
                        how: f.how,
                        library: f.library,
                    },
                    pins: f.pins,
                }
            }
            None if ask.has_symbol => SymbolPlan::None,
            None => {
                reviews.push(review(
                    "symbol",
                    "no_pin_source",
                    format!(
                        "no KiCad symbol names {}: give its pins from the datasheet",
                        r.mpn
                    ),
                    Some(format!(
                        "ryueda libcomp create <name> --from {}:{} --pins FILE",
                        r.source, r.key
                    )),
                ));
                SymbolPlan::None
            }
        }
    };
    // The footprint.
    let mut footprint = None;
    if ask.footprint {
        let index = libs.footprint_names();
        let chosen = match &ask.footprint_name {
            Some(n) => Some(n.clone()),
            None => match ryueda_parts::package::footprints(&package, r.category, &index) {
                ryueda_parts::package::Match::One(n) => Some(n),
                ryueda_parts::package::Match::Several(c) => {
                    match kicad_fp.filter(|k| c.contains(k)) {
                        // KiCad's own symbol names one of them.
                        Some(k) => Some(k),
                        None => {
                            return Err(ambiguous(&package, &c, &index, &reviews));
                        }
                    }
                }
                ryueda_parts::package::Match::None => kicad_fp.filter(|k| index.contains(k)),
            },
        };
        match chosen {
            Some(n) => {
                let (lib, name) = n.split_once(':').ok_or_else(|| {
                    Error::new(Code::InvalidParam, format!("{n} isn't <lib>:<name>"))
                        .with("param", "footprint")
                })?;
                if libs.footprint_file(lib, name).is_none() {
                    return Err(Error::new(
                        Code::NotFound,
                        format!("KiCad's libraries here have no footprint {n}"),
                    )
                    .with("param", "footprint"));
                }
                reviews.push(review(
                    "footprint",
                    "land_pattern_unchecked",
                    format!(
                        "{n}'s land pattern is compared with nothing: check it against the datasheet's"
                    ),
                    None,
                ));
                footprint = Some(FootprintPlan {
                    lib: lib.to_owned(),
                    name: name.to_owned(),
                });
            }
            None => reviews.push(review(
                "footprint",
                "no_kicad_match",
                format!("package {package:?} maps to no KiCad footprint"),
                Some("ryueda libcomp edit <id> --footprint <id> once one is drawn (footprint create)".into()),
            )),
        }
    }
    // The model.
    let model = match (&footprint, ask.model) {
        (Some(f), true) => {
            let file = libs.footprint_file(&f.lib, &f.name).expect("checked above");
            match model_of(&file) {
                None => {
                    reviews.push(review(
                        "model",
                        "no_model",
                        format!("{}:{} names no 3D model", f.lib, f.name),
                        None,
                    ));
                    ModelPlan::None
                }
                Some(rel) => {
                    let on_disk = libs.models.as_ref().is_some_and(|m| m.join(&rel).is_file())
                        || libs
                            .cache
                            .as_ref()
                            .is_some_and(|c| ryueda_parts::kicad::model::held(c, &rel).is_some());
                    if on_disk {
                        ModelPlan::OnDisk
                    } else {
                        ModelPlan::Fetch(rel)
                    }
                }
            }
        }
        _ => ModelPlan::None,
    };
    Ok(Decision {
        symbol,
        footprint,
        model,
        needs_review: reviews,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryueda_parts::category::Category as C;

    fn libs() -> Libraries {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib");
        Libraries::find(&|_: &str| None, &[root], None).unwrap()
    }

    fn rec(mpn: &str, cat: C, package: &str) -> Record {
        let mut r = Record::new("jlc", "C1");
        r.mpn = mpn.into();
        r.category = Some(cat);
        r.parameters.insert("package".into(), package.into());
        r
    }

    fn reasons(d: &Decision) -> Vec<(&str, &str)> {
        d.needs_review.iter().map(|n| (n.item, n.reason)).collect()
    }

    #[test]
    fn a_regulator_takes_kicads_pins_footprint_and_model() {
        let d = decide(
            &rec("TPS7A2033PDBVR", C::Regulator, "SOT-23-5"),
            &Ask::default(),
            &libs(),
        )
        .unwrap();
        let SymbolPlan::Pins {
            name,
            class,
            from,
            pins,
        } = &d.symbol
        else {
            panic!("{:?}", d.symbol)
        };
        assert_eq!(
            (name.as_str(), *class, pins.len()),
            ("TPS7A20xxPDBV", Class::Regulator, 5)
        );
        assert_eq!(
            from,
            &PinsFrom::Kicad {
                how: crate::kicadpins::How::Family,
                library: "Ryu_Parts".into()
            }
        );
        assert_eq!(
            d.footprint,
            Some(FootprintPlan {
                lib: "Package_TO_SOT_SMD".into(),
                name: "SOT-23-5".into()
            })
        );
        assert_eq!(d.model, ModelPlan::OnDisk);
        assert_eq!(
            reasons(&d),
            [
                ("symbol", "pins_from_family"),
                ("footprint", "land_pattern_unchecked")
            ]
        );
    }

    #[test]
    fn a_capacitor_takes_a_two_pin_template_and_the_chip_footprint() {
        let d = decide(
            &rec("CL05B104KO5NNNC", C::Capacitor, "0402"),
            &Ask::default(),
            &libs(),
        )
        .unwrap();
        assert_eq!(d.symbol, SymbolPlan::Template(Class::Capacitor));
        assert_eq!(
            d.footprint.as_ref().map(|f| f.name.as_str()),
            Some("C_0402_1005Metric")
        );
    }

    /// #1901: one refusal names every candidate, under any maker's name,
    /// and the symbol that is missing too.
    #[test]
    fn an_ambiguous_footprint_names_the_missing_symbol_too() {
        let d = tempfile::tempdir().unwrap();
        let so = d.path().join("footprints/Package_SO.pretty");
        std::fs::create_dir_all(&so).unwrap();
        std::fs::create_dir_all(d.path().join("symbols")).unwrap();
        for n in [
            "SOIC-8-1EP_3.9x4.9mm_P1.27mm_EP2.29x3mm",
            "SOIC-8-1EP_3.9x4.9mm_P1.27mm_EP2.62x3.51mm",
            "TI_SO-PowerPAD-8",
        ] {
            std::fs::write(so.join(format!("{n}.kicad_mod")), "(footprint)").unwrap();
        }
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/kicad-lib/symbols/Ryu_Parts.kicad_sym");
        std::fs::copy(fixture, d.path().join("symbols/Ryu_Parts.kicad_sym")).unwrap();
        let l = Libraries::find(&|_: &str| None, &[d.path().to_path_buf()], None).unwrap();
        let r = rec("TPS54331DDAR", C::Regulator, "SOIC-8-EP");
        let e = decide(&r, &Ask::default(), &l).unwrap_err();
        assert_eq!(e.code, Code::PartsFootprintAmbiguous);
        assert_eq!(e.details["candidates"].as_array().unwrap().len(), 2);
        assert_eq!(
            e.details["others"],
            serde_json::json!(["kicad:Package_SO:TI_SO-PowerPAD-8"])
        );
        assert_eq!(
            e.details["fix"],
            "--footprint kicad:<LIB>:<NAME> --pins FILE"
        );
        assert_eq!(e.details["needs_review"][0]["reason"], "no_pin_source");
        assert!(e.message.contains("--pins"), "{e:?}");
        // The caller's own symbol: nothing more to say of one.
        let ask = Ask {
            has_symbol: true,
            ..Ask::default()
        };
        let e = decide(&r, &ask, &l).unwrap_err();
        assert!(e.details.get("needs_review").is_none(), "{e:?}");
        assert_eq!(e.details["fix"], "--footprint kicad:<LIB>:<NAME>");
    }

    #[test]
    fn no_pin_source_and_an_unmapped_package_are_named() {
        let d = decide(&rec("XYZ123", C::Ic, "TO-92"), &Ask::default(), &libs()).unwrap();
        assert_eq!(d.symbol, SymbolPlan::None);
        assert!(d.footprint.is_none());
        assert_eq!(
            reasons(&d),
            [("symbol", "no_pin_source"), ("footprint", "no_kicad_match")]
        );
        assert!(
            d.needs_review[0]
                .fix
                .as_deref()
                .unwrap()
                .contains("--pins FILE")
        );
    }

    #[test]
    fn a_model_not_on_disk_is_to_fetch_and_a_named_footprint_wins() {
        let mut l = libs();
        l.models = None;
        let ask = Ask {
            footprint_name: Some("Package_TO_SOT_SMD:SOT-23-5".into()),
            ..Ask::default()
        };
        let d = decide(&rec("LMV358IDR", C::Ic, "SOIC-8"), &ask, &l).unwrap();
        assert_eq!(
            d.model,
            ModelPlan::Fetch("Package_TO_SOT_SMD.3dshapes/SOT-23-5.step".into())
        );
        let e = decide(
            &rec("LMV358IDR", C::Ic, "SOIC-8"),
            &Ask {
                footprint_name: Some("Package_SO:Nope".into()),
                ..Ask::default()
            },
            &l,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound);
    }
}
