//! Find (ryueda 19.C, Mod+F): a query typed over the canvas, asked of
//! the daemon (`query`) as it is typed, its parsed text and count shown;
//! Enter selects every match. The recent queries are the person's
//! (`ui.recent_queries`).

use ryu_doc::error::Error;
use serde_json::Value;

/// One `query` answer, for the text it was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    pub count: usize,
    pub kinds: Vec<(String, usize)>,
    pub refs: Vec<String>,
    /// What the query names wrongly, though it reads.
    pub warnings: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Find {
    open: bool,
    pub text: String,
    /// The text last asked of the daemon.
    asked: Option<String>,
    /// The answer (or refusal) for `text`.
    got: Option<Result<Answer, Error>>,
    /// Just opened: the box takes the keyboard once.
    focus: bool,
}

impl Find {
    pub fn open(&mut self) {
        self.open = true;
        self.focus = true;
    }

    /// Whether the box should take the keyboard now (once per opening).
    pub fn take_focus(&mut self) -> bool {
        std::mem::take(&mut self.focus)
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The text changed: what was shown is no longer its answer.
    pub fn typed(&mut self, text: &str) {
        if self.text != text {
            self.text = text.to_owned();
            self.got = None;
        }
    }

    /// The text to ask of the daemon now, once per text; none when empty.
    pub fn ask(&mut self) -> Option<String> {
        let t = self.text.trim();
        if t.is_empty() || self.asked.as_deref() == Some(t) {
            return None;
        }
        self.asked = Some(t.to_owned());
        Some(t.to_owned())
    }

    /// `query`'s answer for `text`; kept only while it is still the text.
    pub fn answered(&mut self, text: &str, v: Result<Value, Error>) {
        if self.text.trim() != text {
            return;
        }
        self.got = Some(v.map(|v| {
            Answer {
                text: v["text"].as_str().unwrap_or(text).to_owned(),
                count: v["count"].as_u64().unwrap_or(0) as usize,
                kinds: v["kinds"]
                    .as_object()
                    .map(|m| {
                        m.iter()
                            .map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(0) as usize))
                            .collect()
                    })
                    .unwrap_or_default(),
                refs: v["refs"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|r| r.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                warnings: v["warnings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|w| w.as_str().map(str::to_owned))
                    .collect(),
            }
        }));
    }

    pub fn shown(&self) -> Option<&Answer> {
        self.got.as_ref().and_then(|g| g.as_ref().ok())
    }

    /// The line under the box: the count by kind, or why it doesn't read.
    pub fn summary(&self) -> String {
        match &self.got {
            None if self.text.trim().is_empty() => {
                "Type a query: kind=via net=rail:gnd layer=in1".to_owned()
            }
            None => "…".to_owned(),
            Some(Err(e)) => e.message.clone(),
            Some(Ok(a)) => {
                let kinds: Vec<String> = a.kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
                let s = if a.count == 1 { "" } else { "es" };
                if kinds.is_empty() {
                    format!("{} match{s}", a.count)
                } else {
                    format!("{} match{s}: {}", a.count, kinds.join(", "))
                }
            }
        }
    }
}

/// `q` made the newest of the recent queries, once, at most
/// [`ryueda::RECENT_QUERIES`] kept.
pub fn remember(recent: &mut Vec<String>, q: &str) {
    recent.retain(|x| x != q);
    recent.insert(0, q.to_owned());
    recent.truncate(ryueda::RECENT_QUERIES);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_is_kept_only_for_the_text_it_was_asked_for() {
        let mut f = Find::default();
        f.open();
        assert!(f.is_open());
        f.typed("kind=via");
        assert_eq!(f.ask(), Some("kind=via".to_owned()), "asked once");
        assert_eq!(f.ask(), None);
        f.typed("kind=via net=GND");
        assert_eq!(f.ask(), Some("kind=via net=GND".to_owned()));
        // The first ask's answer comes late: dropped.
        f.answered(
            "kind=via",
            Ok(json!({"text": "kind=via", "count": 9, "kinds": {"via": 9}, "refs": []})),
        );
        assert!(f.shown().is_none());
        f.answered("kind=via net=GND", Ok(json!({"text": "kind=via net=GND", "count": 3, "kinds": {"via": 3}, "refs": ["b:via/1", "b:via/2", "b:via/3"]})));
        let a = f.shown().unwrap();
        assert_eq!((a.count, a.refs.len()), (3, 3));
        assert_eq!(f.summary(), "3 matches: 3 via");
        assert!(a.warnings.is_empty());
        f.typed("net=GND");
        f.answered(
            "net=GND",
            Ok(json!({"count": 0, "warnings": ["GND is a rail"]})),
        );
        assert_eq!(f.shown().unwrap().warnings, ["GND is a rail"]);
    }

    #[test]
    fn a_refusal_says_why_and_recent_queries_are_kept_newest_first() {
        let mut f = Find::default();
        f.typed("colour=red");
        f.ask();
        let e = ryu_doc::error::Error::new(
            ryu_doc::error::Code::QueryInvalid,
            "colour isn't a key a query takes",
        );
        f.answered("colour=red", Err(e));
        assert_eq!(f.summary(), "colour isn't a key a query takes");
        let mut recent = vec!["a".to_owned(), "b".to_owned()];
        remember(&mut recent, "b");
        remember(&mut recent, "c");
        assert_eq!(recent, ["c", "b", "a"]);
        for i in 0..30 {
            remember(&mut recent, &format!("q{i}"));
        }
        assert_eq!(recent.len(), ryueda::RECENT_QUERIES);
    }
}
