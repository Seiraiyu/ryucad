//! The agent skills built into the binary (#1643): `ryucad skill [NAME
//! [FILE]]` prints one of their files, so an agent that has only the
//! binary finds the loop, the request shapes and the traps, and can write
//! them into its own skills folder. The files live in the repository's
//! `skills/` folder, in the Agent Skills format (a `SKILL.md` with `name`
//! and `description` front matter, and the files beside it).

use crate::error::{Code, Error, Result};

/// One skill: its name (its folder) and its files, `SKILL.md` first.
pub struct Skill {
    pub name: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

/// Every skill built in; the first is `ryucad skill`'s default.
pub const SKILLS: &[Skill] = &[Skill {
    name: "ryucad-modeling",
    files: &[
        (
            "SKILL.md",
            include_str!("../../../skills/ryucad-modeling/SKILL.md"),
        ),
        (
            "reference.md",
            include_str!("../../../skills/ryucad-modeling/reference.md"),
        ),
        (
            "housing.json",
            include_str!("../../../skills/ryucad-modeling/housing.json"),
        ),
    ],
}];

/// The text of skill `name`'s `file`: the first skill and its `SKILL.md`
/// when left out. An unknown skill or file is `usage`, naming what there is.
pub fn file(name: Option<&str>, file: Option<&str>) -> Result<&'static str> {
    let skill = match name {
        None => &SKILLS[0],
        Some(n) => SKILLS.iter().find(|s| s.name == n).ok_or_else(|| {
            let names: Vec<&str> = SKILLS.iter().map(|s| s.name).collect();
            Error::new(
                Code::Usage,
                format!("no skill {n}; the skills are {}", names.join(", ")),
            )
        })?,
    };
    let want = file.unwrap_or("SKILL.md");
    skill
        .files
        .iter()
        .find(|(f, _)| *f == want)
        .map(|(_, text)| *text)
        .ok_or_else(|| {
            let files: Vec<&str> = skill.files.iter().map(|(f, _)| *f).collect();
            Error::new(
                Code::Usage,
                format!(
                    "skill {} has no file {want}; its files are {}",
                    skill.name,
                    files.join(", ")
                ),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `SKILL.md`'s front matter: `name` and `description` lines
    /// between `---` lines at the top.
    fn front_matter(text: &str) -> (String, String) {
        let rest = text.strip_prefix("---\n").expect("front matter first");
        let (head, _) = rest.split_once("\n---\n").expect("front matter closed");
        let field = |key: &str| {
            head.lines()
                .find_map(|l| l.strip_prefix(&format!("{key}: ")))
                .unwrap_or_else(|| panic!("no {key}"))
                .to_owned()
        };
        (field("name"), field("description"))
    }

    #[test]
    fn every_skill_is_in_the_agent_skills_format() {
        for skill in SKILLS {
            let (first, text) = skill.files[0];
            assert_eq!(first, "SKILL.md");
            let (name, description) = front_matter(text);
            assert_eq!(name, skill.name);
            // The format's limits: a name of lowercase words and hyphens up
            // to 64 characters, a description up to 1024.
            assert!(name.len() <= 64);
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            );
            assert!(!description.is_empty() && description.len() <= 1024);
            // Every file SKILL.md names is built in beside it.
            for (f, _) in skill.files {
                assert!(text.contains(*f) || *f == "SKILL.md", "{f} unmentioned");
            }
        }
    }

    #[test]
    fn the_defaults_are_the_first_skills_guide() {
        assert_eq!(file(None, None).unwrap(), SKILLS[0].files[0].1);
        assert_eq!(
            file(Some("ryucad-modeling"), Some("reference.md")).unwrap(),
            SKILLS[0].files[1].1
        );
        let e = file(Some("nope"), None).unwrap_err();
        assert_eq!(e.code, Code::Usage);
        assert!(e.message.contains("ryucad-modeling"), "{}", e.message);
        let e = file(None, Some("nope.md")).unwrap_err();
        assert_eq!(e.code, Code::Usage);
        assert!(e.message.contains("reference.md"), "{}", e.message);
    }

    #[test]
    fn the_worked_example_is_a_part_ensure() {
        let v: serde_json::Value = serde_json::from_str(file(None, Some("housing.json")).unwrap())
            .expect("housing.json is JSON");
        assert_eq!(v["part"], "housing");
        assert!(!v["features"].as_array().unwrap().is_empty());
    }
}
