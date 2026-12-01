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
}
