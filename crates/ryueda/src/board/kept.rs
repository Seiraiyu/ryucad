//! Bodies the check's rules ask about, indexed and kept on
//! [`super::connect::Connectivity`] across edits (ryueda 21.C, #1127):
//! the pads' mask openings and surface copper (`mask_clearance`,
//! `via_in_pad`) and the courtyards (`courtyards`). A rule judges what is
//! dirty against them instead of making every body again. Each equals
//! its `new` of the same shapes after every edit
//! (`live_equals_a_rebuild_after_every_edit`).

use super::shapes::{CourtyardInfo, PadInfo};
use ryu_copper::index::Index;
use ryu_copper::measure::{Body, BodyOptions};

/// A pad by occurrence and pad name, as a layout's keys name it.
pub type PadKey = (String, String);

#[derive(Clone)]
pub struct PadBodies {
    /// Each pad's mask opening on side 0 (top) and 1 (bottom).
    pub masks: [Index<PadKey>; 2],
    /// Each surface pad's copper (on one outer side only, not inner), by
    /// the side it is on.
    pub surface: [Index<PadKey>; 2],
}

fn key(p: &PadInfo) -> PadKey {
    (p.occurrence.clone(), p.pad.clone())
}

impl PadBodies {
    pub fn new(pads: &[PadInfo]) -> PadBodies {
        let opts = BodyOptions::default();
        let one = || Index::new(1, opts);
        let mut b = PadBodies {
            masks: [one(), one()],
            surface: [one(), one()],
        };
        for p in pads {
            b.put(p);
        }
        b
    }

    fn put(&mut self, p: &PadInfo) {
        let opts = BodyOptions::default();
        for side in 0..2 {
            if let Some(m) = &p.mask[side] {
                self.masks[side].insert(key(p), 0, Body::of_shape(m, &opts));
            }
        }
        if !p.inner && p.top != p.bottom {
            let side = if p.top { 0 } else { 1 };
            self.surface[side].insert(key(p), 0, Body::of_shape(&p.copper, &opts));
        }
    }

    fn remove(&mut self, k: &PadKey) {
        for i in self.masks.iter_mut().chain(self.surface.iter_mut()) {
            i.remove(k);
        }
    }

    /// The pads an edit took away (`gone`) and those it made (`new`,
    /// after `gone` is removed: a pad in both is replaced).
    pub fn edit<'a>(&mut self, gone: &[PadKey], new: impl IntoIterator<Item = &'a PadInfo>) {
        for k in gone {
            self.remove(k);
        }
        for p in new {
            self.remove(&key(p));
            self.put(p);
        }
    }
}

/// A courtyard by its occurrence and its place among that occurrence's
/// courtyards, in the shapes' order.
pub type CourtyardKey = (String, usize);

/// The courtyards' bodies, top ones on the index's layer 0 and bottom
/// ones on 1, so a query meets only its own side's.
#[derive(Clone)]
pub struct Courtyards {
    pub index: Index<CourtyardKey>,
    /// How many courtyards each occurrence has.
    count: std::collections::HashMap<String, usize>,
}

impl Courtyards {
    pub fn new(all: &[CourtyardInfo]) -> Courtyards {
        let mut c = Courtyards {
            index: Index::new(2, BodyOptions::default()),
            count: Default::default(),
        };
        c.put(all.iter());
        c
    }

    fn put<'a>(&mut self, cs: impl Iterator<Item = &'a CourtyardInfo>) {
        let opts = BodyOptions::default();
        for x in cs {
            let n = self.count.entry(x.occurrence.clone()).or_default();
            let key = (x.occurrence.clone(), *n);
            *n += 1;
            self.index
                .insert(key, usize::from(x.bottom), Body::of_shape(&x.shape, &opts));
        }
    }

    /// Each courtyard's key, in the shapes' order (as [`Self::new`]
    /// numbers them).
    pub fn keys(all: &[CourtyardInfo]) -> Vec<CourtyardKey> {
        let mut n: std::collections::HashMap<&str, usize> = Default::default();
        all.iter()
            .map(|x| {
                let i = n.entry(x.occurrence.as_str()).or_default();
                let k = (x.occurrence.clone(), *i);
                *i += 1;
                k
            })
            .collect()
    }

    /// The occurrences an edit replaced (`gone`, each losing every
    /// courtyard) and the courtyards it made, in the shapes' order.
    pub fn edit<'a>(
        &mut self,
        gone: impl IntoIterator<Item = &'a str>,
        new: impl IntoIterator<Item = &'a CourtyardInfo>,
    ) {
        for occ in gone {
            if let Some(n) = self.count.remove(occ) {
                for i in 0..n {
                    self.index.remove(&(occ.to_owned(), i));
                }
            }
        }
        let new: Vec<&CourtyardInfo> = new.into_iter().collect();
        for x in &new {
            if let Some(n) = self.count.remove(&x.occurrence) {
                for i in 0..n {
                    self.index.remove(&(x.occurrence.clone(), i));
                }
            }
        }
        self.put(new.into_iter());
    }
}
