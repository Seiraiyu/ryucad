//! The bus notation every command and import names buses in (plan
//! 18.C): `D[0..7]` (counting either way), `{SDA SCL}`, `I2C{SDA SCL}`
//! (members `I2C.SDA`, `I2C.SCL`), and an alias's members. KiCad's
//! grammar, moved here from `kicad::hier`, which reads it with KiCad's
//! own range limit.

use std::collections::BTreeMap;

/// The most members a range may have natively.
pub const MAX: usize = 256;

/// Where a group bus's member list opens: the first `{` that isn't
/// KiCad's text formatting (`_{…}`, `^{…}`, `~{…}`), whose match ends the
/// text. `JTAG_{IN}{JTAG}` opens at its second brace; `V_{IN}` and
/// `~{CS0}` are no buses.
pub(crate) fn group_open(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    let mut fmt = 0usize;
    let mut open = None;
    for i in 0..b.len() {
        match b[i] {
            b'{' if i > 0 && matches!(b[i - 1], b'_' | b'^' | b'~') => fmt += 1,
            b'{' if fmt == 0 => {
                open = Some(i);
                break;
            }
            b'{' => fmt += 1,
            b'}' => fmt = fmt.saturating_sub(1),
            _ => {}
        }
    }
    let open = open?;
    let mut depth = 0usize;
    for (i, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return (i + 1 == b.len()).then_some(open);
                }
            }
            _ => {}
        }
    }
    None
}

/// A group bus member's name within its group: `I2C.SCL` of `I2C{SCL
/// SDA}` is `SCL`; any other member is its own.
pub(crate) fn member_local<'a>(group: &str, member: &'a str) -> &'a str {
    match group_open(group) {
        Some(open) if open > 0 => member
            .strip_prefix(&group[..open])
            .and_then(|r| r.strip_prefix('.'))
            .unwrap_or(member),
        _ => member,
    }
}

/// A bus text's members, at most [`MAX`] a range.
pub fn members(text: &str, aliases: &BTreeMap<String, Vec<String>>) -> Option<Vec<String>> {
    members_up_to(text, aliases, MAX)
}

/// The bus's own name: the text before its range's `[` or its group's
/// `{` (`D` of `D[0..7]`, `I2C` of `I2C{SDA SCL}`, `` of `{SDA SCL}`).
pub fn base(text: &str) -> &str {
    if let Some(open) = text.find('[')
        && text.ends_with(']')
    {
        return &text[..open];
    }
    group_open(text).map_or(text, |o| &text[..o])
}

/// A bus text's members, at most `max` a range: `D[0..3]` is `D0`…`D3`; `{SDA SCL}` is `SDA`,
/// `SCL`; `I2C{SDA SCL}` is `I2C.SDA`, `I2C.SCL`; an alias its members;
/// anything else none. Formatting braces (`JTAG_{IN}`, `~{CS0}`) are a
/// name's text, never a group.
pub fn members_up_to(
    text: &str,
    aliases: &BTreeMap<String, Vec<String>>,
    max: usize,
) -> Option<Vec<String>> {
    if let Some(open) = text.find('[')
        && let Some(close) = text.rfind(']')
        && close > open
    {
        let prefix = &text[..open];
        let (a, b) = text[open + 1..close].split_once("..")?;
        let (a, b): (i64, i64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        if (a - b).unsigned_abs() as usize >= max {
            return None;
        }
        let range: Vec<i64> = if a <= b {
            (a..=b).collect()
        } else {
            (b..=a).rev().collect()
        };
        return Some(range.into_iter().map(|i| format!("{prefix}{i}")).collect());
    }
    if let Some(open) = group_open(text) {
        let prefix = &text[..open];
        let mut out = Vec::new();
        for m in text[open + 1..text.len() - 1].split_whitespace() {
            let members = match aliases.get(m) {
                Some(list) => list.clone(),
                None => members_up_to(m, aliases, max).unwrap_or_else(|| vec![m.to_owned()]),
            };
            for x in members {
                out.push(if prefix.is_empty() {
                    x
                } else {
                    format!("{prefix}.{x}")
                });
            }
        }
        return Some(out);
    }
    aliases.get(text).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kicads_notation_expands() {
        let none = BTreeMap::new();
        assert_eq!(
            members_up_to("D[0..3]", &none, 1025).unwrap(),
            ["D0", "D1", "D2", "D3"]
        );
        assert_eq!(
            members_up_to("{SDA SCL}", &none, 1025).unwrap(),
            ["SDA", "SCL"]
        );
        assert_eq!(
            members_up_to("I2C{SDA SCL}", &none, 1025).unwrap(),
            ["I2C.SDA", "I2C.SCL"]
        );
        assert!(members_up_to("SDA", &none, 1025).is_none());
        // KiCad's formatting is a name's text, not a group (osm-l-bmc-som).
        assert!(members_up_to("V_{IN}", &none, 1025).is_none());
        assert!(members_up_to("~{CS0}", &none, 1025).is_none());
        let jtag: BTreeMap<String, Vec<String>> = [(
            "JTAG".to_owned(),
            vec!["TCK".to_owned(), "~{TRST}".to_owned()],
        )]
        .into();
        assert_eq!(
            members_up_to("JTAG_{IN}{JTAG}", &jtag, 1025).unwrap(),
            ["JTAG_{IN}.TCK", "JTAG_{IN}.~{TRST}"]
        );
        assert_eq!(
            members_up_to("Q{~{CS0} CLK}", &none, 1025).unwrap(),
            ["Q.~{CS0}", "Q.CLK"]
        );
    }

    #[test]
    fn natively_a_range_is_at_most_256_and_counts_down() {
        let none = BTreeMap::new();
        assert_eq!(members("D[3..0]", &none).unwrap(), ["D3", "D2", "D1", "D0"]);
        assert_eq!(members("D[0..255]", &none).unwrap().len(), 256);
        assert_eq!(
            members("D[0..256]", &none),
            None,
            "257 members is past the limit"
        );
        assert_eq!(
            members_up_to("D[0..1023]", &none, 1024).unwrap().len(),
            1024
        );
        assert_eq!(members_up_to("D[0..1024]", &none, 1024), None);
    }

    #[test]
    fn a_bus_name_without_its_members() {
        assert_eq!(base("D[0..7]"), "D");
        assert_eq!(base("I2C{SDA SCL}"), "I2C");
        assert_eq!(base("{SDA SCL}"), "");
        assert_eq!(base("SDA"), "SDA");
    }
}
