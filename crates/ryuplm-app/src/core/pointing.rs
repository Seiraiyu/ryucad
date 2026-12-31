//! Pointing (design 938): this window's selection and view go to the
//! daemon at most every [`SELECT_EVERY`], the last value winning, and a
//! view another participant shows this window is adopted, never the
//! window's own come back.

use crate::core::people::ItemView;
use std::time::{Duration, Instant};

pub const SELECT_EVERY: Duration = Duration::from_millis(150);

/// Sends the last value at most every [`SELECT_EVERY`]. One kept
/// [`Throttle::ordered`] also waits for each value's answer before the
/// next goes, so values sent on different connections are still applied
/// in the order they were sent.
#[derive(Debug, Default)]
pub struct Throttle {
    due: bool,
    sent: Option<Instant>,
    ordered: bool,
    out: bool,
}

impl Throttle {
    /// A throttle whose values wait for the last one's answer.
    pub fn ordered() -> Throttle {
        Throttle {
            ordered: true,
            ..Throttle::default()
        }
    }

    /// The value sent was answered (or its connection lost): the next may go.
    pub fn answered(&mut self) {
        self.out = false;
    }

    pub fn due(&mut self) {
        self.due = true;
    }

    /// Whether to send now; if so, it counts as sent.
    pub fn ready(&mut self, now: Instant) -> bool {
        let ok = self.due
            && !self.out
            && self
                .sent
                .is_none_or(|t| now.saturating_duration_since(t) >= SELECT_EVERY);
        if ok {
            self.due = false;
            self.sent = Some(now);
            self.out = self.ordered;
        }
        ok
    }

    /// How long until a due value may go.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let t = self.sent.filter(|_| self.due && !self.out)?;
        Some(SELECT_EVERY.saturating_sub(now.saturating_duration_since(t))).filter(|d| !d.is_zero())
    }

    pub fn reset(&mut self) {
        self.sent = None;
        self.out = false;
    }
}

/// Whether the window adopts its participant's view as a
/// `participant.changed` brings it (`before` and `now`): when another's
/// show moved it and the window shows those (`follow_shows`). One marked
/// the window's own never is: it is a view the window sent, come back at
/// whatever time, or its own Go to, which moves it by its answer (#2602).
pub fn adopts(before: Option<&ItemView>, now: &ItemView, me: &str, follow_shows: bool) -> bool {
    follow_shows && now.shown_by.as_deref().is_some_and(|by| by != me) && before != Some(now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_throttle_sends_the_last_value_at_most_every_150_ms() {
        let t0 = Instant::now();
        let mut t = Throttle::default();
        assert!(!t.ready(t0), "nothing due");
        t.due();
        assert!(t.ready(t0));
        t.due();
        assert!(!t.ready(t0 + Duration::from_millis(100)));
        assert_eq!(
            t.wait(t0 + Duration::from_millis(100)),
            Some(Duration::from_millis(50))
        );
        assert!(t.ready(t0 + SELECT_EVERY));
    }

    fn at(item: &str, tab: &str, by: Option<&str>) -> ItemView {
        ItemView {
            item: Some(item.into()),
            eco: None,
            tab: Some(tab.into()),
            list: Default::default(),
            shown_by: by.map(str::to_owned),
        }
    }

    #[test]
    fn an_ordered_throttle_sends_nothing_while_its_last_value_is_out() {
        let t0 = Instant::now();
        let mut t = Throttle::ordered();
        t.due();
        assert!(t.ready(t0));
        t.due();
        let later = t0 + Duration::from_secs(1);
        assert!(!t.ready(later), "the first pick isn't answered yet");
        assert_eq!(t.wait(later), None, "its answer wakes the window");
        t.answered();
        assert!(t.ready(later), "the last value goes once it is");
        t.answered();
        assert!(!t.ready(later), "nothing more due");
        t.due();
        t.reset();
        assert!(t.ready(later), "a lost connection's value never blocks");
    }

    #[test]
    fn a_window_adopts_others_shows_alone() {
        let mine = at("a", "bom", Some("me"));
        let agents = at("b", "bom", Some("agent"));
        assert!(!adopts(None, &mine, "me", true), "its own, come back");
        assert!(!adopts(Some(&agents), &mine, "me", true));
        assert!(adopts(Some(&mine), &agents, "me", true));
        assert!(!adopts(Some(&mine), &agents, "me", false), "shows off");
        assert!(!adopts(Some(&agents), &agents, "me", true), "not moved");
        assert!(!adopts(None, &at("b", "bom", None), "me", true));
    }
}
