//! JLCMC (jlcmc.com), the one catalogue connector so far (ryucad 46.E,
//! design 1404, question 1967): the only code that names it. It reads:
//! - the site's sitemaps, for its series;
//! - each series page's server-rendered state (`window.__NUXT__`), for
//!   its model numbers, parameters and prices;
//! - the page's own paging request, for the rest.
//!
//! It records each series' catalogue PDF and never parses it. A page that
//! doesn't read as expected is `components_source_refused`, never a guess.

use super::cache::{Break, Listed, Model};
use crate::error::{Code, Error, Result};
use serde_json::Value;
use std::collections::BTreeMap;

/// The site.
pub const SITE: &str = "https://jlcmc.com";
/// Its prices' currency: jlcmc.com sells in US dollars.
pub const CURRENCY: &str = "USD";
/// The request its pages make for a series' further pages.
pub const PAGES: &str = "/api/overseasFaPlatform/product/serial/attr/option/list";
/// Models a page lists.
pub const PAGE_SIZE: u64 = 100;

/// A series page as read: what the series says of itself, its first
/// page of models, and how many pages there are.
#[derive(Debug)]
pub struct Page {
    pub title: String,
    pub category: String,
    pub attributes: BTreeMap<String, String>,
    pub models: Vec<Model>,
    pub pages: u64,
}

/// `components_source_refused` for series `series` at `url`.
pub fn refused(series: &str, url: &str, reason: &str, why: &str) -> Error {
    Error::new(
        Code::ComponentsSourceRefused,
        format!(
            "JLCMC's page for {series} doesn't read as ryucad expects ({why}): the site may have \
             changed; nothing was kept from it"
        ),
    )
    .with("source", "jlcmc")
    .with("series", series)
    .with("url", url)
    .with("reason", reason)
}

/// Every `<loc>` of a sitemap, in order.
pub fn locs(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<loc>") {
        rest = &rest[i + 5..];
        let Some(j) = rest.find("</loc>") else { break };
        out.push(rest[..j].trim().replace("&amp;", "&"));
        rest = &rest[j + 6..];
    }
    out
}

/// `url`'s path and query: `https://jlcmc.com/products/a.xml` is
/// `/products/a.xml`.
pub fn path_of(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    Some(&rest[rest.find('/')?..])
}

/// A series page's path, with its slug escaped as the site takes it. A
/// `/` in a slug is `%2F` (sent raw, the site answers 404), and anything
/// outside ASCII letters, digits and `-._~()+,!*'` is percent-encoded.
pub fn escaped(category: &str, code: &str, slug: &str) -> String {
    let mut s = format!("/product/s/{category}/{code}/");
    for b in slug.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~()+,!*'".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// A series from a products sitemap's `<loc>`,
/// `https://jlcmc.com/product/s/E02/EDLA/<slug>`. A code is capitals and
/// digits, and a series code may hold `-` between them (`BSGY-C7-32`).
pub fn listed(loc: &str) -> Option<(String, Listed)> {
    let p = path_of(loc)?.strip_prefix("/product/s/")?;
    let mut parts = p.splitn(3, '/');
    let (category, code, slug) = (parts.next()?, parts.next()?, parts.next()?);
    let word = |t: &str| {
        !t.is_empty()
            && t.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    };
    let code_ok = !code.is_empty() && code.split('-').all(word);
    if !word(category) || !code_ok || slug.is_empty() {
        return None;
    }
    Some((
        code.to_owned(),
        Listed {
            category: category.to_owned(),
            url: format!("{SITE}{}", escaped(category, code, slug)),
        },
    ))
}

/// A price as the page writes it, as decimal text: `.0105` is `0.0105`.
/// Rust prints an f64 as the shortest text that reads back as it, so this
/// is the site's own digits.
fn price(v: &Value) -> Option<String> {
    let n = v.as_f64().filter(|p| *p > 0.0)?;
    Some(format!("{n}"))
}

/// The models of a `skuTableVO`, and its page count.
fn table(t: &Value, series: &str, url: &str) -> Result<(Vec<Model>, u64)> {
    let shape = |why: &str| refused(series, url, "shape", why);
    let list = t["list"].as_array().ok_or_else(|| shape("no model list"))?;
    let pages = t["pages"].as_u64().ok_or_else(|| shape("no page count"))?;
    let mut models = Vec::with_capacity(list.len());
    for m in list {
        let mpn = m["productModelNumber"]
            .as_str()
            .ok_or_else(|| shape("a model with no model number"))?;
        let code = m["productCode"]
            .as_str()
            .ok_or_else(|| shape("a model with no product code"))?;
        if !mpn.starts_with(series) {
            return Err(shape(&format!("model {mpn} isn't of the series")));
        }
        let mut params = BTreeMap::new();
        for p in m["paramValueRelationVOList"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let (Some(k), Some(v)) = (p["paramNameEn"].as_str(), p["paramValueEn"].as_str()) {
                params.insert(k.to_owned(), v.to_owned());
            }
        }
        models.push(Model {
            mpn: mpn.to_owned(),
            code: code.to_owned(),
            params,
            prices: price(&m["unitPrice"])
                .map(|unit| Break { quantity: 1, unit })
                .into_iter()
                .collect(),
        });
    }
    Ok((models, pages))
}

/// Series `series`'s page (`html`, fetched from `url`), read.
pub fn page(html: &str, series: &str, url: &str) -> Result<Page> {
    let state = super::nuxt::read(html).map_err(|why| refused(series, url, "no_state", &why))?;
    if let Some(code) = state["error"]["statusCode"].as_u64() {
        return Err(refused(
            series,
            url,
            "not_found",
            &format!("the page answers {code}"),
        ));
    }
    let d = state["data"]
        .as_array()
        .and_then(|a| a.iter().find_map(|x| x.get("dataFromAsync")))
        .ok_or_else(|| refused(series, url, "shape", "no series data"))?;
    if d["serialCode"] != series {
        return Err(refused(series, url, "shape", "the page is another series'"));
    }
    let (models, pages) = table(&d["skuTableVO"], series, url)?;
    let mut attributes = BTreeMap::new();
    for a in d["displayProductAttrDTOS"].as_array().into_iter().flatten() {
        if let (Some(k), Some(v)) = (a["attributeNameEn"].as_str(), a["attrValueEn"].as_str()) {
            attributes.insert(k.to_owned(), v.to_owned());
        }
    }
    Ok(Page {
        title: d["title"].as_str().unwrap_or(series).to_owned(),
        category: d["categoryCode"].as_str().unwrap_or_default().to_owned(),
        attributes,
        models,
        pages,
    })
}

/// The body of the request for series `series`'s page `n` (2 and on).
pub fn page_request(series: &str, n: u64) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "serialCode": series, "attrValueAccessIdMap": {}, "paramNameValueList": [],
        "pageSize": PAGE_SIZE, "pageNum": n, "modelNumber": "", "modelNumberExtend": "",
        "productCode": "",
    }))
    .expect("JSON")
}

/// The answer to a page request, read: that page's models.
pub fn page_answer(body: &[u8], series: &str, url: &str) -> Result<Vec<Model>> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| refused(series, url, "shape", &e.to_string()))?;
    if v["code"] != 200 {
        return Err(refused(
            series,
            url,
            "shape",
            &format!("the page request answers {}", v["code"]),
        ));
    }
    Ok(table(&v["data"]["skuTableVO"], series, url)?.0)
}

/// Series `series`'s catalogue PDF on the site.
pub fn datasheet(series: &str) -> String {
    format!(
        "{SITE}/api/overseasFaPlatform/product/downloadPDF?serialCode={series}&productCode=&modelNumber="
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    const EDLA: &str = include_str!("../../tests/data/jlcmc/edla.html");
    const EDLA_2: &str = include_str!("../../tests/data/jlcmc/edla-page2.json");
    const HGYG: &str = include_str!("../../tests/data/jlcmc/hgyg.html");
    const TPAA: &str = include_str!("../../tests/data/jlcmc/tpaa.html");
    const GONE: &str = include_str!("../../tests/data/jlcmc/not-found.html");
    const CHANGED: &str = include_str!("../../tests/data/jlcmc/changed.html");
    const INDEX: &str = include_str!("../../tests/data/jlcmc/sitemap-index.xml");
    const PRODUCTS: &str = include_str!("../../tests/data/jlcmc/products-sitemap1.xml");

    #[test]
    fn the_sitemaps_list_every_series_with_its_page() {
        assert_eq!(
            locs(INDEX),
            [
                "https://jlcmc.com/articles/sitemap.xml",
                "https://jlcmc.com/products/sitemap1.xml"
            ]
        );
        assert_eq!(
            path_of("https://jlcmc.com/products/sitemap1.xml"),
            Some("/products/sitemap1.xml")
        );
        let series: Vec<(String, Listed)> =
            locs(PRODUCTS).iter().filter_map(|l| listed(l)).collect();
        let codes: Vec<&str> = series.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(codes, ["DSBA", "EDLA", "HGYG", "TPAA"]);
        // A slug's `/` goes as %2F: raw, the site answers its 404 state.
        assert_eq!(
            series[1].1.url,
            "https://jlcmc.com/product/s/E02/EDLA/hex-socket-screw-full%2Fpartial-thread-standard-type-(din-912%2Fgb%2Ft-70.1)"
        );
        assert_eq!(series[1].1.category, "E02");
        // Series codes may hold dashes; brand pages and anything else aren't series.
        let (code, l) = listed("https://jlcmc.com/product/s/B05/BSGY-C7-32/gear").unwrap();
        assert_eq!((code.as_str(), l.category.as_str()), ("BSGY-C7-32", "B05"));
        for not in [
            "https://jlcmc.com/product/b/misumi",
            "https://jlcmc.com/product/s/e02/EDLA/x",
            "https://jlcmc.com/product/s/E02/EDLA/",
            "https://jlcmc.com/product/s/E02/-EDLA/x",
            "https://jlcmc.com/product/s/E02/ED LA/x",
        ] {
            assert!(listed(not).is_none(), "{not}");
        }
    }

    #[test]
    fn a_series_page_gives_its_models_parameters_attributes_and_prices() {
        let url = "https://jlcmc.com/product/s/E02/EDLA/x";
        let p = page(EDLA, "EDLA", url).unwrap();
        assert_eq!(
            p.title,
            "Hex Socket Screw - Full/Partial Thread, Standard Type (DIN 912/GB/T 70.1)"
        );
        assert_eq!((p.category.as_str(), p.pages), ("E02", 2));
        assert_eq!(p.attributes["Standard"], "Din 912-1983");
        assert_eq!(p.models.len(), 2);
        let m = &p.models[0];
        assert_eq!(
            (m.mpn.as_str(), m.code.as_str()),
            ("EDLA-S1-M3-L8", "EDLA-S1")
        );
        assert_eq!(m.params["Nominal Diameter(M)"], "3");
        assert_eq!(m.params["Length(L)"], "8");
        assert_eq!(
            m.prices,
            [Break {
                quantity: 1,
                unit: "0.0105".into()
            }]
        );
        let more = page_answer(EDLA_2.as_bytes(), "EDLA", url).unwrap();
        assert_eq!(more[0].mpn, "EDLA-S1-M4-L8");
        assert_eq!(more[0].prices[0].unit, "0.0141");
        // No price is no break, never a zero.
        assert_eq!(
            (more[1].mpn.as_str(), more[1].prices.len()),
            ("EDLA-J2-M3-L8", 0)
        );
        let h = page(HGYG, "HGYG", url).unwrap();
        assert_eq!(h.models[0].params["SPEC"], "2015");
        assert_eq!(h.models[0].prices[0].unit, "0.3122");
        let t = page(TPAA, "TPAA", url).unwrap();
        assert_eq!(t.models[1].params["Thread SPEC"], "M4");
        assert_eq!(t.models[1].prices[0].unit, "0.0069");
    }

    #[test]
    fn a_page_that_isnt_as_expected_is_refused_never_guessed() {
        let url = "https://jlcmc.com/product/s/H04/HGYG/x";
        let reason = |e: Error| {
            assert_eq!(e.code, Code::ComponentsSourceRefused);
            assert_eq!(e.details["url"], url);
            e.details["reason"].as_str().unwrap().to_owned()
        };
        assert_eq!(reason(page(GONE, "EDLA", url).unwrap_err()), "not_found");
        assert_eq!(reason(page(CHANGED, "HGYG", url).unwrap_err()), "shape");
        assert_eq!(
            reason(page("<html>no state</html>", "HGYG", url).unwrap_err()),
            "no_state"
        );
        // Another series' page is not this one's.
        assert_eq!(reason(page(HGYG, "TPAA", url).unwrap_err()), "shape");
        assert_eq!(
            reason(page_answer(b"{\"code\":500}", "EDLA", url).unwrap_err()),
            "shape"
        );
        assert_eq!(
            reason(page_answer(b"not json", "EDLA", url).unwrap_err()),
            "shape"
        );
    }

    #[test]
    fn a_further_page_is_asked_for_as_the_site_asks() {
        let v: Value = serde_json::from_slice(&page_request("EDLA", 3)).unwrap();
        assert_eq!(v["serialCode"], "EDLA");
        assert_eq!(v["pageNum"], 3);
        assert_eq!(v["pageSize"], 100);
        assert_eq!(v["attrValueAccessIdMap"], serde_json::json!({}));
        assert_eq!(
            datasheet("EDLA"),
            "https://jlcmc.com/api/overseasFaPlatform/product/downloadPDF?serialCode=EDLA&productCode=&modelNumber="
        );
    }
}
