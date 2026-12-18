//! The machine's catalogue cache (ryucad 46.E, design 1404). It lives
//! under `components/<source>/` in ryucad's cache folder
//! (`RYUCAD_CACHE_DIR`), never in a project. It holds:
//! - `index.json` (kind `ryucad.component_index`), every series the
//!   source's site lists;
//! - one file per synced series (kind `ryucad.component_series`,
//!   `<SERIES>.json`), with its models as the page lists them (parameters,
//!   prices). Each is written whole and swapped in, so a sync stopped or
//!   failed leaves the file there was.
//!
//! Part numbers are decoded when read, never stored decoded. Prices are
//! only here, so they never move a revision.

use crate::error::{Code, Error, Result};
use ryueda_parts::time::{parse_rfc3339, rfc3339};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SERIES_KIND: &str = "ryucad.component_series";
pub const INDEX_KIND: &str = "ryucad.component_index";
pub const FORMAT: u64 = 1;
/// The index's file name in a source's folder.
pub const INDEX: &str = "index.json";

/// One price break: from `quantity` up, each at `unit` (decimal text in
/// the series' currency).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Break {
    pub quantity: u64,
    pub unit: String,
}

/// One model number of a series, as its page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub mpn: String,
    /// Its product code (`EDLA-S1`): the variant within the series.
    pub code: String,
    /// The page's parameters by their English names.
    pub params: BTreeMap<String, String>,
    /// Its price breaks, lowest quantity first; none when it has no price.
    pub prices: Vec<Break>,
}

/// A synced series.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    pub source: String,
    pub series: String,
    pub title: String,
    pub category: String,
    /// Its page on the site.
    pub url: String,
    /// Its catalogue PDF.
    pub datasheet: String,
    pub currency: String,
    /// When it was fetched, UTC seconds.
    pub fetched_at: u64,
    pub attributes: BTreeMap<String, String>,
    pub models: Vec<Model>,
}

/// A series the site lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub category: String,
    /// Its page on the site.
    pub url: String,
}

/// Every series a source's site lists, when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub source: String,
    pub fetched_at: u64,
    pub series: BTreeMap<String, Listed>,
}

/// The cache's `components` folder in ryucad's cache folder.
pub fn root() -> Result<PathBuf> {
    Ok(crate::cache::cache_dir()?.join("components"))
}

fn bad(what: &str, path: &Path) -> Error {
    Error::new(
        Code::InvalidJson,
        format!(
            "{}: {what}; run ryucad components sync to fetch it again",
            path.display()
        ),
    )
    .with("path", path.display().to_string())
}

fn io(path: &Path, e: std::io::Error) -> Error {
    Error::new(Code::Io, format!("{}: {e}", path.display()))
        .with("path", path.display().to_string())
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn texts(v: &Value) -> Option<BTreeMap<String, String>> {
    v.as_object()?
        .iter()
        .map(|(k, x)| Some((k.clone(), x.as_str()?.to_owned())))
        .collect()
}

fn header(v: &Value, kind: &str, path: &Path) -> Result<()> {
    if v["kind"] != kind {
        return Err(bad(&format!("not a {kind} file"), path));
    }
    match v["format"].as_u64() {
        Some(FORMAT) => Ok(()),
        Some(f) if f > FORMAT => Err(Error::new(
            Code::FormatTooNew,
            format!(
                "{} is format {f}; this ryucad reads {FORMAT}: update ryucad, or delete it and sync again",
                path.display()
            ),
        )
        .with("path", path.display().to_string())),
        _ => Err(bad("no format", path)),
    }
}

impl Model {
    pub fn to_json(&self) -> Value {
        json!({"mpn": self.mpn, "code": self.code, "params": self.params,
               "prices": self.prices.iter()
                   .map(|b| json!({"quantity": b.quantity, "unit": b.unit}))
                   .collect::<Vec<_>>()})
    }

    fn from_json(v: &Value) -> Option<Model> {
        Some(Model {
            mpn: text(v, "mpn")?,
            code: text(v, "code")?,
            params: texts(&v["params"])?,
            prices: v["prices"]
                .as_array()?
                .iter()
                .map(|b| {
                    Some(Break {
                        quantity: b["quantity"].as_u64()?,
                        unit: text(b, "unit")?,
                    })
                })
                .collect::<Option<_>>()?,
        })
    }
}

impl Series {
    pub fn to_json(&self) -> Value {
        json!({"format": FORMAT, "kind": SERIES_KIND, "source": self.source,
               "series": self.series, "title": self.title, "category": self.category,
               "url": self.url, "datasheet": self.datasheet, "currency": self.currency,
               "fetched_at": rfc3339(self.fetched_at), "attributes": self.attributes,
               "models": self.models.iter().map(Model::to_json).collect::<Vec<_>>()})
    }

    pub fn from_json(v: &Value, path: &Path) -> Result<Series> {
        header(v, SERIES_KIND, path)?;
        let read = || -> Option<Series> {
            Some(Series {
                source: text(v, "source")?,
                series: text(v, "series")?,
                title: text(v, "title")?,
                category: text(v, "category")?,
                url: text(v, "url")?,
                datasheet: text(v, "datasheet")?,
                currency: text(v, "currency")?,
                fetched_at: parse_rfc3339(v["fetched_at"].as_str()?)?,
                attributes: texts(&v["attributes"])?,
                models: v["models"]
                    .as_array()?
                    .iter()
                    .map(Model::from_json)
                    .collect::<Option<_>>()?,
            })
        };
        read().ok_or_else(|| bad("a series file that doesn't read", path))
    }

    /// Model `mpn`, if the series lists it.
    pub fn model(&self, mpn: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.mpn == mpn)
    }
}

impl Index {
    pub fn to_json(&self) -> Value {
        let series: Map<String, Value> = self
            .series
            .iter()
            .map(|(k, l)| (k.clone(), json!({"category": l.category, "url": l.url})))
            .collect();
        json!({"format": FORMAT, "kind": INDEX_KIND, "source": self.source,
               "fetched_at": rfc3339(self.fetched_at), "series": series})
    }

    pub fn from_json(v: &Value, path: &Path) -> Result<Index> {
        header(v, INDEX_KIND, path)?;
        let read = || -> Option<Index> {
            Some(Index {
                source: text(v, "source")?,
                fetched_at: parse_rfc3339(v["fetched_at"].as_str()?)?,
                series: v["series"]
                    .as_object()?
                    .iter()
                    .map(|(k, l)| {
                        Some((
                            k.clone(),
                            Listed {
                                category: text(l, "category")?,
                                url: text(l, "url")?,
                            },
                        ))
                    })
                    .collect::<Option<_>>()?,
            })
        };
        read().ok_or_else(|| bad("an index that doesn't read", path))
    }
}

/// A series' file name: its code is capitals, digits and `-`, so it is
/// never a path.
pub fn file_name(series: &str) -> Result<String> {
    let ok = !series.is_empty()
        && series.len() <= 64
        && series
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-');
    if !ok {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{series:?} isn't a series code (capitals, digits and -, as EDLA)"),
        )
        .with("param", "series")
        .with("value", series));
    }
    Ok(format!("{series}.json"))
}

fn read_json(path: &Path) -> Result<Option<Value>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(path, e)),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| bad(&e.to_string(), path))
}

fn write_json(path: &Path, v: &Value) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| io(d, e))?;
    }
    ryu_doc::source::write_atomic(path, ryu_doc::canonical::to_string(v))
}

/// Series `series` of `source`, if this machine has synced it.
pub fn read_series(root: &Path, source: &str, series: &str) -> Result<Option<Series>> {
    let path = root.join(source).join(file_name(series)?);
    read_json(&path)?
        .map(|v| Series::from_json(&v, &path))
        .transpose()
}

/// `s` written whole, replacing what was there.
pub fn write_series(root: &Path, s: &Series) -> Result<()> {
    write_json(
        &root.join(&s.source).join(file_name(&s.series)?),
        &s.to_json(),
    )
}

/// `source`'s index, if this machine has read one.
pub fn read_index(root: &Path, source: &str) -> Result<Option<Index>> {
    let path = root.join(source).join(INDEX);
    read_json(&path)?
        .map(|v| Index::from_json(&v, &path))
        .transpose()
}

pub fn write_index(root: &Path, i: &Index) -> Result<()> {
    write_json(&root.join(&i.source).join(INDEX), &i.to_json())
}

/// The series of `source` synced here, by code.
pub fn synced(root: &Path, source: &str) -> Result<Vec<String>> {
    let dir = root.join(source);
    let entries = match std::fs::read_dir(&dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(&dir, e)),
    };
    let mut out: Vec<String> = entries
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let code = name.strip_suffix(".json")?;
            (name != INDEX && file_name(code).is_ok()).then(|| code.to_owned())
        })
        .collect();
    out.sort();
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn edla(at: u64) -> Series {
        Series {
            source: "jlcmc".into(),
            series: "EDLA".into(),
            title: "Hex Socket Screw".into(),
            category: "E02".into(),
            url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
            datasheet: "https://jlcmc.com/api/pdf?serialCode=EDLA".into(),
            currency: "USD".into(),
            fetched_at: at,
            attributes: [("Standard".to_owned(), "Din 912-1983".to_owned())].into(),
            models: vec![
                Model {
                    mpn: "EDLA-S1-M3-L8".into(),
                    code: "EDLA-S1".into(),
                    params: [("Length(L)".to_owned(), "8".to_owned())].into(),
                    prices: vec![Break {
                        quantity: 1,
                        unit: "0.0105".into(),
                    }],
                },
                Model {
                    mpn: "EDLA-J2-M3-L8".into(),
                    code: "EDLA-J2".into(),
                    params: Default::default(),
                    prices: vec![],
                },
            ],
        }
    }

    #[test]
    fn series_and_the_index_go_to_files_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(read_series(root, "jlcmc", "EDLA").unwrap(), None);
        assert_eq!(read_index(root, "jlcmc").unwrap(), None);
        assert!(synced(root, "jlcmc").unwrap().is_empty());
        write_series(root, &edla(1_765_000_000)).unwrap();
        let back = read_series(root, "jlcmc", "EDLA").unwrap().unwrap();
        assert_eq!(back, edla(1_765_000_000));
        assert_eq!(
            back.model("EDLA-S1-M3-L8").unwrap().prices[0].unit,
            "0.0105"
        );
        let text = std::fs::read_to_string(root.join("jlcmc/EDLA.json")).unwrap();
        assert!(ryu_doc::canonical::is_canonical(&text), "{text}");
        assert!(
            text.contains("\"fetched_at\": \"2025-12-06T05:46:40Z\""),
            "{text}"
        );
        // Written whole again: the new one replaces the old.
        let mut newer = edla(1_765_000_100);
        newer.models.truncate(1);
        write_series(root, &newer).unwrap();
        assert_eq!(read_series(root, "jlcmc", "EDLA").unwrap().unwrap(), newer);
        let index = Index {
            source: "jlcmc".into(),
            fetched_at: 1_765_000_000,
            series: [(
                "EDLA".to_owned(),
                Listed {
                    category: "E02".into(),
                    url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
                },
            )]
            .into(),
        };
        write_index(root, &index).unwrap();
        assert_eq!(read_index(root, "jlcmc").unwrap().unwrap(), index);
        // The index isn't a series.
        assert_eq!(synced(root, "jlcmc").unwrap(), ["EDLA"]);
    }

    #[test]
    fn a_file_that_doesnt_read_says_so_and_how_to_mend_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("jlcmc")).unwrap();
        std::fs::write(root.join("jlcmc/EDLA.json"), "{\"kind\": 1").unwrap();
        let e = read_series(root, "jlcmc", "EDLA").unwrap_err();
        assert_eq!(e.code, Code::InvalidJson);
        assert!(
            e.message.contains("ryucad components sync"),
            "{}",
            e.message
        );
        let mut v = edla(5).to_json();
        v["format"] = serde_json::json!(2);
        std::fs::write(root.join("jlcmc/EDLA.json"), v.to_string()).unwrap();
        assert_eq!(
            read_series(root, "jlcmc", "EDLA").unwrap_err().code,
            Code::FormatTooNew
        );
        // A series code is capitals, digits and dashes: never a path.
        for bad in ["../x", "edla", "", "A/B"] {
            assert_eq!(
                file_name(bad).unwrap_err().code,
                Code::InvalidParam,
                "{bad}"
            );
        }
        assert_eq!(file_name("BSGY-C7-32").unwrap(), "BSGY-C7-32.json");
    }
}
