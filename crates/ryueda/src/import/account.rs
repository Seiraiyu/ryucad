//! Every rule a source states, accounted for (ryueda 16.J): a reader
//! opens each once and closes it with what became of it, mapped, one that
//! restricts nothing, or dropped with its note. A rule left open is
//! dropped by name too, so none is lost in silence.

use super::model::Note;
use crate::error::Code;
use std::collections::BTreeSet;

/// A rule of the account, by its place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rule(usize);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Open,
    Mapped,
    NoConstraint,
    Dropped,
}

#[derive(Clone, Debug)]
pub struct Account {
    source: String,
    rules: Vec<(String, String, Outcome)>,
    disabled: Vec<String>,
}

impl Account {
    pub fn new(source: &str) -> Account {
        Account {
            source: source.to_owned(),
            rules: Vec::new(),
            disabled: Vec::new(),
        }
    }

    /// A rule the source states and enables.
    pub fn open(&mut self, name: &str, kind: &str) -> Rule {
        self.rules
            .push((name.to_owned(), kind.to_owned(), Outcome::Open));
        Rule(self.rules.len() - 1)
    }

    pub fn disabled(&mut self, name: &str) {
        self.disabled.push(name.to_owned());
    }

    /// Some of it at least is a rule of the board.
    pub fn mapped(&mut self, r: Rule) {
        self.rules[r.0].2 = Outcome::Mapped;
    }

    /// It restricts nothing, or nothing ryueda doesn't judge always.
    pub fn no_constraint(&mut self, r: Rule) {
        if self.rules[r.0].2 == Outcome::Open {
            self.rules[r.0].2 = Outcome::NoConstraint;
        }
    }

    /// `note` says it, or a part of it, isn't one of the board's rules.
    pub fn dropped(&mut self, r: Rule, note: Note, notes: &mut Vec<Note>) {
        if self.rules[r.0].2 != Outcome::Mapped {
            self.rules[r.0].2 = Outcome::Dropped;
        }
        notes.push(note);
    }

    /// Every rule opened, in order.
    pub fn all(&self) -> Vec<Rule> {
        (0..self.rules.len()).map(Rule).collect()
    }

    /// A note already names it as dropped.
    pub fn said(&mut self, r: Rule) {
        if self.rules[r.0].2 == Outcome::Open {
            self.rules[r.0].2 = Outcome::Dropped;
        }
    }

    /// The names of the rules mapped, those restricting nothing and those
    /// dropped whole, in the source's order.
    pub fn tally(&self) -> [Vec<&str>; 3] {
        let of = |o: Outcome| {
            self.rules
                .iter()
                .filter(|r| r.2 == o)
                .map(|r| r.0.as_str())
                .collect()
        };
        [
            of(Outcome::Mapped),
            of(Outcome::NoConstraint),
            of(Outcome::Dropped),
        ]
    }

    /// Drops what is still open, by name, then says in one note what was
    /// mapped, what restricts nothing and what the source had disabled.
    pub fn close(mut self, notes: &mut Vec<Note>) {
        for i in 0..self.rules.len() {
            let (name, kind, o) = self.rules[i].clone();
            if o == Outcome::Open {
                let note = Note::warning(
                    Code::ImportRuleDropped,
                    &self.source,
                    &name,
                    &format!("the rule ({kind}) isn't one ryueda's import reads: left out"),
                )
                .with("name", &name)
                .with("kind", &kind)
                .with("reason", "unread");
                self.dropped(Rule(i), note, notes);
            }
        }
        let [mapped, nothing, dropped] = self.tally();
        if nothing.is_empty() && self.disabled.is_empty() {
            return;
        }
        let kinds: BTreeSet<&str> = self
            .rules
            .iter()
            .filter(|r| r.2 == Outcome::NoConstraint)
            .map(|r| r.1.as_str())
            .collect();
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                &self.source,
                "rules",
                &format!(
                    "of {} rules, {} became the board's, {} restrict nothing here and {} are named as dropped; {} more were disabled",
                    self.rules.len(),
                    mapped.len(),
                    nothing.len(),
                    dropped.len(),
                    self.disabled.len(),
                ),
            )
            .with("mapped", &mapped)
            .with("no_constraint", &nothing)
            .with("no_constraint_kinds", kinds)
            .with("dropped", &dropped)
            .with("disabled", &self.disabled),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_left_open_is_a_dropped_rule() {
        let mut a = Account::new("b.PcbDoc");
        let (w, t, z) = (
            a.open("Width", "Width"),
            a.open("Topology", "RoutingTopology"),
            a.open("Odd", "Unheard"),
        );
        a.disabled("Old");
        a.mapped(w);
        a.no_constraint(t);
        let mut notes = Vec::new();
        // A rule mapped in part stays mapped, the rest said.
        a.dropped(
            w,
            Note::warning(Code::ImportRuleDropped, "b.PcbDoc", "Width", "its maximum"),
            &mut notes,
        );
        let _ = z;
        a.close(&mut notes);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[1].0.error.details["name"], "Odd");
        assert_eq!(notes[1].0.error.details["reason"], "unread");
        let d = &notes[2].0.error.details;
        assert_eq!(notes[2].0.error.code, Code::ImportIgnored);
        assert_eq!(d["mapped"], serde_json::json!(["Width"]));
        assert_eq!(d["no_constraint"], serde_json::json!(["Topology"]));
        assert_eq!(d["dropped"], serde_json::json!(["Odd"]));
        assert_eq!(d["disabled"], serde_json::json!(["Old"]));
    }

    #[test]
    fn a_source_with_nothing_to_say_says_nothing() {
        let mut notes = Vec::new();
        let mut a = Account::new("b");
        let r = a.open("Width", "Width");
        a.mapped(r);
        a.close(&mut notes);
        assert!(notes.is_empty());
    }
}
