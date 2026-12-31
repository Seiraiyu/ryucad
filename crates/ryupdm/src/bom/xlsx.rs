//! BOMs as XLSX workbooks (ryucad 50.D, design 1500 phase 7): the
//! smallest valid SpreadsheetML, written by hand over the zip release
//! packages use ([`crate::package::zip`]), so no crate is needed
//! (question 2095).
//!
//! A workbook is `[Content_Types].xml`, `_rels/.rels`, `xl/workbook.xml`,
//! `xl/_rels/workbook.xml.rels`, `xl/styles.xml` and one
//! `xl/worksheets/sheet<N>.xml` per sheet, in that order, with no
//! `docProps` (so no timestamp): the same sheets are the same bytes on
//! every platform. Text is an inline string, so there is no shared-string
//! table; a number is written as the decimal text it is given, never
//! through a float. Each sheet's header row is bold and frozen, and a
//! line's outline level folds the tree.
//!
//! [`tree`] and [`flat`] make the Indented and Flat sheets from the
//! CSV's own cells ([`super::tree_table`], [`super::flat_table`]), so the
//! workbook and the CSV never disagree. What names a supplier (ryucad's
//! JLCMC sheet) is the caller's.

use super::{Extra, Flat, Row};
use crate::package::zip;

/// One cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    /// An inline string.
    Text(String),
    /// A number, as plain decimal text (`-?[0-9]+(\.[0-9]+)?`), written
    /// as it is.
    Number(String),
    /// No cell at all.
    Empty,
}

impl Cell {
    /// `text` as a cell: empty, else a number when `numeric` and it is a
    /// plain decimal ([`is_decimal`]), else text.
    pub fn typed(text: &str, numeric: bool) -> Cell {
        if text.is_empty() {
            Cell::Empty
        } else if numeric && is_decimal(text) {
            Cell::Number(text.to_owned())
        } else {
            Cell::Text(text.to_owned())
        }
    }
}

/// Whether `s` is a plain decimal: an optional `-`, digits, and
/// optionally `.` and digits.
pub fn is_decimal(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    digits(int) && frac.is_none_or(digits)
}

/// One row below the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Its outline level: 0 for none, at most [`MAX_OUTLINE`].
    pub outline: u8,
    pub bold: bool,
    pub cells: Vec<Cell>,
}

/// One sheet: a bold, frozen header row, then its lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sheet {
    /// 1 to 31 characters, none of `[]:*?/\`.
    pub name: String,
    pub header: Vec<String>,
    pub lines: Vec<Line>,
    /// The columns (by index) shown in the price number format.
    pub price_columns: Vec<usize>,
}

/// Why a workbook can't be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A character XML 1.0 doesn't allow, in a sheet's cell (`C12`).
    Character {
        sheet: String,
        cell: String,
        ch: char,
    },
    /// More than [`MAX_TEXT`] characters in a sheet's cell (`C12`).
    CellTooLong {
        sheet: String,
        cell: String,
        length: usize,
    },
    /// A sheet name a spreadsheet doesn't take.
    SheetName(String),
    /// Past what the zip holds.
    TooLarge(String),
}

impl Refused {
    pub fn text(&self) -> String {
        match self {
            Refused::Character { sheet, cell, ch } => format!(
                "sheet {sheet:?}, cell {cell} holds U+{:04X}, which XML 1.0 doesn't allow",
                u32::from(*ch)
            ),
            Refused::CellTooLong {
                sheet,
                cell,
                length,
            } => format!(
                "sheet {sheet:?}, cell {cell} holds {length} characters, and a cell takes at most {MAX_TEXT}"
            ),
            Refused::SheetName(n) => format!("{n:?} isn't a sheet name a spreadsheet takes"),
            Refused::TooLarge(why) => format!("the workbook is too large: {why}"),
        }
    }
}

/// Excel's deepest outline level; deeper lines are clamped to it.
pub const MAX_OUTLINE: u8 = 7;

/// The most characters Excel takes in a cell, counted as it counts them:
/// in UTF-16 code units.
pub const MAX_TEXT: usize = 32_767;

/// The column names whose plain-decimal cells are numbers.
pub const NUMERIC_COLUMNS: [&str; 5] =
    ["item", "quantity", "unit_price", "price_break", "extended"];

/// The column names shown in the price number format (`price_break` is a
/// count, so a plain number).
pub const PRICE_COLUMNS: [&str; 2] = ["unit_price", "extended"];

/// The custom number format for prices: at least two places, and no digit
/// hidden up to eight.
pub const PRICE_FORMAT: &str = "0.00######";

/// The MIME type of a workbook.
pub const MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const DOC_RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// A column's letters: 0 is `A`, 25 `Z`, 26 `AA`.
pub fn column_name(mut i: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).expect("ASCII")
}

fn allowed(c: char) -> bool {
    !((c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || c == '\u{FFFE}' || c == '\u{FFFF}')
}

/// `s` escaped as XML text: `&`, `<`, `>` and `"` as entities, and a
/// carriage return as `&#13;` so a reader's line-end handling keeps it.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

fn check(sheet: &str, cell: &str, s: &str) -> Result<(), Refused> {
    if let Some(ch) = s.chars().find(|c| !allowed(*c)) {
        return Err(Refused::Character {
            sheet: sheet.to_owned(),
            cell: cell.to_owned(),
            ch,
        });
    }
    // Never fewer bytes than UTF-16 units, so most text isn't counted.
    let length = if s.len() > MAX_TEXT {
        s.encode_utf16().count()
    } else {
        0
    };
    if length > MAX_TEXT {
        return Err(Refused::CellTooLong {
            sheet: sheet.to_owned(),
            cell: cell.to_owned(),
            length,
        });
    }
    Ok(())
}

fn sheet_name_ok(n: &str) -> bool {
    let len = n.chars().count();
    (1..=31).contains(&len)
        && !n.contains(['[', ']', ':', '*', '?', '/', '\\'])
        && n.chars().all(allowed)
        && !n.starts_with('\'')
        && !n.ends_with('\'')
}

fn inline(r: &str, style: u8, text: &str, out: &mut String) {
    out.push_str("<c r=\"");
    out.push_str(r);
    out.push('"');
    if style != 0 {
        out.push_str(&format!(" s=\"{style}\""));
    }
    out.push_str(" t=\"inlineStr\"><is><t");
    let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
    if text.starts_with(ws) || text.ends_with(ws) {
        out.push_str(" xml:space=\"preserve\"");
    }
    out.push('>');
    escape(text, out);
    out.push_str("</t></is></c>");
}

fn worksheet(s: &Sheet) -> Result<String, Refused> {
    let width = s
        .lines
        .iter()
        .map(|l| l.cells.len())
        .chain([s.header.len()])
        .max()
        .unwrap_or(0)
        .max(1);
    let rows = s.lines.len() + 1;
    let deepest = s
        .lines
        .iter()
        .map(|l| l.outline.min(MAX_OUTLINE))
        .max()
        .unwrap_or(0);
    let mut out = String::from(HEAD);
    out.push_str(&format!("<worksheet xmlns=\"{MAIN}\">"));
    out.push_str("<sheetPr><outlinePr summaryBelow=\"0\"/></sheetPr>");
    out.push_str(&format!(
        "<dimension ref=\"A1:{}{rows}\"/>",
        column_name(width - 1)
    ));
    out.push_str(
        "<sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" \
         activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews>",
    );
    out.push_str("<sheetFormatPr defaultRowHeight=\"15\"");
    if deepest > 0 {
        out.push_str(&format!(" outlineLevelRow=\"{deepest}\""));
    }
    out.push_str("/><sheetData>");
    out.push_str("<row r=\"1\">");
    for (i, h) in s.header.iter().enumerate() {
        let r = format!("{}1", column_name(i));
        check(&s.name, &r, h)?;
        inline(&r, 1, h, &mut out);
    }
    out.push_str("</row>");
    for (n, l) in s.lines.iter().enumerate() {
        let at = n + 2;
        out.push_str(&format!("<row r=\"{at}\""));
        let level = l.outline.min(MAX_OUTLINE);
        if level > 0 {
            out.push_str(&format!(" outlineLevel=\"{level}\""));
        }
        out.push('>');
        for (i, c) in l.cells.iter().enumerate() {
            let r = format!("{}{at}", column_name(i));
            let style = u8::from(l.bold) + if s.price_columns.contains(&i) { 2 } else { 0 };
            match c {
                Cell::Empty => {}
                Cell::Text(t) => {
                    check(&s.name, &r, t)?;
                    inline(&r, style, t, &mut out);
                }
                Cell::Number(v) if is_decimal(v) => {
                    out.push_str("<c r=\"");
                    out.push_str(&r);
                    out.push('"');
                    if style != 0 {
                        out.push_str(&format!(" s=\"{style}\""));
                    }
                    out.push_str("><v>");
                    out.push_str(v);
                    out.push_str("</v></c>");
                }
                // Not a plain decimal: kept as the text it is, never lost.
                Cell::Number(v) => {
                    check(&s.name, &r, v)?;
                    inline(&r, style, v, &mut out);
                }
            }
        }
        out.push_str("</row>");
    }
    out.push_str("</sheetData></worksheet>");
    Ok(out)
}

fn styles() -> String {
    format!(
        "{HEAD}<styleSheet xmlns=\"{MAIN}\">\
         <numFmts count=\"1\"><numFmt numFmtId=\"164\" formatCode=\"{PRICE_FORMAT}\"/></numFmts>\
         <fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font>\
         <font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
         <fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill>\
         <fill><patternFill patternType=\"gray125\"/></fill></fills>\
         <borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
         <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
         <cellXfs count=\"4\">\
         <xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>\
         <xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/>\
         <xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
         <xf numFmtId=\"164\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\" applyNumberFormat=\"1\"/>\
         </cellXfs>\
         <cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>\
         </styleSheet>"
    )
}

/// The workbook of `sheets`, in the order given.
pub fn write(sheets: &[Sheet]) -> Result<Vec<u8>, Refused> {
    for (i, s) in sheets.iter().enumerate() {
        if !sheet_name_ok(&s.name)
            || sheets[..i]
                .iter()
                .any(|o| o.name.eq_ignore_ascii_case(&s.name))
        {
            return Err(Refused::SheetName(s.name.clone()));
        }
    }
    let mut types = format!(
        "{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>"
    );
    let mut book = format!("{HEAD}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{DOC_RELS}\"><sheets>");
    let mut rels = format!("{HEAD}<Relationships xmlns=\"{RELS}\">");
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    for (i, s) in sheets.iter().enumerate() {
        let n = i + 1;
        types.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" \
             ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
        let mut name = String::new();
        escape(&s.name, &mut name);
        book.push_str(&format!(
            "<sheet name=\"{name}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>"
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"rId{n}\" Type=\"{DOC_RELS}/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"
        ));
        parts.push((
            format!("xl/worksheets/sheet{n}.xml"),
            worksheet(s)?.into_bytes(),
        ));
    }
    types.push_str("</Types>");
    book.push_str("</sheets></workbook>");
    rels.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"{DOC_RELS}/styles\" Target=\"styles.xml\"/></Relationships>",
        sheets.len() + 1
    ));
    let root_rels = format!(
        "{HEAD}<Relationships xmlns=\"{RELS}\">\
         <Relationship Id=\"rId1\" Type=\"{DOC_RELS}/officeDocument\" Target=\"xl/workbook.xml\"/>\
         </Relationships>"
    );
    let styles = styles();
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", book.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
    ];
    entries.extend(parts.iter().map(|(n, d)| (n.as_str(), &d[..])));
    zip::write(&entries).map_err(|e| Refused::TooLarge(e.0))
}

fn sheet_of(
    name: &str,
    header: Vec<String>,
    numeric: &[&str],
    lines: impl Iterator<Item = (u8, Vec<String>)>,
) -> Sheet {
    let is_numeric: Vec<bool> = header
        .iter()
        .map(|h| numeric.contains(&h.as_str()))
        .collect();
    let price_columns = header
        .iter()
        .enumerate()
        .filter(|(_, h)| PRICE_COLUMNS.contains(&h.as_str()))
        .map(|(i, _)| i)
        .collect();
    let lines = lines
        .map(|(outline, cells)| Line {
            outline,
            bold: false,
            cells: cells
                .iter()
                .enumerate()
                .map(|(i, t)| Cell::typed(t, is_numeric.get(i).copied().unwrap_or(false)))
                .collect(),
        })
        .collect();
    Sheet {
        name: name.to_owned(),
        header,
        lines,
        price_columns,
    }
}

/// The indented BOM under `root` as the sheet `Indented`: the CSV's
/// columns and cells, each line at its depth's outline level (clamped to
/// [`MAX_OUTLINE`]; its `level` cell keeps the whole path).
pub fn tree(root: &Row, config: &crate::config::Config, extra: Option<&Extra>) -> Sheet {
    let (head, lines) = super::tree_table(root, config, extra);
    sheet_of(
        "Indented",
        head,
        &NUMERIC_COLUMNS,
        lines
            .into_iter()
            .map(|(d, c)| (u8::try_from(d).unwrap_or(MAX_OUTLINE).min(MAX_OUTLINE), c)),
    )
}

/// The flat BOM as the sheet `Flat`: the CSV's columns and cells. A
/// flat row's `item` may list several numbers (`3;7`), so it stays text.
pub fn flat(rows: &[Flat], config: &crate::config::Config, extra: Option<&Extra>) -> Sheet {
    let (head, lines) = super::flat_table(rows, config, extra);
    let numeric: Vec<&str> = NUMERIC_COLUMNS
        .iter()
        .copied()
        .filter(|c| *c != "item")
        .collect();
    sheet_of("Flat", head, &numeric, lines.into_iter().map(|c| (0, c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(name: &str, lines: Vec<Line>) -> Sheet {
        Sheet {
            name: name.into(),
            header: vec!["level".into(), "quantity".into(), "unit_price".into()],
            lines,
            price_columns: vec![2],
        }
    }

    fn line(outline: u8, cells: &[Cell]) -> Line {
        Line {
            outline,
            bold: false,
            cells: cells.to_vec(),
        }
    }

    fn parts(bytes: &[u8]) -> Vec<(String, String)> {
        zip::read(bytes, 1 << 24, &[])
            .unwrap()
            .into_iter()
            .map(|(n, d)| (n, String::from_utf8(d).unwrap()))
            .collect()
    }

    fn part(bytes: &[u8], name: &str) -> String {
        parts(bytes)
            .into_iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .1
    }

    fn one() -> Vec<Sheet> {
        vec![sheet(
            "Indented",
            vec![
                line(
                    1,
                    &[
                        Cell::Text("1".into()),
                        Cell::Number("2".into()),
                        Cell::Number("0.0021".into()),
                    ],
                ),
                line(2, &[Cell::Text("1.1".into()), Cell::Empty, Cell::Empty]),
            ],
        )]
    }

    #[test]
    fn a_workbook_holds_its_parts_in_order() {
        let mut two = one();
        two.push(sheet("Flat", vec![]));
        let names: Vec<String> = parts(&write(&two).unwrap())
            .into_iter()
            .map(|p| p.0)
            .collect();
        assert_eq!(
            names,
            [
                "[Content_Types].xml",
                "_rels/.rels",
                "xl/workbook.xml",
                "xl/_rels/workbook.xml.rels",
                "xl/styles.xml",
                "xl/worksheets/sheet1.xml",
                "xl/worksheets/sheet2.xml",
            ]
        );
    }

    #[test]
    fn the_same_sheets_write_the_same_bytes() {
        assert_eq!(write(&one()).unwrap(), write(&one()).unwrap());
    }

    #[test]
    fn numbers_keep_their_decimal_text() {
        let s = part(&write(&one()).unwrap(), "xl/worksheets/sheet1.xml");
        assert!(s.contains("<c r=\"C2\" s=\"2\"><v>0.0021</v></c>"), "{s}");
        assert!(s.contains("<c r=\"B2\"><v>2</v></c>"), "{s}");
        assert!(!s.contains("r=\"B3\""), "an empty cell is no cell: {s}");
        assert_eq!(Cell::typed("1.5", true), Cell::Number("1.5".into()));
        assert_eq!(Cell::typed("3;7", true), Cell::Text("3;7".into()));
        assert_eq!(Cell::typed("1e5", true), Cell::Text("1e5".into()));
        assert_eq!(Cell::typed("2", false), Cell::Text("2".into()));
        assert_eq!(Cell::typed("", true), Cell::Empty);
        for bad in ["", "-", ".5", "5.", "1.2.3", "+1", " 1"] {
            assert!(!is_decimal(bad), "{bad:?}");
        }
    }

    #[test]
    fn text_is_escaped_and_spaces_kept() {
        let s = vec![sheet(
            "S",
            vec![line(
                0,
                &[
                    Cell::Text("a<b & \"c\">".into()),
                    Cell::Text(" lead".into()),
                    Cell::Text("x\ry".into()),
                ],
            )],
        )];
        let x = part(&write(&s).unwrap(), "xl/worksheets/sheet1.xml");
        assert!(x.contains("<t>a&lt;b &amp; &quot;c&quot;&gt;</t>"), "{x}");
        assert!(x.contains("<t xml:space=\"preserve\"> lead</t>"), "{x}");
        assert!(x.contains("<t>x&#13;y</t>"), "{x}");
    }

    #[test]
    fn forbidden_characters_are_refused_with_their_cell() {
        let s = vec![sheet(
            "S",
            vec![
                line(0, &[Cell::Text("ok".into())]),
                line(0, &[Cell::Empty, Cell::Text("a\u{1}b".into())]),
            ],
        )];
        assert_eq!(
            write(&s),
            Err(Refused::Character {
                sheet: "S".into(),
                cell: "B3".into(),
                ch: '\u{1}'
            })
        );
        assert!(write(&s).unwrap_err().text().contains("U+0001"));
        for bad in ["", "a/b", "x[1]", "0123456789012345678901234567890123"] {
            assert_eq!(
                write(&[sheet(bad, vec![])]),
                Err(Refused::SheetName(bad.into()))
            );
        }
        assert!(matches!(
            write(&[sheet("A", vec![]), sheet("a", vec![])]),
            Err(Refused::SheetName(_))
        ));
    }

    #[test]
    fn the_header_is_bold_and_frozen() {
        let x = part(&write(&one()).unwrap(), "xl/worksheets/sheet1.xml");
        assert!(x.contains("ySplit=\"1\""), "{x}");
        assert!(x.contains("state=\"frozen\""), "{x}");
        assert!(
            x.contains(
                "<row r=\"1\"><c r=\"A1\" s=\"1\" t=\"inlineStr\"><is><t>level</t></is></c>"
            ),
            "{x}"
        );
        let st = part(&write(&one()).unwrap(), "xl/styles.xml");
        assert!(st.contains("formatCode=\"0.00######\""), "{st}");
        let book = part(&write(&one()).unwrap(), "xl/workbook.xml");
        assert!(
            book.contains("<sheet name=\"Indented\" sheetId=\"1\" r:id=\"rId1\"/>"),
            "{book}"
        );
    }

    #[test]
    fn outline_levels_and_the_deepest() {
        let x = part(&write(&one()).unwrap(), "xl/worksheets/sheet1.xml");
        assert!(x.contains("<row r=\"3\" outlineLevel=\"2\">"), "{x}");
        assert!(x.contains("outlineLevelRow=\"2\""), "{x}");
        assert!(x.contains("<dimension ref=\"A1:C3\"/>"), "{x}");
        let deep = vec![sheet("D", vec![line(9, &[Cell::Text("x".into())])])];
        let x = part(&write(&deep).unwrap(), "xl/worksheets/sheet1.xml");
        assert!(x.contains("outlineLevel=\"7\""), "{x}");
        assert!(!x.contains("outlineLevel=\"9\""), "{x}");
    }

    #[test]
    fn columns_are_named_by_letters() {
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(27), "AB");
        assert_eq!(column_name(701), "ZZ");
        assert_eq!(column_name(702), "AAA");
    }

    /// RFC 4180 lines into fields (the CSV's own quoting).
    fn split_csv(text: &str) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        let (mut row, mut cell, mut quoted, mut chars) =
            (Vec::new(), String::new(), false, text.chars().peekable());
        while let Some(c) = chars.next() {
            match (quoted, c) {
                (true, '"') if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                (true, '"') => quoted = false,
                (false, '"') => quoted = true,
                (false, ',') => row.push(std::mem::take(&mut cell)),
                (false, '\n') => {
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
                (_, c) => cell.push(c),
            }
        }
        rows
    }

    fn text_of(c: &Cell) -> &str {
        match c {
            Cell::Text(t) | Cell::Number(t) => t,
            Cell::Empty => "",
        }
    }

    fn same_as_csv(sheet: &Sheet, csv: &str) {
        let rows = split_csv(csv);
        assert_eq!(rows[0], sheet.header);
        assert_eq!(rows.len() - 1, sheet.lines.len());
        for (r, l) in rows[1..].iter().zip(&sheet.lines) {
            let cells: Vec<&str> = l.cells.iter().map(text_of).collect();
            assert_eq!(r, &cells);
        }
    }

    #[test]
    fn indented_cells_are_the_csvs() {
        let f = crate::bom::tests::frame();
        let config = crate::config::Config::read(&f).unwrap();
        let root = crate::bom::tests::read(&f, "frame", None);
        let t = tree(&root, &config, None);
        assert_eq!(t.name, "Indented");
        same_as_csv(&t, &crate::bom::csv_tree(&root, &config));
        // `item` and `quantity` are numbers; a quantity in metres too.
        let q = t.header.iter().position(|h| h == "quantity").unwrap();
        let item = t.header.iter().position(|h| h == "item").unwrap();
        assert_eq!(t.lines[0].cells[item], Cell::Number("1".into()));
        assert!(matches!(t.lines[0].cells[q], Cell::Number(_)));
        assert_eq!(t.lines[0].cells[0], Cell::Text("1".into()), "level is text");
        assert_eq!(t.lines[2].outline, 2);
        assert!(t.price_columns.is_empty());
    }

    #[test]
    fn flat_cells_are_the_csvs() {
        let f = crate::bom::tests::frame();
        let config = crate::config::Config::read(&f).unwrap();
        let root = crate::bom::tests::read(&f, "frame", None);
        let rows = crate::bom::flat(&root, &config);
        let s = flat(&rows, &config, None);
        assert_eq!(s.name, "Flat");
        same_as_csv(&s, &crate::bom::csv_flat(&rows, &config));
        assert!(s.lines.iter().all(|l| l.outline == 0));
    }

    #[test]
    fn a_flat_rows_items_stay_text() {
        let f = crate::bom::tests::frame();
        let config = crate::config::Config::read(&f).unwrap();
        let root = crate::bom::tests::read(&f, "frame", None);
        let rows = crate::bom::flat(&root, &config);
        let s = flat(&rows, &config, None);
        let item = s.header.iter().position(|h| h == "item").unwrap();
        assert!(
            s.lines
                .iter()
                .all(|l| !matches!(l.cells[item], Cell::Number(_))),
            "{:?}",
            s.lines
        );
        // A row several assemblies number differently keeps `3;7` whole.
        assert_eq!(Cell::typed("3;7", false), Cell::Text("3;7".into()));
    }

    #[test]
    fn depth_past_seven_is_clamped() {
        use crate::structure::tests::{block, files, instance};
        let w = || serde_json::json!("working");
        let names: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        let mut parts: Vec<(&str, Vec<(&str, serde_json::Value)>)> = Vec::new();
        for i in 0..10 {
            let f = if i == 9 {
                vec![("b", block())]
            } else {
                vec![("c", instance(&names[i + 1], w()))]
            };
            parts.push((&names[i], f));
        }
        let parts: Vec<(&str, &[(&str, serde_json::Value)])> =
            parts.iter().map(|(n, f)| (*n, &f[..])).collect();
        let f = files(&parts);
        let config = crate::config::Config::read(&f).unwrap();
        let root = crate::bom::tests::read(&f, "p0", None);
        let t = tree(&root, &config, None);
        assert_eq!(t.lines.len(), 9);
        assert_eq!(t.lines[6].outline, 7);
        assert_eq!(t.lines[8].outline, 7);
        assert_eq!(t.lines[8].cells[0], Cell::Text("1.1.1.1.1.1.1.1.1".into()));
        let x = part(&write(&[t]).unwrap(), "xl/worksheets/sheet1.xml");
        assert!(x.contains("outlineLevelRow=\"7\""), "{x}");
    }
}
