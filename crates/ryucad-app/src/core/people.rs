//! Who else is attached, and what each of them selects, looks at,
//! highlights and says they are doing: `ryu_app::people`' (ryueda 3.C),
//! with what a ryucad window shows ([`CadView`]).

use ryu_app::people::strings;
use ryucad::view::Camera;
use serde_json::Value;

pub use ryu_app::people::Highlight;

/// What else a participant's ryucad window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct CadView {
    pub camera: Option<Camera>,
    /// The Git revision they compare the working files against.
    pub compare: Option<String>,
    /// The part or assembly their window shows; `None` for the project's
    /// model.
    pub focus: Option<String>,
    /// What their window hides: occurrences (`<asm>/<path>`) and solids
    /// (`<part>/<solid>`).
    pub hidden: Vec<String>,
    /// Whether their window is in X-ray, and what it draws see-through by
    /// hand, as `hidden` names it.
    pub xray: bool,
    pub see_through: Vec<String>,
    /// What their window cuts away.
    pub sections: Vec<ryucad::section::Plane>,
    /// The exploded view their window shows.
    pub explode: Option<crate::core::explode::Shown>,
    /// The motion their window shows.
    pub motion: Option<crate::core::motion::Shown>,
    /// The mode their window is in (design 374): an agent's is shown,
    /// never enforced.
    pub mode: ryucad::live::Mode,
    /// Whom their window follows (#812), as the session holds it.
    pub following: Option<String>,
    /// Who last changed what their window shows (#2403), or `None` within
    /// where the session can't tell; `None` from a daemon that doesn't say.
    pub focus_by: Option<Option<String>>,
    /// What their orbits turn about, if they chose (#1275).
    pub orbit_about: Option<ryucad::live::OrbitAbout>,
    /// The measurement they show, as its spec (35.D, design 1087).
    pub measure: Option<Value>,
}

impl ryu_app::people::View for CadView {
    fn from_json(v: &Value) -> Self {
        CadView {
            camera: serde_json::from_value(v["camera"].clone()).ok(),
            compare: v["compare"]["rev"].as_str().map(str::to_owned),
            focus: v["focus"].as_str().map(str::to_owned),
            hidden: strings(&v["hidden"]),
            xray: v["xray"].as_bool().unwrap_or_default(),
            see_through: strings(&v["see_through"]),
            sections: sections(&v["sections"]),
            mode: serde_json::from_value(v["mode"].clone()).unwrap_or_default(),
            explode: crate::core::explode::Shown::from_json(&v["explode"]),
            motion: crate::core::motion::Shown::from_json(&v["motion"]),
            following: v["following"].as_str().map(str::to_owned),
            focus_by: v.get("focus_by").map(|by| by.as_str().map(str::to_owned)),
            orbit_about: serde_json::from_value(v["orbit_about"].clone()).unwrap_or(None),
            measure: Some(v["measure"].clone()).filter(|m| !m.is_null()),
        }
    }
    fn followable(&self) -> bool {
        self.camera.is_some()
    }
}

/// One participant.
pub type Person = ryu_app::people::Person<CadView>;
/// Everyone attached, by ID.
pub type People = ryu_app::people::People<CadView>;

/// A participant's section planes. None given is none; planes the window
/// can't read are said in the log (as #1637's unit siblings once were,
/// silently), and the window cuts with none.
fn sections(v: &Value) -> Vec<ryucad::section::Plane> {
    if v.is_null() {
        return Vec::new();
    }
    serde_json::from_value(v.clone()).unwrap_or_else(|e| {
        log::warn!("a participant's sections that can't be read ({e}): {v}");
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryucad::live::Style;
    use serde_json::json;

    #[test]
    fn a_person_turns_about_what_they_chose() {
        let v = json!({"id": "p-1", "kind": "human", "name": "Dana",
            "orbit_about": {"ref": "p/c/ab", "point_m": [0.01, 0.0, 0.0], "axis": [0.0, 0.0, 1.0]}});
        let p = Person::from_json(&v).unwrap();
        let a = p.orbit_about.clone().unwrap();
        assert_eq!(
            (a.reference.as_deref(), a.axis),
            (Some("p/c/ab"), Some([0.0, 0.0, 1.0]))
        );
        let none = Person::from_json(
            &json!({"id": "p-2", "kind": "agent", "name": "agent", "orbit_about": null}),
        )
        .unwrap();
        assert_eq!(none.orbit_about, None);
    }

    #[test]
    fn a_person_shows_a_motion() {
        let v = serde_json::json!({"id": "p-1", "kind": "human", "name": "Dana",
            "following": "p-2",
            "motion": {"part": "asm", "motion": "lift", "fraction": 0.25, "playing": true}});
        let p = Person::from_json(&v).unwrap();
        assert_eq!(
            p.motion,
            Some(crate::core::motion::Shown {
                part: "asm".into(),
                motion: "lift".into(),
                fraction: 0.25,
                playing: true
            })
        );
        assert_eq!(p.explode, None);
        assert_eq!(p.following.as_deref(), Some("p-2"));
    }

    #[test]
    fn notifications_carry_whole_participants() {
        let mut people = People::default();
        people.reset(&json!([
            {"id": "p-00000001", "kind": "human", "name": "Dana", "status": null,
             "selection": [], "camera": null, "highlights": []},
        ]));
        people.changed(&json!({"participant": {
            "id": "p-00000002", "kind": "agent", "name": "agent",
            "status": {"text": "drilling", "entities": ["p/a/0123"]},
            "selection": ["p/a/0123"],
            "camera": {"eye": [1.0, 0.0, 0.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 0.0, 1.0],
                       "projection": {"perspective": {"fov_deg": 30.0}}},
            "highlights": [{"style": "pending", "label": "here", "entities": ["p/a/0123"]}],
            "mode": "annotate",
        }}));
        let agent = people.get("p-00000002").unwrap();
        assert_eq!(
            agent.status,
            Some(("drilling".into(), vec!["p/a/0123".into()]))
        );
        assert_eq!(agent.highlights[0].style, Style::Pending);
        assert_eq!(agent.camera.as_ref().unwrap().eye, [1.0, 0.0, 0.0]);
        assert_eq!(agent.mode, ryucad::live::Mode::Annotate);
        assert_eq!(
            people.get("p-00000001").unwrap().mode,
            ryucad::live::Mode::View
        );
        assert_eq!(people.others("p-00000001").count(), 1);
        people.changed(&json!({"participant": {"id": "p-00000002"}, "left": true}));
        assert!(people.get("p-00000002").is_none());
        assert_eq!(people.generation, 3);
    }

    #[test]
    fn a_person_shows_a_measurement() {
        let spec = json!({"picks": ["p/b/1", "p/b/2"], "mode": "max"});
        let p = Person::from_json(
            &json!({"id": "p-1", "kind": "agent", "name": "agent", "measure": spec}),
        )
        .unwrap();
        assert_eq!(p.measure, Some(spec));
        let q = Person::from_json(
            &json!({"id": "p-2", "kind": "agent", "name": "agent", "measure": null}),
        )
        .unwrap();
        assert_eq!(q.measure, None);
    }

    #[test]
    fn sections_read_from_an_answer_with_its_units() {
        // Every answer gains each length's sibling in the unit (#1637);
        // a section plane is read back strictly, so it keeps none, and
        // the window still cuts with it.
        let mut v = json!({"participants": [{"id": "p-1", "kind": "agent", "name": "agent",
            "sections": [{"origin_m": [0.0, 0.0, 0.002], "normal": [0.0, 0.0, 1.0]}]}]});
        ryucad::measure::with_units(&mut v, ryucad::units::Unit::Mm, &[]);
        let p = Person::from_json(&v["participants"][0]).unwrap();
        assert_eq!(
            p.sections,
            [ryucad::section::Plane {
                origin_m: [0.0, 0.0, 0.002],
                normal: [0.0, 0.0, 1.0]
            }]
        );
    }
}
