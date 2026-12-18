//! Prices from the machine's catalogue cache (ryucad 46.E), which `bom
//! --prices` reads. Nothing fetches and nothing is written to a project,
//! so prices never move a revision. The arithmetic is exact (`Dec`).

use super::cache::{self, Series};
use super::{by_supplier, decode};
use ryueda_parts::dec::Dec;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A line's price.
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    /// The unit price at the break used.
    pub unit: Dec,
    pub currency: String,
    /// The break's quantity: from it up, `unit` each.
    pub at: u64,
    /// `unit` × the line's count.
    pub extended: Dec,
    /// When the cache fetched it, UTC seconds.
    pub fetched_at: u64,
}

/// `d` × `n`, exactly; `None` past `Dec`'s digits.
pub fn times(d: Dec, n: u64) -> Option<Dec> {
    Dec::new(d.mantissa().checked_mul(i128::from(n))?, d.exp())
}

/// `a` + `b`, exactly; `None` past `Dec`'s digits.
pub fn plus(a: Dec, b: Dec) -> Option<Dec> {
    let e = a.exp().min(b.exp());
    let up = |d: Dec| -> Option<i128> {
        d.mantissa()
            .checked_mul(10i128.checked_pow(u32::try_from(d.exp() - e).ok()?)?)
    };
    Dec::new(up(a)?.checked_add(up(b)?)?, e)
}

/// The cache's prices, each series read once.
pub struct Prices {
    root: PathBuf,
    series: RefCell<BTreeMap<(String, String), Option<Series>>>,
}

impl Prices {
    pub fn new(root: PathBuf) -> Prices {
        Prices {
            root,
            series: RefCell::new(BTreeMap::new()),
        }
    }

    /// `n` of `supplier`'s `mpn`, or why there is no price: an
    /// `unknown_supplier`, a series `not_synced` here, a model
    /// `not_listed` in it, or one with `no_price`.
    pub fn price(&self, supplier: &str, mpn: &str, n: u64) -> Result<Price, &'static str> {
        let conn = by_supplier(supplier).ok_or("unknown_supplier")?;
        let code = match decode(mpn) {
            Some((c, d)) if c.name == conn.name => d.series,
            _ => super::catalogue::among(&self.root, mpn)
                .ok()
                .flatten()
                .filter(|(c, _)| c.name == conn.name)
                .map(|(_, s)| s)
                .ok_or("not_synced")?,
        };
        let key = (conn.name.to_owned(), code.clone());
        let mut memo = self.series.borrow_mut();
        let s = memo
            .entry(key)
            .or_insert_with(|| {
                cache::read_series(&self.root, conn.name, &code)
                    .ok()
                    .flatten()
            })
            .as_ref()
            .ok_or("not_synced")?;
        let m = s.model(mpn).ok_or("not_listed")?;
        let b = m
            .prices
            .iter()
            .rev()
            .find(|b| b.quantity <= n)
            .or(m.prices.first())
            .ok_or("no_price")?;
        let unit = Dec::parse(&b.unit).ok_or("no_price")?;
        Ok(Price {
            unit,
            currency: s.currency.clone(),
            at: b.quantity,
            extended: times(unit, n).ok_or("no_price")?,
            fetched_at: s.fetched_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::catalogue::tests::synced_root;

    #[test]
    fn a_price_is_exact_at_its_break_and_says_why_when_there_is_none() {
        let dir = synced_root();
        let p = Prices::new(dir.path().to_path_buf());
        let x = p.price("JLCMC", "HGYG-Z-2015-M6-L18", 3).unwrap();
        assert_eq!(x.unit.to_string(), "0.3122");
        assert_eq!(x.extended.to_string(), "0.9366");
        assert_eq!((x.currency.as_str(), x.at), ("USD", 1));
        assert_eq!(x.fetched_at, 1_765_000_000);
        // 0.0105 × 1000 is 10.5, exactly.
        assert_eq!(
            p.price("jlcmc", "EDLA-S1-M3-L8", 1000)
                .unwrap()
                .extended
                .to_string(),
            "10.5"
        );
        assert_eq!(
            p.price("JLCMC", "EDLA-J2-M3-L8", 1).unwrap_err(),
            "no_price"
        );
        assert_eq!(
            p.price("JLCMC", "EDLA-S1-M3-L99", 1).unwrap_err(),
            "not_listed"
        );
        assert_eq!(
            p.price("JLCMC", "EDLG-S1-M6-L8", 1).unwrap_err(),
            "not_synced"
        );
        assert_eq!(p.price("JLCMC", "DSBA-12-50", 1).unwrap_err(), "not_synced");
        assert_eq!(p.price("Acme", "X-1", 1).unwrap_err(), "unknown_supplier");
        let sum = plus(Dec::parse("0.6244").unwrap(), Dec::parse("0.0105").unwrap()).unwrap();
        assert_eq!(sum.to_string(), "0.6349");
        assert_eq!(
            times(Dec::parse("0.0069").unwrap(), 0).unwrap().to_string(),
            "0"
        );
    }
}
