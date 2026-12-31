//! The Library tile's model (ryueda 19.E, design 1361 phase 10): the
//! project's libraries from `lib.list`, each one's components, symbols
//! and footprints from `libcomp.list`, `symbol.list` and
//! `footprint.list`, a search through `parts.search`'s conditions, and
//! the chosen object's page: `libcomp.show`, and the previews
//! `symbol.scene` and `footprint.scene` answer. Nothing here talks to the
//! daemon: the window sends what these make and hands back what comes.
//!
//! People don't model: the tile places nothing. Copy reference gives an
//! agent the object's reference, and Request… pins a request to it.

use ryu_doc::error::Error;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What a row of the tile is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Libcomp,
    Symbol,
    Footprint,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Libcomp, Kind::Symbol, Kind::Footprint];

    /// The list request's method, and its answer's list key.
    pub fn list(self) -> (&'static str, &'static str) {
        match self {
            Kind::Libcomp => ("libcomp.list", "libcomps"),
            Kind::Symbol => ("symbol.list", "symbols"),
            Kind::Footprint => ("footprint.list", "footprints"),
        }
    }

    /// The kind of a library object's reference,
    /// `lib/<alias>/<libcomp|symbol|footprint>/<id>`; none for anything
    /// else.
    pub fn of_reference(r: &str) -> Option<Kind> {
        let mut it = r.split('/');
        let (Some("lib"), Some(alias), Some(kind), Some(id), None) =
            (it.next(), it.next(), it.next(), it.next(), it.next())
        else {
            return None;
        };
        if alias.is_empty() || id.is_empty() {
            return None;
        }
        match kind {
            "libcomp" => Some(Kind::Libcomp),
            "symbol" => Some(Kind::Symbol),
            "footprint" => Some(Kind::Footprint),
            _ => None,
        }
    }

    /// The heading its rows go under.
    pub fn title(self) -> &'static str {
        match self {
            Kind::Libcomp => "Components",
            Kind::Symbol => "Symbols",
            Kind::Footprint => "Footprints",
        }
    }
}

/// One object of a library, as its list gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: Kind,
    /// `lib/<alias>/<kind>/<id>`: what the page, Copy reference and a
    /// request name it by.
    pub reference: String,
    pub id: String,
    /// A component's value, else the object's name, else its ID.
    pub title: String,
    /// A component's category (`resistor`), empty for the others.
    pub category: String,
    pub mpn: String,
    /// A component's maker, as `libcomp.list` gives it.
    pub maker: String,
    pub faults: u64,
    /// Why its file doesn't read.
    pub error: Option<String>,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

/// The rows of a list answer of `kind`.
pub fn rows(kind: Kind, v: &Value) -> Vec<Row> {
    v[kind.list().1]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let id = s(&r["id"]);
            let title = [&r["value"], &r["name"]]
                .iter()
                .map(|x| s(x))
                .find(|x| !x.is_empty())
                .unwrap_or_else(|| id.clone());
            Row {
                kind,
                reference: s(&r["reference"]),
                id,
                title,
                category: s(&r["category"]),
                mpn: s(&r["mpn"]),
                maker: s(&r["manufacturer"]),
                faults: r["faults"].as_u64().unwrap_or(0),
                error: r["error"]["message"].as_str().map(str::to_owned),
            }
        })
        .collect()
}

/// One library of the project, and what of it has been listed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lib {
    pub alias: String,
    pub revision: String,
    /// How many of each `lib.list` counts.
    pub counts: BTreeMap<Kind, u64>,
    pub faults: usize,
    /// Why the library couldn't be read, such as a folder that isn't
    /// there: nothing of it is listed (#1969).
    pub error: Option<String>,
    /// Each kind's rows, once listed.
    pub rows: BTreeMap<Kind, Vec<Row>>,
}

/// The libraries of a `lib.list` answer, this project's own first.
pub fn libs(v: &Value) -> Vec<Lib> {
    let mut out: Vec<Lib> = v["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| Lib {
            alias: s(&l["alias"]),
            revision: s(&l["revision"]),
            counts: Kind::ALL
                .iter()
                .map(|k| (*k, l[k.list().1].as_u64().unwrap_or(0)))
                .collect(),
            faults: l["faults"].as_array().map_or(0, Vec::len),
            error: l["error"].is_object().then(|| {
                l["error"]["message"]
                    .as_str()
                    .unwrap_or("can't be read")
                    .to_owned()
            }),
            rows: BTreeMap::new(),
        })
        .collect();
    out.sort_by_key(|l| (l.alias != "self", l.alias.clone()));
    out
}

/// What the tile narrows its rows by.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// `parts search`'s conditions, space-separated
    /// (`capacitance=100nF voltage_rating>=16V package~0603`); a word
    /// that isn't a condition matches a row's title, ID or MPN.
    pub query: String,
    /// One category, or every one.
    pub category: Option<String>,
    /// Text a component's maker must hold, ignoring case.
    pub maker: String,
    /// Only components the open design places.
    pub used: bool,
}

impl Filter {
    /// The query's conditions (`name=value`, `>=`, `<=`, `~`), for
    /// `parts.search`, and its other words.
    pub fn split(&self) -> (Vec<String>, Vec<String>) {
        self.query
            .split_whitespace()
            .map(str::to_owned)
            .partition(|w| ["=", "~", ">=", "<="].iter().any(|op| w.contains(op)))
    }

    /// What `parts.search` is sent for the conditions and the category,
    /// the library alone and never the network; `None` when there is
    /// nothing to search with.
    pub fn search(&self) -> Option<Value> {
        let (conditions, _) = self.split();
        if conditions.is_empty() && self.category.is_none() {
            return None;
        }
        let mut v =
            json!({"conditions": conditions, "in": ["library"], "offline": true, "limit": 500});
        if let Some(c) = &self.category {
            v["category"] = json!(c);
        }
        Some(v)
    }
}

/// The library components a `parts.search` answer found, by reference:
/// those meeting every condition it was asked (its results are ranked,
/// and `meets` counts the conditions each meets).
pub fn found(v: &Value) -> BTreeSet<String> {
    let asked = v["query"]["conditions"].as_array().map_or(0, Vec::len) as u64;
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["meets"].as_u64().unwrap_or(0) >= asked)
        .filter_map(|r| r["component"].as_str().map(str::to_owned))
        .collect()
}

/// The datasheet links of a `libcomp.show` answer: the maker's first,
/// then the distributor's, each with its title.
pub fn datasheets(v: &Value) -> Vec<(&'static str, String)> {
    let l = &v["libcomp"];
    [
        ("Maker's datasheet", &l["maker_datasheet"]),
        ("Distributor's datasheet", &l["datasheet"]),
    ]
    .into_iter()
    .filter_map(|(t, u)| {
        u.as_str()
            .filter(|u| !u.is_empty())
            .map(|u| (t, u.to_owned()))
    })
    .collect()
}

/// A footprint's pads, courtyard, height and models, from
/// `footprint.scene`'s `facts`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub pads: u64,
    pub courtyard: bool,
    pub height_nm: Option<i64>,
    /// Each model's path and whether its file is there.
    pub models: Vec<(String, bool)>,
}

impl Facts {
    pub fn of(v: &Value) -> Option<Facts> {
        let f = v.get("facts")?;
        Some(Facts {
            pads: f["pads"].as_u64().unwrap_or(0),
            courtyard: f["courtyard"].as_bool().unwrap_or(false),
            height_nm: f["height_nm"].as_i64(),
            models: f["models"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| {
                    (
                        m["path"].as_str().unwrap_or("").to_owned(),
                        m["present"].as_bool().unwrap_or(false),
                    )
                })
                .collect(),
        })
    }

    /// The page's lines: `4 pads`, `courtyard` or `no courtyard`, the
    /// height in millimetres, each model present or missing.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![
            format!("{} pads", self.pads),
            if self.courtyard {
                "courtyard"
            } else {
                "no courtyard"
            }
            .to_owned(),
        ];
        if let Some(h) = self.height_nm {
            out.push(format!("height {} mm", h as f64 / 1e6));
        }
        if self.models.is_empty() {
            out.push("no 3D model".to_owned());
        }
        for (path, present) in &self.models {
            out.push(format!(
                "{path}: {}",
                if *present { "present" } else { "missing" }
            ));
        }
        out
    }
}

/// The chosen object's page: its row, and what has come of it.
#[derive(Debug, Default)]
pub struct Page {
    pub kind: Option<Kind>,
    pub reference: String,
    /// `libcomp.show`, for a component.
    pub show: Option<Value>,
    /// The symbol's preview, drawn as the sheet is.
    pub symbol: Option<crate::core::scene::Scene>,
    /// The symbol `symbol` draws, as `lib/<alias>/symbol/<id>`: what the
    /// tile keys its cut on, since a scene doesn't name it.
    pub symbol_of: Option<String>,
    /// The footprint's preview, drawn as the board is.
    pub footprint: Option<crate::core::board::Board>,
    /// The footprint `footprint` draws: `footprint.scene` names its
    /// board "", so the tile keys its cut on this (#1966).
    pub footprint_of: Option<String>,
    /// What `footprint.scene` says of the footprint beside its drawing.
    pub facts: Option<Facts>,
    /// A library project's component's release state, as
    /// `release.list` words it (`released at B`); none where it has none.
    pub release: Option<String>,
    /// A preview's or the page's refusal.
    pub error: Option<Error>,
}

impl Page {
    /// The symbol and footprint a component's page previews: its own,
    /// each as `lib/<alias>/<kind>/<id>` of the component's library.
    pub fn parts(&self) -> (Option<String>, Option<String>) {
        let Some(v) = &self.show else {
            return (None, None);
        };
        let alias = library_of(&self.reference);
        let of = |r: &Value, kind: &str| -> Option<String> {
            let id = r["id"].as_str()?;
            let lib = r["library"].as_str().unwrap_or(&alias);
            Some(format!("lib/{lib}/{kind}/{id}"))
        };
        (
            of(&v["libcomp"]["symbol"], "symbol"),
            v["libcomp"]["footprints"]
                .as_array()
                .and_then(|f| f.first())
                .and_then(|f| of(&f["footprint"], "footprint")),
        )
    }
}

/// The release state of a `release.list --part` answer, as its text.
pub fn release_of(v: &Value) -> Option<String> {
    let p = v["parts"].as_array()?.first()?;
    p["text"]
        .as_str()
        .or(p["state"].as_str())
        .map(str::to_owned)
}

/// The alias of a `lib/<alias>/<kind>/<id>` reference (`self` for any
/// other).
pub fn library_of(reference: &str) -> String {
    match reference.split('/').collect::<Vec<_>>().as_slice() {
        ["lib", alias, _, _] => (*alias).to_owned(),
        _ => "self".to_owned(),
    }
}

/// The tile's state.
#[derive(Debug, Default)]
pub struct Library {
    pub libs: Vec<Lib>,
    pub filter: Filter,
    /// What `parts.search` found for the filter, while it narrows.
    pub found: Option<BTreeSet<String>>,
    /// The filter `found` was asked with.
    pub searched: Option<Value>,
    pub page: Page,
    /// `lib.list`'s refusal.
    pub error: Option<Error>,
    /// Whether `lib.list` has answered.
    pub read: bool,
}

impl Library {
    /// `lib.list` came: the libraries, keeping the rows of any still
    /// at the same revision.
    pub fn listed(&mut self, v: &Value) {
        let mut libs = libs(v);
        for l in &mut libs {
            if let Some(old) = self
                .libs
                .iter()
                .find(|o| o.alias == l.alias && o.revision == l.revision)
            {
                l.rows = old.rows.clone();
            }
        }
        self.libs = libs;
        self.error = None;
        self.read = true;
    }

    /// The lists to ask for: each kind of each library not yet listed;
    /// none of a library that can't be read.
    pub fn unlisted(&self) -> Vec<(String, Kind)> {
        self.libs
            .iter()
            .filter(|l| l.error.is_none())
            .flat_map(|l| {
                Kind::ALL
                    .into_iter()
                    .filter(|k| !l.rows.contains_key(k))
                    .map(|k| (l.alias.clone(), k))
            })
            .collect()
    }

    /// A list of library `alias` came.
    pub fn rows_of(&mut self, alias: &str, kind: Kind, v: &Value) {
        if let Some(l) = self.libs.iter_mut().find(|l| l.alias == alias) {
            l.rows.insert(kind, rows(kind, v));
        }
    }

    /// The categories the listed components fall in.
    pub fn categories(&self) -> Vec<String> {
        let set: BTreeSet<String> = self
            .libs
            .iter()
            .flat_map(|l| l.rows.get(&Kind::Libcomp).into_iter().flatten())
            .map(|r| r.category.clone())
            .filter(|c| !c.is_empty())
            .collect();
        set.into_iter().collect()
    }

    /// Library `alias`'s rows of `kind` the filter keeps, components by
    /// category and in the library's order within it. `used` are the
    /// references the open design places.
    pub fn shown<'a>(&'a self, alias: &str, kind: Kind, used: &BTreeSet<String>) -> Vec<&'a Row> {
        let f = &self.filter;
        let (_, words) = f.split();
        let narrowed = f.search().is_some();
        let mut rows: Vec<&Row> = self
            .libs
            .iter()
            .filter(|l| l.alias == alias)
            .flat_map(|l| l.rows.get(&kind).into_iter().flatten())
            .filter(|r| {
                let component = kind == Kind::Libcomp;
                // Conditions and a category judge components alone.
                if narrowed && !component {
                    return false;
                }
                if narrowed
                    && !self
                        .found
                        .as_ref()
                        .is_some_and(|x| x.contains(&r.reference))
                {
                    return false;
                }
                if f.used && !(component && used.contains(&r.reference)) {
                    return false;
                }
                if !f.maker.is_empty() {
                    // Every listed component's maker, not only the open
                    // page's (review round 1 on #1953).
                    if !component || !r.maker.to_lowercase().contains(&f.maker.to_lowercase()) {
                        return false;
                    }
                }
                words.iter().all(|w| {
                    let w = w.to_lowercase();
                    [&r.title, &r.id, &r.mpn]
                        .iter()
                        .any(|x| x.to_lowercase().contains(&w))
                })
            })
            .collect();
        if kind == Kind::Libcomp {
            // Listed by ID, headed by category (#2251).
            rows.sort_by(|a, b| a.category.cmp(&b.category));
        }
        rows
    }

    /// Chooses an object: its page, empty until its answers come.
    pub fn choose(&mut self, kind: Kind, reference: &str) {
        self.page = Page {
            kind: Some(kind),
            reference: reference.to_owned(),
            ..Page::default()
        };
    }
}

/// Where the open design places library component `reference`: each
/// occurrence's designator and reference path, from the netlist the
/// Navigator holds (`of` names the component as its list does).
pub fn where_used(
    occurrences: &[(String, String, String, String)],
    reference: &str,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = occurrences
        .iter()
        .filter(|(_, _, of, _)| of == reference)
        .map(|(refdes, _, _, r)| (refdes.clone(), r.clone()))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed() -> Library {
        let mut l = Library::default();
        l.listed(&json!({"libraries": [
            {"alias": "passives", "revision": "p1", "libcomps": 1, "symbols": 0, "footprints": 0, "faults": []},
            {"alias": "self", "revision": "s1", "libcomps": 2, "symbols": 1, "footprints": 1, "faults": []},
        ]}));
        l.rows_of("self", Kind::Libcomp, &json!({"libcomps": [
            {"id": "c_0_1uf", "reference": "lib/self/libcomp/c_0_1uf", "value": "0.1uF", "category": "capacitor", "mpn": "CL10B104", "manufacturer": "Samsung", "faults": 0},
            {"id": "r_10k", "reference": "lib/self/libcomp/r_10k", "value": "10k", "category": "resistor", "mpn": "", "manufacturer": "Yageo", "faults": 1},
        ]}));
        l.rows_of(
            "self",
            Kind::Symbol,
            &json!({"symbols": [
                {"id": "r", "reference": "lib/self/symbol/r", "name": "R", "faults": 0},
            ]}),
        );
        l
    }

    #[test]
    fn libraries_list_own_first_and_ask_for_each_list_once() {
        let l = listed();
        assert_eq!(l.libs[0].alias, "self");
        assert_eq!(l.libs[0].counts[&Kind::Libcomp], 2);
        assert_eq!(
            l.unlisted(),
            vec![
                ("self".to_owned(), Kind::Footprint),
                ("passives".to_owned(), Kind::Libcomp),
                ("passives".to_owned(), Kind::Symbol),
                ("passives".to_owned(), Kind::Footprint),
            ]
        );
        // The same revision keeps its rows; a new one asks again.
        let mut again = listed();
        again.listed(&json!({"libraries": [{"alias": "self", "revision": "s1"}]}));
        assert!(again.libs[0].rows.contains_key(&Kind::Libcomp));
        again.listed(&json!({"libraries": [{"alias": "self", "revision": "s2"}]}));
        assert!(again.libs[0].rows.is_empty());
        assert_eq!(l.categories(), ["capacitor", "resistor"]);
    }

    /// #1969: a library whose folder is missing keeps why, and is asked
    /// for no lists; read again, it is a library like any other.
    #[test]
    fn a_library_that_cant_be_read_keeps_why() {
        let mut l = Library::default();
        l.listed(&json!({"libraries": [
            {"alias": "passives", "path": "../passives", "error": {
                "code": "library_missing", "message": "library passives: no folder at ../passives", "details": {}}},
            {"alias": "self", "revision": "s1", "libcomps": 2, "faults": []},
        ]}));
        assert_eq!(l.libs[0].error, None);
        assert_eq!(
            l.libs[1].error.as_deref(),
            Some("library passives: no folder at ../passives")
        );
        assert!(l.unlisted().iter().all(|(a, _)| a == "self"));
        l.listed(&json!({"libraries": [{"alias": "passives", "revision": "p1"}]}));
        assert_eq!(l.libs[0].error, None);
        assert_eq!(l.unlisted().len(), Kind::ALL.len());
    }

    #[test]
    fn the_filter_searches_conditions_and_matches_words() {
        let mut l = listed();
        let none = BTreeSet::new();
        let titles = |l: &Library, k: Kind| -> Vec<String> {
            l.shown("self", k, &none)
                .iter()
                .map(|r| r.title.clone())
                .collect()
        };
        assert_eq!(titles(&l, Kind::Libcomp), ["0.1uF", "10k"]);
        l.filter.query = "cl10".into();
        assert_eq!(l.filter.search(), None, "a word alone searches nothing");
        assert_eq!(titles(&l, Kind::Libcomp), ["0.1uF"]);
        l.filter.query = "capacitance=100nF package~0603".into();
        assert_eq!(
            l.filter.search(),
            Some(json!({"conditions": ["capacitance=100nF", "package~0603"],
                        "in": ["library"], "offline": true, "limit": 500}))
        );
        // Until the search answers, nothing is shown; then what it found.
        assert!(titles(&l, Kind::Libcomp).is_empty());
        l.found = Some(found(&json!({
            "query": {"conditions": ["capacitance=100nF", "package~0603"]},
            "results": [
                {"component": "lib/self/libcomp/c_0_1uf", "meets": 2},
                {"component": "lib/self/libcomp/c_4_7uf", "meets": 1},
            ]
        })));
        assert_eq!(titles(&l, Kind::Libcomp), ["0.1uF"]);
        assert!(
            titles(&l, Kind::Symbol).is_empty(),
            "conditions judge components"
        );
        l.filter = Filter {
            used: true,
            ..Filter::default()
        };
        let used: BTreeSet<String> = ["lib/self/libcomp/r_10k".to_owned()].into();
        assert_eq!(
            l.shown("self", Kind::Libcomp, &used)
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["r_10k"]
        );
        // The maker judges every listed component, ignoring case, not
        // only the open page's (review round 1 on #1953).
        l.filter = Filter {
            maker: "yag".into(),
            ..Filter::default()
        };
        assert_eq!(titles(&l, Kind::Libcomp), ["10k"]);
        l.filter.maker = "SAMSUNG".into();
        assert_eq!(titles(&l, Kind::Libcomp), ["0.1uF"]);
        assert!(
            titles(&l, Kind::Symbol).is_empty(),
            "makers are components'"
        );
    }

    /// #2251: the list heads each category where it changes from one row to
    /// the next, so a category's components come together, by ID within it.
    #[test]
    fn a_categorys_components_are_shown_together() {
        let mut l = listed();
        l.rows_of("self", Kind::Libcomp, &json!({"libcomps": [
            {"id": "c_100nf", "reference": "lib/self/libcomp/c_100nf", "value": "100nF", "category": "capacitor", "faults": 0},
            {"id": "d_led", "reference": "lib/self/libcomp/d_led", "value": "red", "category": "diode", "faults": 0},
            {"id": "e_10uf", "reference": "lib/self/libcomp/e_10uf", "value": "10uF", "category": "capacitor", "faults": 0},
            {"id": "r_10k", "reference": "lib/self/libcomp/r_10k", "value": "10k", "category": "resistor", "faults": 0},
        ]}));
        let rows = l.shown("self", Kind::Libcomp, &BTreeSet::new());
        assert_eq!(
            rows.iter()
                .map(|r| (r.category.as_str(), r.id.as_str()))
                .collect::<Vec<_>>(),
            [
                ("capacitor", "c_100nf"),
                ("capacitor", "e_10uf"),
                ("diode", "d_led"),
                ("resistor", "r_10k"),
            ]
        );
    }

    #[test]
    fn a_page_names_its_previews_and_datasheets_maker_first() {
        let mut l = listed();
        l.choose(Kind::Libcomp, "lib/self/libcomp/r_10k");
        l.page.show = Some(json!({"libcomp": {
            "symbol": {"id": "r"},
            "footprints": [{"footprint": {"id": "r_0603"}}],
            "datasheet": "https://lcsc.example/r.pdf",
            "maker_datasheet": "https://yageo.example/rc.pdf",
        }}));
        assert_eq!(
            l.page.parts(),
            (
                Some("lib/self/symbol/r".to_owned()),
                Some("lib/self/footprint/r_0603".to_owned())
            )
        );
        assert_eq!(
            datasheets(l.page.show.as_ref().unwrap()),
            [
                (
                    "Maker's datasheet",
                    "https://yageo.example/rc.pdf".to_owned()
                ),
                (
                    "Distributor's datasheet",
                    "https://lcsc.example/r.pdf".to_owned()
                ),
            ]
        );
        let occ = vec![
            (
                "R2".into(),
                "10k".into(),
                "lib/self/libcomp/r_10k".into(),
                "buck/r2".into(),
            ),
            (
                "R1".into(),
                "10k".into(),
                "lib/self/libcomp/r_10k".into(),
                "buck/r1".into(),
            ),
            (
                "C1".into(),
                "1u".into(),
                "lib/self/libcomp/c_1u".into(),
                "buck/c1".into(),
            ),
        ];
        assert_eq!(
            where_used(&occ, "lib/self/libcomp/r_10k"),
            [
                ("R1".to_owned(), "buck/r1".to_owned()),
                ("R2".to_owned(), "buck/r2".to_owned())
            ]
        );
    }

    #[test]
    fn a_footprints_facts_say_what_is_missing() {
        let v = serde_json::json!({"facts": {
            "pads": 2, "courtyard": false, "height_nm": 550000,
            "models": [{"kind": "step", "path": "library/models/r.step", "present": false}]
        }});
        let f = Facts::of(&v).expect("facts");
        assert_eq!(
            f.lines(),
            [
                "2 pads",
                "no courtyard",
                "height 0.55 mm",
                "library/models/r.step: missing"
            ]
        );
        assert_eq!(Facts::of(&serde_json::json!({})), None);
    }

    #[test]
    fn a_library_reference_names_its_kind() {
        assert_eq!(
            Kind::of_reference("lib/self/libcomp/r_10k"),
            Some(Kind::Libcomp)
        );
        assert_eq!(
            Kind::of_reference("lib/passives/footprint/r_0603"),
            Some(Kind::Footprint)
        );
        assert_eq!(
            Kind::of_reference("lib/self/symbol/tps54331"),
            Some(Kind::Symbol)
        );
        for r in [
            "buck/r1",
            "lib/self/model/x",
            "lib//libcomp/x",
            "lib/self/libcomp/x/y",
        ] {
            assert_eq!(Kind::of_reference(r), None, "{r}");
        }
    }
}
