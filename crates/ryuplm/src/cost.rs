//! An item's recorded cost (design 1028): one amount, in a currency, for
//! `per` of the item's own units, with when and where it came from. A
//! fact someone recorded, never a calculation; its history is Git's, and
//! it never revises the item.

use crate::decimal::{Dec, PLACES};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::load::Catalogue;
use ryu_doc::files::{Obj, invalid};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cost {
    /// As written: a non-negative decimal.
    pub amount: String,
    /// Three capitals; `None` is the catalogue's currency.
    pub currency: Option<String>,
    /// As written: a positive decimal; `None` is 1.
    pub per: Option<String>,
    pub as_of: Option<crate::day::Day>,
    pub source: Option<String>,
}

/// Whether `c` has ISO 4217's shape: three capital letters. The list
/// itself isn't checked.
pub fn currency_ok(c: &str) -> bool {
    c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())
}

/// A positive decimal as `per` is written.
pub fn per_ok(s: &str) -> bool {
    Dec::parse(s).is_some_and(|d| !d.is_zero())
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| {
            !s.trim().is_empty() && s.chars().count() <= 200 && !s.chars().any(char::is_control)
        })
        .map(str::to_owned)
}

impl Cost {
    pub fn new(amount: &str) -> Cost {
        Cost {
            amount: amount.to_owned(),
            currency: None,
            per: None,
            as_of: None,
            source: None,
        }
    }

    pub fn from_json(v: &Value, at: &str) -> Result<Cost> {
        let mut o = Obj::new(v, at)?;
        let amount = o
            .take("amount")?
            .as_str()
            .filter(|s| Dec::parse(s).is_some())
            .map(str::to_owned)
            .ok_or_else(|| {
                invalid(
                    &format!("{at}/amount"),
                    "a non-negative decimal as text: digits, at most one point, at most 30 digits",
                )
            })?;
        let mut c = Cost::new(&amount);
        if let Some(x) = o.take_opt("currency") {
            c.currency = Some(
                x.as_str()
                    .filter(|s| currency_ok(s))
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        invalid(&format!("{at}/currency"), "three capital letters, as USD")
                    })?,
            );
        }
        if let Some(x) = o.take_opt("per") {
            c.per = Some(
                x.as_str()
                    .filter(|s| per_ok(s))
                    .map(str::to_owned)
                    .ok_or_else(|| invalid(&format!("{at}/per"), "a positive decimal as text"))?,
            );
        }
        if let Some(x) = o.take_opt("as_of") {
            c.as_of = Some(crate::day::at(x, &format!("{at}/as_of"))?);
        }
        if let Some(x) = o.take_opt("source") {
            c.source =
                Some(text(&x).ok_or_else(|| {
                    invalid(&format!("{at}/source"), "text, 1 to 200 characters")
                })?);
        }
        o.finish()?;
        Ok(c)
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"amount": self.amount});
        if let Some(c) = &self.currency {
            v["currency"] = json!(c);
        }
        if let Some(p) = &self.per {
            v["per"] = json!(p);
        }
        if let Some(d) = &self.as_of {
            v["as_of"] = json!(d.as_str());
        }
        if let Some(s) = &self.source {
            v["source"] = json!(s);
        }
        v
    }

    fn amount(&self) -> Dec {
        Dec::parse(&self.amount).unwrap_or_default()
    }

    fn per(&self) -> Option<Dec> {
        self.per
            .as_deref()
            .and_then(Dec::parse)
            .filter(|p| !p.is_zero())
    }

    /// What one of the item's units costs: amount ÷ per, exact when it
    /// ends, else rounded half-even to [`PLACES`] and `true`.
    pub fn unit(&self) -> (Dec, bool) {
        let a = self.amount();
        match self.per() {
            None => (a, false),
            Some(p) => a.div_round(&p, PLACES).unwrap_or((a, false)),
        }
    }

    /// What `quantity` of the item's units cost: quantity × amount ÷ per,
    /// the product exact, the division as [`Cost::unit`]'s.
    pub fn extended(&self, quantity: &Dec) -> (Dec, bool) {
        let qa = quantity.mul(&self.amount());
        match self.per() {
            None => (qa, false),
            Some(p) => qa.div_round(&p, PLACES).unwrap_or((qa, false)),
        }
    }

    /// The currency: its own, else the catalogue's.
    pub fn currency_in<'a>(&'a self, cat: &'a Catalogue) -> Option<&'a str> {
        self.currency
            .as_deref()
            .or(cat.manifest.cost.currency.as_deref())
    }

    /// The cost on one line, as textconv gives it:
    /// `12.50 USD per 100 (2026-11-01, Quote Q-2291)`.
    pub fn line(&self) -> String {
        let mut s = self.amount.clone();
        if let Some(c) = &self.currency {
            s.push(' ');
            s.push_str(c);
        }
        if let Some(p) = &self.per {
            s.push_str(&format!(" per {p}"));
        }
        let when: Vec<&str> = self
            .as_of
            .as_ref()
            .map(|d| d.as_str())
            .into_iter()
            .chain(self.source.as_deref())
            .collect();
        if !when.is_empty() {
            s.push_str(&format!(" ({})", when.join(", ")));
        }
        s
    }
}

/// `unit_cost` as answers give it: `{amount, currency, rounded?}`; `None`
/// when the currency can't be known.
pub fn unit_json(c: &Cost, cat: &Catalogue) -> Option<Value> {
    let cur = c.currency_in(cat)?;
    let (u, rounded) = c.unit();
    let mut v = json!({"amount": u.to_string(), "currency": cur});
    if rounded {
        v["rounded"] = json!(true);
    }
    Some(v)
}

/// `ryuplm.json`'s `cost`: the currency costs take when they name none.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Settings {
    pub currency: Option<String>,
}

impl Settings {
    pub fn is_empty(&self) -> bool {
        self.currency.is_none()
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({});
        if let Some(c) = &self.currency {
            v["currency"] = json!(c);
        }
        v
    }

    pub fn from_json(v: &Value) -> Result<Settings> {
        let mut o = Obj::new(v, "/cost")?;
        let mut s = Settings::default();
        if let Some(c) = o.take_opt("currency") {
            s.currency = Some(
                c.as_str()
                    .filter(|x| currency_ok(x))
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("/cost/currency", "three capital letters, as EUR"))?,
            );
        }
        o.finish()?;
        Ok(s)
    }
}

/// `cost_currency_missing` for item `id` when its cost names no currency
/// and the catalogue gives none: an error, the item file's own fault.
pub fn judge_item(cat: &Catalogue, id: &Id) -> Option<Error> {
    let c = cat.items[id].cost.as_ref()?;
    c.currency_in(cat).is_none().then(|| {
        Error::new(
            Code::CostCurrencyMissing,
            format!(
                "item {id}: its cost names no currency and ryuplm.json gives none; `ryuplm cost set {id} --currency …` or `ryuplm settings edit --currency …`"
            ),
        )
        .with("item", id)
        .with("pointer", "/cost")
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn quoted() -> Value {
        json!({"amount": "12.50", "currency": "USD", "per": "100", "as_of": "2026-11-01", "source": "Quote Q-2291"})
    }

    #[test]
    fn a_cost_reads_and_writes_as_written() {
        let c = Cost::from_json(&quoted(), "/cost").unwrap();
        assert_eq!(
            (c.amount.as_str(), c.per.as_deref()),
            ("12.50", Some("100"))
        );
        assert_eq!(c.to_json(), quoted());
        assert_eq!(c.unit(), (Dec::parse("0.125").unwrap(), false));
        assert_eq!(
            c.extended(&Dec::parse("4").unwrap()),
            (Dec::parse("0.5").unwrap(), false)
        );
        assert_eq!(c.line(), "12.50 USD per 100 (2026-11-01, Quote Q-2291)");
        let bare = Cost::from_json(&json!({"amount": "0"}), "/cost").unwrap();
        assert_eq!(bare.to_json(), json!({"amount": "0"}));
        assert_eq!(bare.line(), "0");
        let third = Cost::from_json(&json!({"amount": "1", "per": "3"}), "/cost").unwrap();
        assert_eq!(third.unit(), (Dec::parse("0.333333333333").unwrap(), true));
    }

    #[test]
    fn bad_costs_say_where() {
        for (v, at) in [
            (json!({}), "/cost/amount"),
            (json!({"amount": 12.5}), "/cost/amount"),
            (json!({"amount": "-1"}), "/cost/amount"),
            (json!({"amount": "1e3"}), "/cost/amount"),
            (json!({"amount": "1", "currency": "usd"}), "/cost/currency"),
            (json!({"amount": "1", "currency": "EURO"}), "/cost/currency"),
            (json!({"amount": "1", "per": "0"}), "/cost/per"),
            (json!({"amount": "1", "per": "1,000"}), "/cost/per"),
            (json!({"amount": "1", "as_of": "2026-13-01"}), "/cost/as_of"),
            (json!({"amount": "1", "source": ""}), "/cost/source"),
            (
                json!({"amount": "1", "price_break": "10"}),
                "/cost/price_break",
            ),
        ] {
            let e = Cost::from_json(&v, "/cost").unwrap_err();
            assert_eq!(e.details["pointer"], at, "{v}");
        }
    }

    #[test]
    fn a_cost_without_a_currency_is_judged_against_the_catalogue() {
        use crate::catalogue::{MANIFEST, Manifest};
        let mut f = crate::testing::catalogue("cost", 3);
        let cat = crate::load::Catalogue::load(&f).unwrap();
        let (id, item) = cat.items.iter().next().unwrap();
        let mut item = crate::item::Item::clone(item);
        item.cost = Some(Box::new(Cost::new("2")));
        f.insert(crate::ids::item_path(id), item.to_text().into_bytes());
        let cat = crate::load::Catalogue::load(&f).unwrap();
        let e = judge_item(&cat, id).unwrap();
        assert_eq!(
            (e.code, e.details["pointer"].clone()),
            (Code::CostCurrencyMissing, json!("/cost"))
        );
        let faults = crate::judge::all(&f, &cat, &Default::default());
        assert!(
            faults
                .iter()
                .any(|x| x.is_error() && x.error.code == Code::CostCurrencyMissing)
        );
        let mut m = Manifest::read(&f[MANIFEST]).unwrap();
        m.cost.currency = Some("EUR".into());
        f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
        let cat = crate::load::Catalogue::load(&f).unwrap();
        assert!(judge_item(&cat, id).is_none());
    }
}
