//! JLCMC (jlcmc.com), the one catalogue connector so far (ryucad 46.E,
//! design 1404, question 1967): the only code that names it. It reads:
//! - the site's sitemaps, for its series;
//! - each series page's server-rendered state (`window.__NUXT__`), for
//!   its model numbers, parameters and prices;
//! - the page's own paging request, for the rest.
//!
//! It records each series' catalogue PDF and never parses it. A page that
//! doesn't read as expected is `components_source_refused`, never a guess.

use super::cache::{Break, Index, Listed, Model, Series};
use super::sync::Pace;
use crate::error::{Code, Error, Result};
#[cfg(test)]
use ryueda_parts::fetch::Method;
use ryueda_parts::fetch::{Fetch, Request, unreachable};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The site.
pub const SITE: &str = "https://jlcmc.com";
/// Its prices' currency: jlcmc.com sells in US dollars.
pub const CURRENCY: &str = "USD";
/// The request its pages make for a series' further pages.
pub const PAGES: &str = "/api/overseasFaPlatform/product/serial/attr/option/list";
/// Models a page lists.
pub const PAGE_SIZE: u64 = 100;

/// The columns of JLCMC's own BOM upload template, in its order: the
/// "BOM Template" its quote page (`https://jlcmc.com/quote`) links,
/// `https://jlcmc.com/JLCMC_BOM_Template.xlsx`, read by hand once on
/// 2026-12-23 (SHA-256 `cf7202691e98a877114eabfa6418c43e77f9354bde4af9019ca9d61f1a6ed10b`;
/// design 1500, question 2387). Its asterisks mark the required columns.
/// Nothing fetches it.
pub const BOM_COLUMNS: [&str; 5] = [
    "*Customer Part #",
    "JLCMC Part #",
    "*Product Description",
    "*Quantity",
    "Remark",
];

/// The workbook's sheet for JLCMC's BOM upload (ryucad 50.D): one line per
/// JLCMC part number among the flat `rows`, in the order first met, in
/// [`BOM_COLUMNS`]: the parts' numbers (else their IDs, several joined by
/// `;`), the MPN, the first part's name (else its description, else the
/// MPN), the total, no remark. `None` when no line is JLCMC's. A line not
/// counted in `each` has no count to order, so it is left out and named
/// in the second list, as a warning.
pub fn bom_sheet(rows: &[ryupdm::bom::Flat]) -> (Option<ryupdm::bom::xlsx::Sheet>, Vec<Value>) {
    use ryupdm::bom::{self, xlsx};
    struct Line {
        mpn: String,
        parts: Vec<String>,
        description: String,
        total: u64,
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut skipped = Vec::new();
    for f in rows {
        let Some((supplier, mpn)) = bom::sourced(&f.row) else {
            continue;
        };
        if supplier != CONNECTOR.supplier {
            continue;
        }
        if f.row.uom() != "each" {
            skipped.push(serde_json::json!({
                "part": f.row.part.to_string(),
                "mpn": mpn,
                "why": "not counted in each",
            }));
            continue;
        }
        let number = match bom::text_of(&f.row, "number") {
            n if n.is_empty() => f.row.part.to_string(),
            n => n,
        };
        match lines.iter_mut().find(|l| l.mpn == mpn) {
            Some(l) => {
                if !l.parts.contains(&number) {
                    l.parts.push(number);
                }
                l.total += f.total;
            }
            None => {
                let description = [
                    bom::text_of(&f.row, "name"),
                    bom::text_of(&f.row, "description"),
                ]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or_else(|| mpn.clone());
                lines.push(Line {
                    mpn,
                    parts: vec![number],
                    description,
                    total: f.total,
                });
            }
        }
    }
    if lines.is_empty() {
        return (None, skipped);
    }
    let sheet = xlsx::Sheet {
        name: "JLCMC".into(),
        header: BOM_COLUMNS.iter().map(|c| (*c).to_owned()).collect(),
        lines: lines
            .into_iter()
            .map(|l| xlsx::Line {
                outline: 0,
                bold: false,
                cells: vec![
                    xlsx::Cell::typed(&l.parts.join(";"), false),
                    xlsx::Cell::typed(&l.mpn, false),
                    xlsx::Cell::typed(&l.description, false),
                    xlsx::Cell::Number(l.total.to_string()),
                    xlsx::Cell::Empty,
                ],
            })
            .collect(),
        price_columns: vec![],
    };
    (Some(sheet), skipped)
}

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
/// is the site's own digits, less any trailing zero (`1.50` is `1.5`): the
/// page's prices are numbers, not text, and serde_json reads a number as
/// an f64 before this sees it. Keeping the literal text would need its
/// `arbitrary_precision`, which would change every number the workspace
/// reads; the digits are the same either way, and deterministic.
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
/// The most pages a series may have: EDLA, the largest seen, has 16.
pub const MAX_PAGES: u64 = 200;

/// A fetch's failure as the catalogue's: the URL and status kept, with
/// what to do. A cancel stays a cancel.
fn reach(e: Error) -> Error {
    if e.code != Code::PartsSourceUnreachable {
        return e;
    }
    let mut out = Error::new(
        Code::ComponentsSourceUnreachable,
        format!(
            "JLCMC didn't answer ({}): the cache is as it was; try again later",
            e.message
        ),
    )
    .with("source", "jlcmc")
    .with("url", e.details["url"].clone());
    if let Some(s) = e.details.get("status") {
        out = out.with("status", s.clone());
    }
    out
}

fn get(fetch: &dyn Fetch, url: &str, pace: &Pace) -> Result<String> {
    pace.wait()?;
    let body = fetch.get(url, &pace.call()).map_err(reach)?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// Every series the site lists: its sitemap index, then each products
/// sitemap it names, read at `base`.
pub fn index(fetch: &dyn Fetch, base: &str, pace: &Pace) -> Result<Index> {
    let top = format!("{base}/sitemap-index.xml");
    let mut series = BTreeMap::new();
    for loc in locs(&get(fetch, &top, pace)?) {
        let Some(path) = path_of(&loc).filter(|p| p.starts_with("/products/")) else {
            continue;
        };
        for l in locs(&get(fetch, &format!("{base}{path}"), pace)?) {
            if let Some((code, listed)) = listed(&l) {
                series.insert(code, listed);
            }
        }
    }
    if series.is_empty() {
        return Err(refused(
            "index",
            &top,
            "shape",
            "its sitemaps list no series",
        ));
    }
    Ok(Index {
        source: CONNECTOR.name.into(),
        fetched_at: pace.now,
        series,
    })
}

/// Series `code` read from `base`: its page, then each further page by
/// the page's own request.
pub fn series(
    fetch: &dyn Fetch,
    base: &str,
    pace: &Pace,
    code: &str,
    l: &Listed,
) -> Result<Series> {
    let html = get(
        fetch,
        &format!("{base}{}", path_of(&l.url).unwrap_or("/")),
        pace,
    )?;
    let p = page(&html, code, &l.url)?;
    if p.pages > MAX_PAGES {
        return Err(refused(
            code,
            &l.url,
            "shape",
            &format!("{} pages", p.pages),
        ));
    }
    let mut models = p.models;
    let more = format!("{base}{PAGES}");
    for n in 2..=p.pages {
        pace.wait()?;
        let req =
            Request::post(&more, page_request(code, n)).header("Content-Type", "application/json");
        let r = fetch.send(&req, &pace.call()).map_err(reach)?;
        if !r.ok() {
            return Err(reach(
                unreachable(&more, &format!("answered {}", r.status)).with("status", r.status),
            ));
        }
        models.extend(page_answer(&r.body, code, &l.url)?);
    }
    // A model the site lists twice (pages shifting under the sync) once.
    let mut seen = std::collections::BTreeSet::new();
    models.retain(|m| seen.insert(m.mpn.clone()));
    Ok(Series {
        source: CONNECTOR.name.into(),
        series: code.into(),
        title: p.title,
        category: if p.category.is_empty() {
            l.category.clone()
        } else {
            p.category
        },
        url: l.url.clone(),
        datasheet: datasheet(code),
        currency: CURRENCY.into(),
        fetched_at: pace.now,
        attributes: p.attributes,
        models,
    })
}

/// JLCMC as a catalogue source.
pub const CONNECTOR: super::Connector = super::Connector {
    name: "jlcmc",
    supplier: "JLCMC",
    site: SITE,
    decoded: &[
        "EDLA", "EDLG", "EDLJ", "TPAA", "EMJM", "HGYG", "EMLA", "EPDA",
    ],
    decode,
    datasheet,
    index,
    series,
};

/// The decoded series and their families: ryucad's generators for each,
/// with dimensions from components.json (question 1966).
pub const SERIES: [(&str, &str); 8] = [
    ("EDLA", "socket_head_screw"),
    ("EDLG", "button_head_screw"),
    ("EDLJ", "countersunk_screw"),
    ("TPAA", "slot_t_nut"),
    ("EMJM", "press_in_nut"),
    ("HGYG", "rubber_mount"),
    ("EMLA", "hex_nut"),
    ("EPDA", "washer"),
];

/// A decimal as JLCMC writes its numbers: digits, with at most one point
/// between digits, and no leading zero before more digits.
fn decimal(t: &str) -> Option<&str> {
    let (w, f) = t.split_once('.').unwrap_or((t, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(w) && digits(f) && !(w.len() > 1 && w.starts_with('0'))).then_some(t)
}

/// `M3` is `3`.
fn metric(t: &str) -> Option<&str> {
    decimal(t.strip_prefix('M')?)
}

fn mm(t: &str) -> Value {
    Value::String(format!("{t} mm"))
}

/// A JLCMC part number of a decoded series, read:
/// - `EDLA-S1-M3-L8`, a screw series: product code, thread, `L` length;
/// - `TPAA-N-6-M3`: product code, groove width, thread;
/// - `EMJM-S1W-M2.5-0.8`: product code, thread, plate thickness;
/// - `HGYG-Z-2015-M6-L18`: product code, diameter and height as two
///   digits each, thread, `L` stud length;
/// - `EMLA-S1W-B1L1-M3`: material, type (its height), thread;
/// - `EPDA-S1W-J-3`: material, type (its width), the screw size it fits.
pub fn decode(mpn: &str) -> Option<super::Decoded> {
    let p: Vec<&str> = mpn.split('-').collect();
    let (series, family) = SERIES.iter().copied().find(|(s, _)| p.first() == Some(s))?;
    let code_ok = |c: &str| {
        !c.is_empty()
            && c.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    };
    let mut dimensions = Map::new();
    // The thread is the size's own slot's, never another M-token's (a
    // product code may be one).
    let (size, ends, d) = match (series, &p[1..]) {
        ("EDLA" | "EDLG" | "EDLJ", [code, m, l]) if code_ok(code) => {
            let d = metric(m)?;
            dimensions.insert("length".into(), mm(decimal(l.strip_prefix('L')?)?));
            (format!("M{d}"), None, d)
        }
        ("TPAA", [code, groove, m]) if code_ok(code) => {
            let d = metric(m)?;
            decimal(groove)?;
            (format!("{code}-{groove}-M{d}"), None, d)
        }
        ("EMJM", [code, m, plate]) if code_ok(code) => {
            let d = metric(m)?;
            decimal(plate)?;
            (format!("M{d}-{plate}"), None, d)
        }
        ("HGYG", [code, spec, m, l]) if code_ok(code) => {
            if spec.len() != 4 || !spec.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let (dia, h) = spec.split_at(2);
            let n = |t: &str| t.trim_start_matches('0').to_owned();
            if n(dia).is_empty() || n(h).is_empty() {
                return None;
            }
            dimensions.insert("diameter".into(), mm(&n(dia)));
            dimensions.insert("height".into(), mm(&n(h)));
            dimensions.insert("stud_length".into(), mm(decimal(l.strip_prefix('L')?)?));
            let d = metric(m)?;
            (format!("{spec}-M{d}"), Some(["stud", "bore"]), d)
        }
        ("EMLA", [material, kind, m]) if code_ok(material) && code_ok(kind) => {
            let d = metric(m)?;
            (format!("{kind}-M{d}"), None, d)
        }
        ("EPDA", [material, kind, n]) if code_ok(material) && code_ok(kind) => {
            let d = decimal(n)?;
            (format!("{kind}-M{d}"), None, d)
        }
        _ => return None,
    };
    let thread = Some(format!("iso_metric:M{d}"));
    Some(super::Decoded {
        series: series.to_owned(),
        size,
        family,
        dimensions,
        thread,
        ends,
    })
}

/// The committed fixture pages, as the site serves them: method, path
/// and body (tests only).
#[cfg(test)]
pub(crate) fn fixture_site() -> Vec<(Method, String, Vec<u8>)> {
    let products = include_str!("../../tests/data/jlcmc/products-sitemap1.xml");
    let at = |code: &str| {
        let l = locs(products)
            .iter()
            .filter_map(|l| listed(l))
            .find(|(c, _)| c == code)
            .expect("in the fixture sitemap")
            .1;
        path_of(&l.url).unwrap().to_owned()
    };
    let b = |s: &str| s.as_bytes().to_vec();
    vec![
        (
            Method::Get,
            "/sitemap-index.xml".into(),
            b(include_str!("../../tests/data/jlcmc/sitemap-index.xml")),
        ),
        (Method::Get, "/products/sitemap1.xml".into(), b(products)),
        (
            Method::Get,
            at("EDLA"),
            b(include_str!("../../tests/data/jlcmc/edla.html")),
        ),
        (
            Method::Get,
            at("EMLA"),
            b(include_str!("../../tests/data/jlcmc/emla.html")),
        ),
        (
            Method::Get,
            at("EPDA"),
            b(include_str!("../../tests/data/jlcmc/epda.html")),
        ),
        (
            Method::Get,
            at("HGYG"),
            b(include_str!("../../tests/data/jlcmc/hgyg.html")),
        ),
        (
            Method::Get,
            at("TPAA"),
            b(include_str!("../../tests/data/jlcmc/tpaa.html")),
        ),
        (
            Method::Post,
            PAGES.into(),
            b(include_str!("../../tests/data/jlcmc/edla-page2.json")),
        ),
    ]
}

/// [`fixture_site`] as a [`Fake`] at `base`.
#[cfg(test)]
pub(crate) fn fixture_fake(base: &str) -> ryueda_parts::fetch::Fake {
    let mut f = ryueda_parts::fetch::Fake::default();
    for (m, path, body) in fixture_site() {
        match m {
            Method::Get => f.put(&format!("{base}{path}"), body),
            Method::Post => f.answer(
                Method::Post,
                &format!("{base}{path}"),
                ryueda_parts::fetch::Response::new(200, body),
            ),
        }
    }
    f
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
        assert_eq!(codes, ["DSBA", "EDLA", "EMLA", "EPDA", "HGYG", "TPAA"]);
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

    #[test]
    fn the_nut_and_washer_pages_read_and_every_model_decodes() {
        for (html, code, n) in [
            (include_str!("../../tests/data/jlcmc/emla.html"), "EMLA", 2),
            (include_str!("../../tests/data/jlcmc/epda.html"), "EPDA", 2),
        ] {
            let p = page(html, code, "https://jlcmc.com/product/s/E04/x/y").unwrap();
            assert_eq!(p.models.len(), n, "{code}");
            for m in &p.models {
                assert!(decode(&m.mpn).is_some(), "{}", m.mpn);
            }
        }
    }

    #[test]
    fn every_decoded_series_reads_its_part_numbers() {
        let d = decode("EDLA-S1-M3-L8").unwrap();
        assert_eq!(
            (d.series.as_str(), d.size.as_str(), d.family),
            ("EDLA", "M3", "socket_head_screw")
        );
        assert_eq!(d.dimensions["length"], "8 mm");
        assert_eq!(d.thread.as_deref(), Some("iso_metric:M3"));
        assert_eq!(d.ends, None);
        let d = decode("EDLJ-S1-M2.5-L5").unwrap();
        assert_eq!((d.size.as_str(), d.family), ("M2.5", "countersunk_screw"));
        assert_eq!(d.dimensions["length"], "5 mm");
        assert_eq!(decode("EDLG-S1-M6-L8").unwrap().family, "button_head_screw");
        let d = decode("TPAA-N-6-M3").unwrap();
        assert_eq!((d.size.as_str(), d.family), ("N-6-M3", "slot_t_nut"));
        assert!(d.dimensions.is_empty());
        let d = decode("EMJM-S1W-M2.5-0.8").unwrap();
        assert_eq!((d.size.as_str(), d.family), ("M2.5-0.8", "press_in_nut"));
        let d = decode("HGYG-Z-2015-M6-L18").unwrap();
        assert_eq!((d.size.as_str(), d.family), ("2015-M6", "rubber_mount"));
        assert_eq!(d.dimensions["diameter"], "20 mm");
        assert_eq!(d.dimensions["height"], "15 mm");
        assert_eq!(d.dimensions["stud_length"], "18 mm");
        assert_eq!(d.ends, Some(["stud", "bore"]));
        assert_eq!(d.thread.as_deref(), Some("iso_metric:M6"));
        // A product code shaped like a thread is no thread: the size's
        // slot gives it.
        let d = decode("EDLA-M1-M3-L8").unwrap();
        assert_eq!(
            (d.size.as_str(), d.thread.as_deref()),
            ("M3", Some("iso_metric:M3"))
        );
        let n = decode("EMLA-S1W-B1L1-M3").unwrap();
        assert_eq!(
            (n.series.as_str(), n.size.as_str(), n.family),
            ("EMLA", "B1L1-M3", "hex_nut")
        );
        assert_eq!(n.thread.as_deref(), Some("iso_metric:M3"));
        assert!(n.dimensions.is_empty(), "a nut's number gives no dimension");
        assert_eq!(decode("EMLA-310S-BL1-M2.5").unwrap().size, "BL1-M2.5");
        let w = decode("EPDA-S1W-J-3").unwrap();
        assert_eq!(
            (w.series.as_str(), w.size.as_str(), w.family),
            ("EPDA", "J-M3", "washer")
        );
        assert_eq!(w.thread.as_deref(), Some("iso_metric:M3"));
        assert_eq!(decode("EPDA-JD-K-2.5").unwrap().size, "K-M2.5");
        for not in [
            "EMLA-S1W-M3",
            "EMLA-S1W-B1L1-3",
            "EPDA-S1W-J-M3",
            "EPDA-s1w-J-3",
            "EPDA-S1W-J-03",
        ] {
            assert!(decode(not).is_none(), "{not}");
        }
        // What doesn't read is no decode: never a guess.
        for not in [
            "EDLA-S1-M3",
            "EDLA-S1-3-L8",
            "EDLA-s1-M3-L8",
            "EDLA-S1-M3-L8-X",
            "EDLA-S1-M03-L8",
            "EDLA-S1-M3.-L8",
            "HGYG-Z-201-M6-L18",
            "HGYG-Z-0015-M6-L18",
            "TPAA-N-x-M3",
            "DSBA-12",
            "EDLAX-S1-M3-L8",
            "",
        ] {
            assert!(decode(not).is_none(), "{not}");
        }
        // Every model of the committed pages decodes, and to its own params.
        for (html, series) in [(EDLA, "EDLA"), (HGYG, "HGYG"), (TPAA, "TPAA")] {
            for m in page(html, series, "u").unwrap().models {
                let d = decode(&m.mpn).unwrap_or_else(|| panic!("{}", m.mpn));
                assert_eq!(d.series, series);
                if let Some(l) = m.params.get("Length(L)").or(m.params.get("Length")) {
                    let k = if series == "HGYG" {
                        "stud_length"
                    } else {
                        "length"
                    };
                    assert_eq!(d.dimensions[k], format!("{l} mm"), "{}", m.mpn);
                }
            }
        }
    }
}
