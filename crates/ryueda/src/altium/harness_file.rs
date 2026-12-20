//! Altium's harness definition files (`.Harness`, plan 18.C, #1396): a
//! project document naming harness types' members. Observed on titan's
//! four files (jsloan256/titan at 015399f6): text, one type a line,
//! `NAME=MEMBER,MEMBER,…`, CRLF; a member in bus notation (`DB[0..7]`)
//! is a bus member, a member naming another type of the project a
//! harness member, any other a net member. No section headers were seen;
//! a line in brackets is skipped, and a line with no `=` is a warning,
//! never a refusal.

use std::collections::BTreeMap;

/// One type: its name as written and its members in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Def {
    pub name: String,
    pub members: Vec<String>,
}

/// The project's harness types, by name uppercased (Altium's names match
/// case-free); a later file's type of one name replaces an earlier's only
/// when it differs, which is noted by the caller.
pub type Defs = BTreeMap<String, Def>;

/// A file's types, and the lines it couldn't read (1-based).
pub fn read(text: &str) -> (Vec<Def>, Vec<usize>) {
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line).trim();
        if line.is_empty() || line.starts_with('[') || line.starts_with(';') {
            continue;
        }
        let Some((name, members)) = line.split_once('=') else {
            bad.push(i + 1);
            continue;
        };
        let name = name.trim();
        let members: Vec<String> = members
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
            .collect();
        if name.is_empty() || members.is_empty() {
            bad.push(i + 1);
            continue;
        }
        out.push(Def {
            name: name.to_owned(),
            members,
        });
    }
    (out, bad)
}

/// `def`'s members as ryueda's harness type members: bus notation a bus,
/// another type's name a harness member (its type's key `harness:<NAME>`
/// left to the caller to resolve), else a net.
pub fn kind_of(member: &str, defs: &Defs) -> crate::harness::MemberKind {
    use crate::harness::MemberKind;
    if defs.contains_key(&member.to_uppercase()) {
        MemberKind::Harness
    } else if crate::busname::members(member, &BTreeMap::new()).is_some() {
        MemberKind::Bus
    } else {
        MemberKind::Net
    }
}

/// A type's leaf nets' names, uppercased, as the sheets' labels name them:
/// a net member itself, a bus member's members, a nested type's leaves
/// after its member's name and a dot; nesting past `depth` stops.
pub fn leaves(name: &str, defs: &Defs, depth: usize) -> Vec<String> {
    let Some(d) = defs.get(&name.to_uppercase()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in &d.members {
        let up = m.to_uppercase();
        match kind_of(m, defs) {
            crate::harness::MemberKind::Harness if depth > 0 && up != name.to_uppercase() => {
                for l in leaves(&up, defs, depth - 1) {
                    out.push(format!("{up}.{l}"));
                }
            }
            crate::harness::MemberKind::Bus => {
                out.extend(
                    crate::busname::members(&up, &BTreeMap::new())
                        .unwrap_or_default()
                        .into_iter(),
                );
            }
            _ => out.push(up),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// titan's `Micron_DDR3_64Mx16.Harness`, its first and last lines.
    const DDR3: &str = "DDR3_CLK=CK_P,CK_N\r\nDDR3_DATAGRP=DQS_P,DQS_N,DM,DB[0..7]\r\n";

    #[test]
    fn a_harness_file_is_a_type_a_line() {
        let (defs, bad) = read(DDR3);
        assert!(bad.is_empty());
        assert_eq!(defs.len(), 2);
        assert_eq!(defs[0].name, "DDR3_CLK");
        assert_eq!(defs[0].members, ["CK_P", "CK_N"]);
        assert_eq!(defs[1].members.last().unwrap(), "DB[0..7]");
    }

    #[test]
    fn members_are_nets_buses_and_nested_types() {
        let (list, _) = read("SPI=SCK,MOSI\nIO=SPI,LED[1..2],EN\nodd line\n");
        let defs: Defs = list
            .into_iter()
            .map(|d| (d.name.to_uppercase(), d))
            .collect();
        use crate::harness::MemberKind;
        assert_eq!(kind_of("SPI", &defs), MemberKind::Harness);
        assert_eq!(kind_of("LED[1..2]", &defs), MemberKind::Bus);
        assert_eq!(kind_of("EN", &defs), MemberKind::Net);
        assert_eq!(
            leaves("io", &defs, 16),
            ["SPI.SCK", "SPI.MOSI", "LED1", "LED2", "EN"]
        );
        assert_eq!(read("odd line\n").1, [1]);
    }
}
