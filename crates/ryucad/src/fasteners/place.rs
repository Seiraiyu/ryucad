//! `fasteners.place` (ryucad 50.B, design 1500 Placing fastener stacks):
//! each joint's screw, washers and nut chosen, their parts made the first
//! time, and their instances, fastened mates and following patterns
//! written as one batch. Lengths on sale come from the machine's
//! catalogue cache for a catalogue series, else `components.json`'s
//! `lengths` (question 2089); nothing here reaches the network.

use crate::doc::components::Components;
use crate::error::{Code, Error, Result};
use crate::units::{Quantity, Unit};
use serde_json::{Value, json};
use std::path::Path;

/// One length on sale: metres, and the part number and product code when
/// the catalogue's.
#[derive(Clone, Debug, PartialEq)]
pub struct OnSale {
    pub length: f64,
    pub mpn: Option<String>,
    pub code: Option<String>,
}

/// A series' lengths on sale in one size, shortest first, and where they
/// were read: `catalogue`, `components.json` or `part`.
#[derive(Clone, Debug, PartialEq)]
pub struct Sale {
    pub series: String,
    pub size: String,
    pub source: &'static str,
    pub lengths: Vec<OnSale>,
}

/// A length as `components.json` or a decoder writes it, in metres: its
/// text, or a bare number in millimetres.
pub(crate) fn metres(v: &Value) -> Option<f64> {
    Quantity::from_json(v, Unit::Mm).ok().map(|q| q.meters())
}

/// A length in millimetres as a quantity's text: `8 mm`, `2.5 mm`.
pub(crate) fn mm_text(metres: f64) -> String {
    let mm = (metres * 1e3 * 1e6).round() / 1e6;
    format!("{mm} mm")
}

/// `series`'s lengths on sale in `size`: the cache's models when a
/// connector decodes the series (none when it isn't synced), else the
/// table's `lengths`. `code` keeps one product code's models only.
pub fn on_sale(
    cache: Option<&Path>,
    table: Option<&Components>,
    series: &str,
    size: &str,
    code: Option<&str>,
) -> Result<Option<Sale>> {
    if let Some(c) = crate::components::connector_of_series(series) {
        let Some(root) = cache else { return Ok(None) };
        let Some(s) = crate::components::cache::read_series(root, c.name, series)? else {
            return Ok(None);
        };
        let mut lengths: Vec<OnSale> = s
            .models
            .iter()
            .filter(|m| code.is_none_or(|k| m.code == k))
            .filter_map(|m| {
                let d = (c.decode)(&m.mpn)?;
                if d.size != size {
                    return None;
                }
                Some(OnSale {
                    length: metres(d.dimensions.get("length")?)?,
                    mpn: Some(m.mpn.clone()),
                    code: Some(m.code.clone()),
                })
            })
            .collect();
        lengths.sort_by(|a, b| a.length.total_cmp(&b.length).then(a.mpn.cmp(&b.mpn)));
        return Ok(Some(Sale {
            series: series.into(),
            size: size.into(),
            source: "catalogue",
            lengths,
        }));
    }
    let Some(e) = table.and_then(|t| t.series.get(series)) else {
        return Ok(None);
    };
    let Some(list) = e.sizes.get(size).and_then(|z| z.lengths.as_ref()) else {
        return Ok(None);
    };
    let mut lengths = list
        .iter()
        .map(|v| {
            metres(v)
                .map(|length| OnSale {
                    length,
                    mpn: None,
                    code: None,
                })
                .ok_or_else(|| {
                    Error::new(
                        Code::InvalidParam,
                        format!("{series} {size}'s length {v} isn't a length"),
                    )
                    .with("path", crate::doc::components::COMPONENTS)
                    .with("pointer", format!("/series/{series}/sizes/{size}/lengths"))
                })
        })
        .collect::<Result<Vec<_>>>()?;
    lengths.sort_by(|a, b| a.length.total_cmp(&b.length));
    Ok(Some(Sale {
        series: series.into(),
        size: size.into(),
        source: "components.json",
        lengths,
    }))
}

impl Sale {
    pub fn to_json(&self) -> Value {
        json!({"series": self.series, "size": self.size, "source": self.source,
               "lengths": self.lengths.iter().map(|l| json!({
                   "length_mm": l.length * 1e3, "mpn": l.mpn, "code": l.code}))
                   .collect::<Vec<_>>()})
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::components::cache::{Model, Series, write_series};

    /// A cache at a temp folder holding EDLA with M3 × 6, 8 (two codes),
    /// 12 and M4 × 8.
    pub(crate) fn cache() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let m = |mpn: &str, code: &str| Model {
            mpn: mpn.into(),
            code: code.into(),
            params: Default::default(),
            prices: Vec::new(),
        };
        write_series(
            dir.path(),
            &Series {
                source: "jlcmc".into(),
                series: "EDLA".into(),
                title: "Socket head".into(),
                category: "E02".into(),
                url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
                datasheet: String::new(),
                currency: "USD".into(),
                fetched_at: 0,
                attributes: Default::default(),
                models: vec![
                    m("EDLA-S1-M3-L6", "EDLA-S1"),
                    m("EDLA-S1-M3-L8", "EDLA-S1"),
                    m("EDLA-J2-M3-L8", "EDLA-J2"),
                    m("EDLA-S1-M3-L12", "EDLA-S1"),
                    m("EDLA-S1-M4-L8", "EDLA-S1"),
                ],
            },
        )
        .unwrap();
        dir
    }

    #[test]
    fn lengths_on_sale_come_from_the_cache_by_size_with_their_codes() {
        let dir = cache();
        let s = on_sale(Some(dir.path()), None, "EDLA", "M3", None)
            .unwrap()
            .unwrap();
        assert_eq!(s.source, "catalogue");
        let mm: Vec<f64> = s
            .lengths
            .iter()
            .map(|l| (l.length * 1e3).round())
            .collect();
        assert_eq!(mm, [6.0, 8.0, 8.0, 12.0]);
        assert_eq!(
            s.lengths[1].mpn.as_deref(),
            Some("EDLA-J2-M3-L8"),
            "by length, then MPN"
        );
        // A product code keeps only its own.
        let s = on_sale(Some(dir.path()), None, "EDLA", "M3", Some("EDLA-J2"))
            .unwrap()
            .unwrap();
        assert_eq!(s.lengths.len(), 1);
        // A series the cache hasn't synced has none.
        assert!(
            on_sale(Some(dir.path()), None, "EDLG", "M3", None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn lengths_on_sale_come_from_components_json_outside_the_catalogue() {
        let t = crate::doc::components::from_json(&serde_json::json!({
            "format": 2, "kind": "ryucad.components",
            "series": {"ACME": {"family": "socket_head_screw", "sizes": {"M3": {
                "lengths": ["10 mm", "6 mm", 8]}}}}}))
        .unwrap();
        let s = on_sale(None, Some(&t), "ACME", "M3", None).unwrap().unwrap();
        assert_eq!(s.source, "components.json");
        let mm: Vec<f64> = s
            .lengths
            .iter()
            .map(|l| (l.length * 1e3).round())
            .collect();
        assert_eq!(mm, [6.0, 8.0, 10.0], "sorted; a bare number is millimetres");
        assert!(s.lengths.iter().all(|l| l.mpn.is_none()));
        assert_eq!(mm_text(0.008), "8 mm");
        assert_eq!(mm_text(0.0025), "2.5 mm");
    }
}
