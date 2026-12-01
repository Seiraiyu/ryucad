//! A 3Dconnexion SpaceMouse (#1276, design 1087): its HID reports and
//! spacenavd's events decoded into one motion sample in the screen's
//! frame, shaped by the `input.spacemouse*` preferences and turned into a
//! camera step that `core::nav::Nav::device` applies through
//! `ryucad::view`, as the mouse's drags are. Pure: reading the device is
//! `ui::spacemouse`'s.

/// Full deflection, in device units: HID and spacenavd both give the
/// device's own values, about ±350.
pub const FULL: f64 = 350.0;

/// One sample of the cap, in the screen's frame: x right, y up, z towards
/// the person; translations `t`, and rotations `r` about those axes
/// (right-handed), in device units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub t: [f64; 3],
    pub r: [f64; 3],
}

impl Motion {
    /// The cap at rest.
    pub fn is_still(&self) -> bool {
        self.t == [0.0; 3] && self.r == [0.0; 3]
    }
}

/// What a device says: where the cap is now, or a button pressed or let go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Motion(Motion),
    Button { n: u8, pressed: bool },
}

/// From HID's frame (3Dconnexion's: x right, y towards the person, z
/// down; right-handed, so rotations convert as translations do).
pub fn from_hid(t: [f64; 3], r: [f64; 3]) -> Motion {
    let f = |v: [f64; 3]| [v[0], -v[2], v[1]];
    Motion { t: f(t), r: f(r) }
}

/// From spacenavd's frame: x right, y up, z away from the person.
pub fn from_spnav(t: [f64; 3], r: [f64; 3]) -> Motion {
    let f = |v: [f64; 3]| [v[0], v[1], -v[2]];
    Motion { t: f(t), r: f(r) }
}

/// A device's HID input reports decoded, keeping what a report doesn't
/// say (older models send translation and rotation in two reports) and
/// which buttons are held. Report 1 is translation (three little-endian
/// i16s), or translation and rotation (six) on newer models; report 2 is
/// rotation; report 3 is the buttons' bitmask, bit n button n.
#[derive(Clone, Debug, Default)]
pub struct Hid {
    t: [f64; 3],
    r: [f64; 3],
    buttons: u32,
}

impl Hid {
    /// The events one report (its first byte the report ID) gives.
    pub fn report(&mut self, b: &[u8]) -> Vec<Event> {
        let axes = |b: &[u8]| -> Option<[f64; 3]> {
            (b.len() >= 6)
                .then(|| [0, 1, 2].map(|k| f64::from(i16::from_le_bytes([b[2 * k], b[2 * k + 1]]))))
        };
        let mut out = Vec::new();
        match b.first() {
            Some(1) => {
                let Some(t) = axes(&b[1..]) else {
                    return out;
                };
                self.t = t;
                if let Some(r) = b.get(7..).and_then(axes) {
                    self.r = r;
                }
                out.push(Event::Motion(from_hid(self.t, self.r)));
            }
            Some(2) => {
                if let Some(r) = axes(&b[1..]) {
                    self.r = r;
                    out.push(Event::Motion(from_hid(self.t, self.r)));
                }
            }
            Some(3) => {
                let mut m = [0u8; 4];
                for (i, x) in b[1..].iter().take(4).enumerate() {
                    m[i] = *x;
                }
                let now = u32::from_le_bytes(m);
                for n in 0..32u8 {
                    let bit = 1u32 << n;
                    if (now ^ self.buttons) & bit != 0 {
                        out.push(Event::Button {
                            n,
                            pressed: now & bit != 0,
                        });
                    }
                }
                self.buttons = now;
            }
            _ => {}
        }
        out
    }
}

/// One spacenavd event (protocol 0: eight native-endian 32-bit integers):
/// motion `[0, x, y, z, rx, ry, rz, period]`, a press `[1, n, …]`, a
/// release `[2, n, …]`.
pub fn spnav(e: [i32; 8]) -> Option<Event> {
    let f = |k: usize| f64::from(e[k]);
    match e[0] {
        0 => Some(Event::Motion(from_spnav(
            [f(1), f(2), f(3)],
            [f(4), f(5), f(6)],
        ))),
        1 | 2 => u8::try_from(e[1]).ok().map(|n| Event::Button {
            n,
            pressed: e[0] == 1,
        }),
        _ => None,
    }
}

use std::collections::BTreeMap;

/// `input.spacemouse_lock`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lock {
    #[default]
    None,
    Rotation,
    Translation,
}

/// The `input.spacemouse*` preferences, read.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// `input.spacemouse` isn't `off`.
    pub on: bool,
    pub speed: f64,
    pub dominant: bool,
    pub lock: Lock,
    /// Each button's command: [`BUTTONS`] with `input.spacemouse_buttons`
    /// over them.
    pub buttons: BTreeMap<u8, String>,
}

/// The buttons' defaults, by the SpaceMouse Pro's numbering, which the
/// two-button models share for their two: Menu, Fit, Top, Right, Front.
pub const BUTTONS: [(u8, &str); 5] = [
    (0, "view.selector"),
    (1, "view.fit"),
    (2, "view.top"),
    (4, "view.right"),
    (5, "view.front"),
];

impl Settings {
    /// Reads them through `get` (the window's settings), each missing one
    /// at its default.
    pub fn read(get: &dyn Fn(&str) -> Option<serde_json::Value>) -> Settings {
        let text = |k: &str, d: &str| {
            get(k)
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| d.to_owned())
        };
        let mut buttons: BTreeMap<u8, String> = BUTTONS
            .iter()
            .map(|(n, id)| (*n, (*id).to_owned()))
            .collect();
        if let Some(m) = get("input.spacemouse_buttons").and_then(|v| v.as_object().cloned()) {
            for (k, id) in m {
                if let (Ok(n), Some(id)) = (k.parse::<u8>(), id.as_str()) {
                    if id.is_empty() {
                        buttons.remove(&n);
                    } else {
                        buttons.insert(n, id.to_owned());
                    }
                }
            }
        }
        Settings {
            on: text("input.spacemouse", "auto") != "off",
            speed: get("input.spacemouse_speed")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0),
            dominant: get("input.spacemouse_dominant")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            lock: match text("input.spacemouse_lock", "none").as_str() {
                "rotation" => Lock::Rotation,
                "translation" => Lock::Translation,
                _ => Lock::None,
            },
            buttons,
        }
    }
}

/// Below this share of full deflection an axis is at rest: a cap never
/// quite centres.
pub const REST: f64 = 0.03;

/// `m` as the settings shape it: each axis a fraction of full deflection
/// (−1 to 1, at rest below [`REST`]), the locked half dropped, only the
/// most deflected axis with `dominant`, times the speed.
pub fn shape(m: Motion, s: &Settings) -> Motion {
    let mut v = [m.t[0], m.t[1], m.t[2], m.r[0], m.r[1], m.r[2]].map(|x| {
        let f = (x / FULL).clamp(-1.0, 1.0);
        if f.abs() < REST { 0.0 } else { f }
    });
    match s.lock {
        Lock::Rotation => v[3..].fill(0.0),
        Lock::Translation => v[..3].fill(0.0),
        Lock::None => {}
    }
    if s.dominant {
        let big = (0..6)
            .max_by(|a, b| v[*a].abs().total_cmp(&v[*b].abs()))
            .unwrap_or(0);
        for (i, x) in v.iter_mut().enumerate() {
            if i != big {
                *x = 0.0;
            }
        }
    }
    let v = v.map(|x| x * s.speed);
    Motion {
        t: [v[0], v[1], v[2]],
        r: [v[3], v[4], v[5]],
    }
}

/// Full deflection's rates: half a turn a second, the view's height a
/// second, the distance e-fold a second.
pub const TURN_RATE: f64 = core::f64::consts::PI;
pub const PAN_RATE: f64 = 1.0;
pub const ZOOM_RATE: f64 = 1.0;

/// One frame's move: `pan` right and up in view heights, `zoom` the log of
/// how much closer, `turn` radians about the screen's right, up and
/// towards-the-person axes (the model turning with the cap).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Step {
    pub pan: [f64; 2],
    pub zoom: f64,
    pub turn: [f64; 3],
}

/// `dt` seconds of the shaped motion `m`.
pub fn step(m: Motion, dt: f64) -> Step {
    Step {
        pan: [m.t[0] * PAN_RATE * dt, m.t[1] * PAN_RATE * dt],
        zoom: m.t[2] * ZOOM_RATE * dt,
        turn: m.r.map(|x| x * TURN_RATE * dt),
    }
}

/// What the window holds of a SpaceMouse between frames.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// Events not yet applied.
    pub events: Vec<Event>,
    /// Where the cap is.
    pub motion: Motion,
    /// When it last moved the camera (the frame's seconds).
    pub at: Option<f64>,
    /// About's line.
    pub status: String,
    /// A note to say once (a device that can't be read).
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(v: [i16; 3]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn hid_reports_become_motion_in_the_screen_s_frame() {
        let mut h = Hid::default();
        // An older model sends translation and rotation in two reports.
        // Pushed right, lifted (HID's z is down), pulled towards you.
        let mut t = vec![1u8];
        t.extend(le([100, 50, -200]));
        assert_eq!(
            h.report(&t),
            [Event::Motion(Motion {
                t: [100.0, 200.0, 50.0],
                r: [0.0; 3]
            })]
        );
        // Twisted (about HID's down axis): about the screen's up, reversed.
        let mut r = vec![2u8];
        r.extend(le([0, 0, 300]));
        assert_eq!(
            h.report(&r),
            [Event::Motion(Motion {
                t: [100.0, 200.0, 50.0],
                r: [0.0, -300.0, 0.0]
            })]
        );
        // A newer model sends both in one report.
        let mut both = vec![1u8];
        both.extend(le([0, 0, 0]));
        both.extend(le([10, 20, 30]));
        assert_eq!(
            h.report(&both),
            [Event::Motion(Motion {
                t: [0.0; 3],
                r: [10.0, -30.0, 20.0]
            })]
        );
        // Buttons: each press and release, from the mask.
        assert_eq!(
            h.report(&[3, 0b10, 0]),
            [Event::Button {
                n: 1,
                pressed: true
            }]
        );
        assert_eq!(
            h.report(&[3, 0b110, 0]),
            [Event::Button {
                n: 2,
                pressed: true
            }]
        );
        assert_eq!(
            h.report(&[3, 0, 0]),
            [
                Event::Button {
                    n: 1,
                    pressed: false
                },
                Event::Button {
                    n: 2,
                    pressed: false
                }
            ]
        );
        // Reports of no interest, and short ones, say nothing.
        assert!(h.report(&[9, 1, 2]).is_empty());
        assert!(h.report(&[2, 1]).is_empty());
        assert!(h.report(&[]).is_empty());
    }

    #[test]
    fn spacenavd_events_are_motion_and_buttons() {
        assert_eq!(
            spnav([0, 1, 2, 3, 4, 5, 6, 16]),
            Some(Event::Motion(Motion {
                t: [1.0, 2.0, -3.0],
                r: [4.0, 5.0, -6.0]
            }))
        );
        assert_eq!(
            spnav([1, 4, 0, 0, 0, 0, 0, 0]),
            Some(Event::Button {
                n: 4,
                pressed: true
            })
        );
        assert_eq!(
            spnav([2, 4, 0, 0, 0, 0, 0, 0]),
            Some(Event::Button {
                n: 4,
                pressed: false
            })
        );
        assert_eq!(spnav([7, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(spnav([1, -1, 0, 0, 0, 0, 0, 0]), None);
        assert!(Motion::default().is_still());
    }

    #[test]
    fn settings_shape_the_motion_and_map_the_buttons() {
        use serde_json::{Value, json};
        let none = |_: &str| -> Option<Value> { None };
        let s = Settings::read(&none);
        assert!(s.on && s.speed == 1.0 && !s.dominant && s.lock == Lock::None);
        assert_eq!(s.buttons.get(&1).map(String::as_str), Some("view.fit"));
        assert_eq!(s.buttons.get(&2).map(String::as_str), Some("view.top"));
        // Fractions of full deflection; an axis near rest is at rest.
        let m = Motion {
            t: [175.0, 5.0, -350.0],
            r: [0.0, 280.0, 35.0],
        };
        assert_eq!(
            shape(m, &s),
            Motion {
                t: [0.5, 0.0, -1.0],
                r: [0.0, 0.8, 0.1]
            }
        );
        // Past full deflection is full.
        assert_eq!(
            shape(
                Motion {
                    t: [700.0, 0.0, 0.0],
                    r: [0.0; 3]
                },
                &s
            )
            .t[0],
            1.0
        );
        let set = |k: &str| match k {
            "input.spacemouse" => Some(json!("off")),
            "input.spacemouse_speed" => Some(json!(2.0)),
            "input.spacemouse_dominant" => Some(json!(true)),
            "input.spacemouse_buttons" => Some(json!({"1": "", "7": "view.iso"})),
            _ => None,
        };
        let s = Settings::read(&set);
        assert!(!s.on);
        // Only the most deflected axis, at twice the speed.
        assert_eq!(
            shape(m, &s),
            Motion {
                t: [0.0, 0.0, -2.0],
                r: [0.0; 3]
            }
        );
        assert_eq!(s.buttons.get(&1), None);
        assert_eq!(s.buttons.get(&7).map(String::as_str), Some("view.iso"));
        assert_eq!(s.buttons.get(&0).map(String::as_str), Some("view.selector"));
        // Locks.
        let lock = |l: Lock| Settings {
            lock: l,
            ..Settings::read(&none)
        };
        let r = shape(m, &lock(Lock::Rotation));
        assert_eq!((r.t, r.r), ([0.5, 0.0, -1.0], [0.0; 3]));
        let t = shape(m, &lock(Lock::Translation));
        assert_eq!((t.t, t.r), ([0.0; 3], [0.0, 0.8, 0.1]));
        // A step: a tenth of a second of it.
        let st = step(
            Motion {
                t: [0.5, 0.0, -1.0],
                r: [0.0, 1.0, 0.0],
            },
            0.1,
        );
        assert_eq!(
            st,
            Step {
                pan: [0.05, 0.0],
                zoom: -0.1,
                turn: [0.0, TURN_RATE * 0.1, 0.0]
            }
        );
    }
}
