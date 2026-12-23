//! Schemas for the types ryueda's requests borrow from `ryusch` and
//! `ryueda-parts`, which keep schemars out of their dependencies (their
//! `deps` tests). A field of one of those types names its stand-in here
//! with `#[schemars(with = "…")]`; the tests below hold each stand-in to
//! what the type itself reads and writes.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use std::borrow::Cow;

/// [`ryueda_parts::category::Category`]: one of its names.
pub struct Category;

impl JsonSchema for Category {
    fn schema_name() -> Cow<'static, str> {
        "Category".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "enum": ryueda_parts::category::Category::names(),
        })
    }
}

/// [`ryusch::style::Theme`]: light or dark.
pub struct Theme;

/// Every theme, in the order the schema names them.
const THEMES: [ryusch::style::Theme; 2] = [ryusch::style::Theme::Light, ryusch::style::Theme::Dark];

/// Fails to build when ryusch adds a theme, so [`THEMES`] can't fall
/// short of it.
#[allow(dead_code)]
fn every_theme_is_listed(t: ryusch::style::Theme) {
    match t {
        ryusch::style::Theme::Light | ryusch::style::Theme::Dark => {}
    }
}

impl JsonSchema for Theme {
    fn schema_name() -> Cow<'static, str> {
        "Theme".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let names: Vec<_> = THEMES
            .iter()
            .map(|t| serde_json::to_value(t).expect("a theme serializes"))
            .collect();
        json_schema!({ "type": "string", "enum": names })
    }
}

/// [`ryueda_parts::record::Offer`]: a supplier and its SKU.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct Offer {
    pub supplier: String,
    pub sku: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema<T: JsonSchema>() -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(T)).unwrap()
    }

    #[test]
    fn every_category_is_in_its_schema_and_nothing_else() {
        let s = schema::<Category>();
        let names: Vec<_> = ryueda_parts::category::ALL
            .iter()
            .map(|c| serde_json::to_value(c).unwrap())
            .collect();
        assert_eq!(s["enum"], json!(names));
        for n in &names {
            serde_json::from_value::<ryueda_parts::category::Category>(n.clone()).unwrap();
        }
    }

    #[test]
    fn every_theme_is_in_its_schema() {
        let s = schema::<Theme>();
        assert_eq!(s["enum"], json!(["light", "dark"]));
        for t in ["light", "dark"] {
            serde_json::from_value::<ryusch::style::Theme>(json!(t)).unwrap();
        }
        assert!(serde_json::from_value::<ryusch::style::Theme>(json!("dim")).is_err());
    }

    #[test]
    fn an_offers_schema_is_what_an_offer_writes() {
        let o = ryueda_parts::record::Offer {
            supplier: "lcsc".into(),
            sku: "C25804".into(),
        };
        let v = serde_json::to_value(&o).unwrap();
        let s = schema::<Offer>();
        let mut props: Vec<_> = s["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        props.sort();
        keys.sort();
        assert_eq!(props, keys);
        assert_eq!(s["additionalProperties"], json!(false));
    }
}
