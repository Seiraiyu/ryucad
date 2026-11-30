//! Costs (design 1028's Cost and Cost in BOMs): `cost set` and `cost
//! clear` here; each line's unit and extended cost, each BOM's exact sum
//! per currency, and rolled sums below (Task 11).

use crate::cost::Cost;
use crate::error::{Code, Error, Result};
use crate::ids::item_path;
use crate::items::current;
use crate::session::Session;
use crate::write::{Writes, commit};
use serde_json::{Value, json};

/// A cost as `cost set` asks for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetCost {
    pub amount: String,
    pub currency: Option<String>,
    pub per: Option<String>,
    pub as_of: Option<String>,
    pub source: Option<String>,
}

impl SetCost {
    /// The cost, its faults `invalid_param` at the field's pointer
    /// (`/amount`, `/per`), read by the file's own rules.
    fn cost(&self) -> Result<Cost> {
        let mut v = json!({"amount": self.amount});
        for (k, x) in [
            ("currency", &self.currency),
            ("per", &self.per),
            ("as_of", &self.as_of),
            ("source", &self.source),
        ] {
            if let Some(x) = x {
                v[k] = json!(x);
            }
        }
        Cost::from_json(&v, "").map_err(|e| {
            let at = e.details["pointer"].as_str().unwrap_or("").to_owned();
            Error::new(Code::InvalidParam, e.message).with("pointer", at)
        })
    }
}

/// An item as the cost commands answer: its file's fields and its
/// `unit_cost`.
fn shown(session: &Session, id: &crate::id::Id) -> Value {
    let mut v = crate::items::shown(session, id)["item"].take();
    let cat = session.catalogue();
    if let Some(u) = cat.items[id]
        .cost
        .as_ref()
        .and_then(|c| crate::cost::unit_json(c, cat))
    {
        v["unit_cost"] = u;
    }
    v
}

/// Sets (`Some`) or clears (`None`) each item's cost: one change, every
/// item or none.
fn put(
    session: &mut Session,
    items: &[String],
    cost: Option<Cost>,
    expected: Option<&str>,
    what: &str,
) -> Result<Value> {
    if items.is_empty() {
        return Err(Error::new(Code::Usage, "name at least one item"));
    }
    let mut ids = Vec::new();
    let mut writes = Vec::new();
    for s in items {
        let (id, mut it) = current(session, s, if items.len() == 1 { expected } else { None })?;
        it.cost = cost.clone();
        writes.push((item_path(&id), Some(crate::items::text_of(&id, &it)?)));
        ids.push(id);
    }
    if items.len() > 1 {
        crate::items::check_expected("the catalogue", &session.revision(), expected)?;
    }
    commit(
        session,
        &format!("{what} {} item(s)", ids.len()),
        Writes(writes),
    )?;
    let shown: Vec<Value> = ids.iter().map(|id| shown(session, id)).collect();
    Ok(json!({"schema": crate::OUTPUT_SCHEMA, "items": shown}))
}

/// `cost.set`: the cost from `ask` on each item, replacing what was
/// recorded. Without a currency of its own or the catalogue's it is
/// refused (`cost_currency_missing`).
pub fn set(
    session: &mut Session,
    items: &[String],
    ask: &SetCost,
    expected: Option<&str>,
) -> Result<Value> {
    let cost = ask.cost()?;
    if cost.currency.is_none() && session.catalogue().manifest.cost.currency.is_none() {
        return Err(Error::new(
            Code::CostCurrencyMissing,
            "ryuplm.json names no currency: give --currency, or `ryuplm settings edit --currency …`",
        )
        .with("pointer", "/cost"));
    }
    put(session, items, Some(cost), expected, "recording a cost on")
}

/// `cost.clear`: each item's cost removed.
pub fn clear(session: &mut Session, items: &[String], expected: Option<&str>) -> Result<Value> {
    put(session, items, None, expected, "clearing the cost of")
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::error::Code;
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue, create};
    use serde_json::json;

    pub(crate) fn set(
        items: &[&str],
        amount: &str,
        currency: Option<&str>,
        per: Option<&str>,
    ) -> Request {
        Request::CostSet {
            items: items.iter().map(|s| (*s).to_owned()).collect(),
            amount: amount.into(),
            currency: currency.map(str::to_owned),
            per: per.map(str::to_owned),
            as_of: None,
            source: None,
            expected_revision: None,
        }
    }

    #[test]
    fn costs_are_set_on_several_items_and_cleared() {
        let (_d, root) = catalogue();
        create(&root, "A-1");
        create(&root, "A-2");
        let e = ask(&root, set(&["A-1"], "1", None, None)).unwrap_err();
        assert_eq!(e.code, Code::CostCurrencyMissing, "no currency anywhere");
        let e = ask(&root, set(&["A-1"], "1.2.3", Some("USD"), None)).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].clone()),
            (Code::InvalidParam, json!("/amount"))
        );
        let v = ask(
            &root,
            Request::CostSet {
                items: vec!["A-1".into(), "A-2".into()],
                amount: "12.50".into(),
                currency: Some("USD".into()),
                per: Some("100".into()),
                as_of: Some("2026-11-01".into()),
                source: Some("Quote Q-2291".into()),
                expected_revision: None,
            },
        )
        .unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), 2);
        assert_eq!(v["items"][0]["cost"], crate::cost::tests::quoted());
        assert_eq!(
            v["items"][0]["unit_cost"],
            json!({"amount": "0.125", "currency": "USD"})
        );
        let shown = ask(&root, Request::ItemShow { item: "A-1".into() }).unwrap();
        assert_eq!(shown["item"]["cost"]["amount"], "12.50");
        ask(
            &root,
            Request::CostClear {
                items: vec!["A-1".into()],
                expected_revision: None,
            },
        )
        .unwrap();
        let shown = ask(&root, Request::ItemShow { item: "A-1".into() }).unwrap();
        assert_eq!(shown["item"].get("cost"), None);
        let file = std::fs::read_to_string(root.join(crate::ids::item_path(
            &crate::id::Id::parse(shown["item"]["id"].as_str().unwrap(), "item").unwrap(),
        )))
        .unwrap();
        assert!(
            file.contains("\"format\": 1") || file.contains("\"format\":1"),
            "back to format 1: {file}"
        );
    }
}
