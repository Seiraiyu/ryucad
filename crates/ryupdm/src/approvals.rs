//! Approval rules (`approvals` in `ryupdm.json`, format 2) and how
//! reviews meet them. [`judge`] is the one ryupdm rule the hosted service
//! links: the service's verdict on a pull request and a clone's
//! verification of a release tag ([`crate::attest`]) agree by
//! construction.

use ryu_doc::error::{Code, Error, Result};
use ryu_doc::files::Obj;
use ryu_doc::id::Id;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// `approval_rule_invalid` at the JSON pointer `at`.
pub(crate) fn fault(at: &str, message: impl Into<String>) -> Error {
    Error::new(Code::ApprovalRuleInvalid, message).with("pointer", at)
}

/// A shape fault inside `approvals` (`invalid_document` from [`Obj`]) as
/// an approval rule's, keeping its pointer.
fn recode(mut e: Error) -> Error {
    e.code = Code::ApprovalRuleInvalid;
    e
}

/// Whether `s` is a GitHub login: 1 to 39 letters, digits and single
/// hyphens, starting and ending with a letter or digit.
pub fn login_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 39
        && b[0].is_ascii_alphanumeric()
        && b.iter().enumerate().all(|(i, c)| {
            c.is_ascii_alphanumeric()
                || (*c == b'-' && b.get(i + 1).is_some_and(u8::is_ascii_alphanumeric))
        })
}

/// The most a rule naming a team may ask for: a team's size isn't known
/// offline.
pub const MAX_COUNT: u64 = 100;

/// Whether `s` is a GitHub team as rules name one, `@<org>/<team-slug>`:
/// the organization a login, the slug 1 to 100 letters, digits, `-`, `_`
/// and `.`.
pub fn team_ok(s: &str) -> bool {
    team_org(s).is_some()
}

/// The organization of the team `s` (`acme` of `@acme/quality`), when
/// `s` is one.
pub fn team_org(s: &str) -> Option<&str> {
    let (org, slug) = s.strip_prefix('@')?.split_once('/')?;
    let slug_ok = !slug.is_empty()
        && slug.len() <= 100
        && slug
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'));
    (login_ok(org) && slug_ok).then_some(org)
}

/// The ECO priorities a rule's `priority` names (ryuplm's `eco::Priority`,
/// design 1027), or `*` alone for all of them.
pub const PRIORITIES: [&str; 4] = ["low", "medium", "high", "critical"];

/// Whether `s` is a pattern of part IDs: what an ID holds, with `*` and
/// `?`, 1 to 63 characters.
pub fn glob_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'*' | b'?')
        })
}

/// Whether `id` matches `pattern`: `*` any run of characters, `?` one.
pub fn glob(pattern: &str, id: &str) -> bool {
    let (p, s) = (pattern.as_bytes(), id.as_bytes());
    let (mut i, mut j) = (0, 0);
    // The last star and where in `s` it has matched up to.
    let mut star: Option<(usize, usize)> = None;
    while j < s.len() {
        if i < p.len() && (p[i] == b'?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == b'*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == b'*')
}

/// One rule: at least `count` of `from` (GitHub logins, and teams
/// `@<org>/<slug>` whose members count) approve releases of the parts
/// `parts` match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub parts: Vec<String>,
    pub count: u64,
    pub from: Vec<String>,
    /// ECO priorities it applies to (`["*"]` for all), as written. Empty:
    /// a release rule. A rule with a priority never applies to a release,
    /// and one without never to an ECO (design 1027).
    pub priority: Vec<String>,
}

impl Rule {
    /// Whether it judges ECOs rather than releases.
    pub fn is_eco(&self) -> bool {
        !self.priority.is_empty()
    }

    /// Whether it applies to an ECO of `priority`.
    pub fn takes(&self, priority: &str) -> bool {
        self.priority.iter().any(|p| p == "*" || p == priority)
    }

    /// Whether the rule applies to `part`.
    pub fn applies(&self, part: &Id) -> bool {
        self.parts.iter().any(|p| glob(p, part.as_str()))
    }

    /// Whether the rule names `login` (or the team `login`), regardless of
    /// case.
    pub fn names(&self, login: &str) -> bool {
        self.from.iter().any(|f| f.eq_ignore_ascii_case(login))
    }

    /// The teams the rule names, as written.
    pub fn teams(&self) -> impl Iterator<Item = &str> {
        self.from
            .iter()
            .map(String::as_str)
            .filter(|f| f.starts_with('@'))
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"count": self.count, "from": self.from, "parts": self.parts});
        if self.is_eco() {
            v["priority"] = json!(self.priority);
        }
        v
    }

    /// As people read it: `2 of dave, erin, frank for motor-*, gearbox`,
    /// and for an ECO rule `2 of @acme/quality for critical ECOs of *`.
    pub fn text(&self) -> String {
        let (who, parts) = (self.from.join(", "), self.parts.join(", "));
        match self.priority.as_slice() {
            [] => format!("{} of {who} for {parts}", self.count),
            [p] if p == "*" => format!("{} of {who} for ECOs of {parts}", self.count),
            ps => format!(
                "{} of {who} for {} ECOs of {parts}",
                self.count,
                ps.join(", ")
            ),
        }
    }

    /// Reads the rule at `at` (`/approvals/rules/<i>`).
    pub fn from_json(v: &Value, at: &str) -> Result<Rule> {
        let mut o = Obj::new(v, at).map_err(recode)?;
        let strings = |o: &mut Obj, key: &str| -> Result<Vec<String>> {
            let v = o.take(key).map_err(recode)?;
            let list: Option<Vec<String>> = v
                .as_array()
                .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_owned)).collect());
            list.filter(|l| !l.is_empty()).ok_or_else(|| {
                fault(
                    &format!("{at}/{key}"),
                    format!("{key} must be a non-empty array of strings"),
                )
            })
        };
        let parts = strings(&mut o, "parts")?;
        for (i, p) in parts.iter().enumerate() {
            if !glob_ok(p) {
                return Err(fault(
                    &format!("{at}/parts/{i}"),
                    format!(
                        "{p:?} isn't a pattern of part IDs: use a-z, 0-9, _ and -, with * and ?"
                    ),
                ));
            }
        }
        let from = strings(&mut o, "from")?;
        let mut seen: Vec<String> = Vec::new();
        for (i, f) in from.iter().enumerate() {
            let here = format!("{at}/from/{i}");
            if f.starts_with('@') {
                if !team_ok(f) {
                    return Err(fault(
                        &here,
                        format!("{f:?} isn't a GitHub team: write @<organization>/<team-slug>"),
                    ));
                }
            } else if !login_ok(f) {
                return Err(fault(&here, format!("{f:?} isn't a GitHub login")));
            }
            let lower = f.to_ascii_lowercase();
            if seen.contains(&lower) {
                return Err(fault(&here, format!("{f} is named twice")));
            }
            seen.push(lower);
        }
        // Who is in a team isn't known offline, so its size can't bound
        // the count.
        let most = if from.iter().any(|f| f.starts_with('@')) {
            MAX_COUNT
        } else {
            from.len() as u64
        };
        let count = o.take("count").map_err(recode)?;
        let count = count
            .as_u64()
            .filter(|c| (1..=most).contains(c))
            .ok_or_else(|| {
                fault(
                    &format!("{at}/count"),
                    format!("count must be a whole number from 1 to {most}"),
                )
            })?;
        let mut priority: Vec<String> = Vec::new();
        if let Some(p) = o.take_opt("priority") {
            let here = format!("{at}/priority");
            let list = p.as_array().filter(|l| !l.is_empty()).ok_or_else(|| {
                fault(
                    &here,
                    "priority must be a non-empty array: ECO priorities, or [\"*\"]",
                )
            })?;
            for (i, x) in list.iter().enumerate() {
                let at_i = format!("{here}/{i}");
                let s = x
                    .as_str()
                    .filter(|s| *s == "*" || PRIORITIES.contains(s))
                    .ok_or_else(|| {
                        fault(
                            &at_i,
                            format!("a priority is one of {}, or *", PRIORITIES.join(", ")),
                        )
                    })?;
                if priority.iter().any(|q| q == s) {
                    return Err(fault(&at_i, format!("{s} is named twice")));
                }
                priority.push(s.to_owned());
            }
            if priority.len() > 1 && priority.iter().any(|p| p == "*") {
                return Err(fault(&here, "* stands alone: it is every priority"));
            }
        }
        o.finish().map_err(recode)?;
        Ok(Rule {
            parts,
            count,
            from,
            priority,
        })
    }
}

/// Whether `s` is a day, `YYYY-MM-DD`, by shape and range.
pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    let n = |r: std::ops::Range<usize>| s[r].parse::<u32>().ok();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
        && n(5..7).is_some_and(|m| (1..=12).contains(&m))
        && n(8..10).is_some_and(|d| (1..=31).contains(&d))
}

/// `approvals`: the rules, and keys trusted besides the hosted ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Approvals {
    /// Key IDs to Ed25519 public keys.
    pub keys: BTreeMap<String, [u8; 32]>,
    /// Keys of `keys` revoked, by ID, with the day (`YYYY-MM-DD`): every
    /// attestation they signed verifies as revoked, whatever it says.
    pub revoked: BTreeMap<String, String>,
    pub rules: Vec<Rule>,
    /// `approvals.self` (format 8, design 1027): the proposer's own
    /// approval counts towards ECO rules that admit them. ECOs only;
    /// releases never count the proposer.
    pub self_approval: bool,
}

impl Approvals {
    /// The rules that apply to a release of `part`, in order: those
    /// without a `priority` (design 1027).
    pub fn applicable(&self, part: &Id) -> Vec<Rule> {
        self.rules
            .iter()
            .filter(|r| !r.is_eco() && r.applies(part))
            .cloned()
            .collect()
    }

    /// The rules that apply to an ECO of `priority` affecting `parts`
    /// (design 1027): those whose `priority` takes it and whose `parts`
    /// match one of them, in order.
    pub fn for_eco(&self, priority: &str, parts: &[Id]) -> Vec<Rule> {
        self.rules
            .iter()
            .filter(|r| r.takes(priority) && parts.iter().any(|p| r.applies(p)))
            .cloned()
            .collect()
    }

    /// Where in `approvals` something first needs `ryupdm.config` format 3
    /// (a team, or a revoked key), as a JSON pointer under `at`.
    pub fn format_3_at(&self, at: &str) -> Option<String> {
        self.rules
            .iter()
            .enumerate()
            .find_map(|(i, r)| {
                r.from
                    .iter()
                    .position(|f| f.starts_with('@'))
                    .map(|j| format!("{at}/rules/{i}/from/{j}"))
            })
            .or_else(|| {
                self.revoked
                    .keys()
                    .next()
                    .map(|id| format!("{at}/keys/{id}"))
            })
    }

    /// Where in `approvals` something only ryuplm reads first appears (a
    /// rule's `priority`, or `self`), as a JSON pointer under `at`: it
    /// needs format 8 and ryuplm's product.
    pub fn eco_at(&self, at: &str) -> Option<String> {
        if self.self_approval {
            return Some(format!("{at}/self"));
        }
        self.rules
            .iter()
            .position(Rule::is_eco)
            .map(|i| format!("{at}/rules/{i}/priority"))
    }

    /// [`Approvals::from_json`] for `product`: ECO rules and `self` are a
    /// ryuplm catalogue's, `invalid_document` at their pointer elsewhere.
    pub fn from_json_in(v: &Value, at: &str, product: &str) -> Result<Approvals> {
        let a = Approvals::from_json(v, at)?;
        if product != "ryuplm"
            && let Some(p) = a.eco_at(at)
        {
            return Err(ryu_doc::files::invalid(
                &p,
                "ECO approval rules and approvals.self are a ryuplm catalogue's",
            ));
        }
        Ok(a)
    }

    /// `approval_rule_invalid` for the first team whose organization isn't
    /// `owner`, the repository's: the service reads only its own
    /// organization's teams.
    pub fn check_owner(&self, owner: &str, at: &str) -> Result<()> {
        for (i, r) in self.rules.iter().enumerate() {
            for (j, f) in r.from.iter().enumerate() {
                if let Some(org) = team_org(f).filter(|o| !o.eq_ignore_ascii_case(owner)) {
                    return Err(fault(
                        &format!("{at}/rules/{i}/from/{j}"),
                        format!("{f} is a team of {org}, but the repository is {owner}'s: name {owner}'s teams"),
                    )
                    .with("team", f)
                    .with("owner", owner));
                }
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"rules": self.rules.iter().map(Rule::to_json).collect::<Vec<_>>()});
        if !self.keys.is_empty() {
            v["keys"] = Value::Object(
                self.keys
                    .iter()
                    .map(|(id, k)| {
                        let key = json!(crate::attest::hex(k));
                        let entry = match self.revoked.get(id) {
                            Some(day) => json!({"key": key, "revoked": day}),
                            None => key,
                        };
                        (id.clone(), entry)
                    })
                    .collect(),
            );
        }
        if self.self_approval {
            v["self"] = json!(true);
        }
        v
    }

    /// Reads `approvals` at `at` (`/approvals`).
    pub fn from_json(v: &Value, at: &str) -> Result<Approvals> {
        let mut o = Obj::new(v, at).map_err(recode)?;
        let rules = o.take("rules").map_err(recode)?;
        let list = rules
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| fault(&format!("{at}/rules"), "rules must be a non-empty array"))?;
        let rules = list
            .iter()
            .enumerate()
            .map(|(i, r)| Rule::from_json(r, &format!("{at}/rules/{i}")))
            .collect::<Result<Vec<_>>>()?;
        // Every team is the repository owner's, so all of one organization.
        let mut first: Option<&str> = None;
        for (i, r) in rules.iter().enumerate() {
            for (j, f) in r.from.iter().enumerate() {
                let Some(org) = team_org(f) else { continue };
                match first {
                    None => first = Some(org),
                    Some(o) if !o.eq_ignore_ascii_case(org) => {
                        return Err(fault(
                            &format!("{at}/rules/{i}/from/{j}"),
                            format!("{f} is a team of {org}, but another rule names {o}'s: teams are the repository owner's, so all of one organization"),
                        )
                        .with("team", f));
                    }
                    Some(_) => {}
                }
            }
        }
        let mut keys = BTreeMap::new();
        let mut revoked = BTreeMap::new();
        if let Some(k) = o.take_opt("keys") {
            let map = k.as_object().ok_or_else(|| {
                fault(
                    &format!("{at}/keys"),
                    "keys must be an object of key IDs to public keys",
                )
            })?;
            for (id, entry) in map {
                let here = format!("{at}/keys/{id}");
                // A key, or `{"key", "revoked"}` for one revoked on a day.
                let (key, day) = match entry {
                    Value::Object(_) => {
                        let mut e = Obj::new(entry, &here).map_err(recode)?;
                        let key = e.take("key").map_err(recode)?;
                        let day = e.take("revoked").map_err(recode)?;
                        e.finish().map_err(recode)?;
                        let day = day
                            .as_str()
                            .filter(|d| is_date(d))
                            .ok_or_else(|| {
                                fault(
                                    &format!("{here}/revoked"),
                                    "revoked must be a day, YYYY-MM-DD",
                                )
                            })?
                            .to_owned();
                        (key, Some(day))
                    }
                    other => (other.clone(), None),
                };
                let bytes = key
                    .as_str()
                    .and_then(crate::attest::unhex::<32>)
                    .ok_or_else(|| fault(&here, "a key is 64 hex digits: an Ed25519 public key"))?;
                let want = crate::attest::key_id(&bytes);
                if *id != want {
                    return Err(fault(
                        &here,
                        format!("{id} isn't this key's ID: it is {want}"),
                    ));
                }
                if ed25519_dalek::VerifyingKey::from_bytes(&bytes).is_err() {
                    return Err(fault(&here, "not an Ed25519 public key"));
                }
                keys.insert(id.clone(), bytes);
                if let Some(day) = day {
                    revoked.insert(id.clone(), day);
                }
            }
        }
        let mut self_approval = false;
        if let Some(s) = o.take_opt("self") {
            self_approval = s
                .as_bool()
                .ok_or_else(|| fault(&format!("{at}/self"), "self must be true or false"))?;
        }
        o.finish().map_err(recode)?;
        Ok(Approvals {
            keys,
            revoked,
            rules,
            self_approval,
        })
    }
}

/// What a review says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewState {
    Approve,
    RequestChanges,
}

/// One reviewer's review, as GitHub gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub login: String,
    pub state: ReviewState,
}

/// A rule not met, and how many more approvals it needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmet {
    pub rule: Rule,
    pub needed: u64,
}

impl Unmet {
    pub fn to_json(&self) -> Value {
        json!({"needed": self.needed, "rule": self.rule.to_json()})
    }

    pub fn from_json(v: &Value, at: &str) -> Result<Unmet> {
        let mut o = Obj::new(v, at)?;
        let needed = o.take("needed")?;
        let needed = needed.as_u64().filter(|n| *n >= 1).ok_or_else(|| {
            ryu_doc::files::invalid(
                &format!("{at}/needed"),
                "needed must be a whole number from 1",
            )
        })?;
        let rule = Rule::from_json(&o.take("rule")?, &format!("{at}/rule"))?;
        o.finish()?;
        Ok(Unmet { rule, needed })
    }
}

/// Whether a login is in a team, as whoever judges knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
    Member,
    NotMember,
    /// The team can't be read (the service's installation hasn't been
    /// granted *Organization: Members*): counted as not a member, and
    /// said so.
    Unreadable,
}

/// Who is in which team: the service asks GitHub; an attestation's `via`
/// answers for itself offline.
pub trait Teams {
    /// `team` as a rule writes it (`@acme/quality`), `login` as the review
    /// gives it.
    fn membership(&self, team: &str, login: &str) -> Membership;
}

/// Knows no team: every rule's teams admit no one.
pub struct NoTeams;

impl Teams for NoTeams {
    fn membership(&self, _: &str, _: &str) -> Membership {
        Membership::NotMember
    }
}

impl<F: Fn(&str, &str) -> Membership> Teams for F {
    fn membership(&self, team: &str, login: &str) -> Membership {
        self(team, login)
    }
}

/// How reviews stand against rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Judgement {
    /// Every rule met and nothing blocking.
    pub met: bool,
    /// The approvers that count (a rule names them, or a team it names
    /// holds them), as they wrote their logins, by login regardless of
    /// case.
    pub counted: Vec<String>,
    /// For each counted login (lower case) that a team admitted where a
    /// rule doesn't name it directly, those teams as rules write them,
    /// sorted: the attestation's `via`.
    pub via: BTreeMap<String, Vec<String>>,
    /// Each rule not met.
    pub missing: Vec<Unmet>,
    /// Logins a rule admits whose review requests changes.
    pub blockers: Vec<String>,
    /// Teams a rule names that couldn't be read, sorted: their members
    /// counted for nothing.
    pub unreadable: Vec<String>,
    /// The proposer's own approval counted (an ECO under `approvals.self`).
    pub by_self: bool,
}

/// [`judge_with`] knowing no team.
pub fn judge(rules: &[Rule], reviews: &[Review], proposer: &str) -> Judgement {
    judge_with(rules, reviews, proposer, &NoTeams)
}

/// Judges `reviews` (in the order they were made: a login's last review
/// stands) against `rules`, every one of which must be met. A rule admits
/// a login it names, and a member of a team it names, as `teams` says.
/// The proposer's reviews never count; one approval counts once towards
/// every rule admitting it, whichever entry admits it; a change request
/// from a login a rule admits blocks until it is replaced.
pub fn judge_with(
    rules: &[Rule],
    reviews: &[Review],
    proposer: &str,
    teams: &dyn Teams,
) -> Judgement {
    judging(rules, reviews, Some(proposer), teams)
}

/// Judges an ECO's `reviews` against `rules`, as [`judge_with`] does,
/// except that with `allow_self` (`approvals.self` at the base) the
/// proposer's own approval counts where a rule admits them, and
/// `by_self` says it did (design 1027). The service passes a proposer's
/// self-approval as a review of theirs; GitHub's own reviews never hold
/// one.
pub fn judge_eco_with(
    rules: &[Rule],
    reviews: &[Review],
    proposer: &str,
    allow_self: bool,
    teams: &dyn Teams,
) -> Judgement {
    let mut j = judging(rules, reviews, (!allow_self).then_some(proposer), teams);
    j.by_self = allow_self && j.counted.iter().any(|l| l.eq_ignore_ascii_case(proposer));
    j
}

/// [`judge_with`]'s judgement, the reviews of `skip` (the proposer) left
/// out when given.
fn judging(rules: &[Rule], reviews: &[Review], skip: Option<&str>, teams: &dyn Teams) -> Judgement {
    let mut last: BTreeMap<String, &Review> = BTreeMap::new();
    for r in reviews {
        if !skip.is_some_and(|p| r.login.eq_ignore_ascii_case(p)) {
            last.insert(r.login.to_ascii_lowercase(), r);
        }
    }
    let mut unreadable = std::collections::BTreeSet::new();
    // Each login's admitting rules, by index, and the teams admitting it
    // where a rule doesn't name it directly.
    let mut out = Judgement::default();
    let mut admits: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (lower, r) in &last {
        let mut by = Vec::new();
        let mut via = std::collections::BTreeSet::new();
        for (i, rule) in rules.iter().enumerate() {
            if rule.names(&r.login) {
                by.push(i);
                continue;
            }
            for t in rule.teams() {
                match teams.membership(t, &r.login) {
                    Membership::Member => {
                        if !by.contains(&i) {
                            by.push(i);
                        }
                        via.insert(t.to_owned());
                    }
                    Membership::NotMember => {}
                    Membership::Unreadable => {
                        unreadable.insert(t.to_owned());
                    }
                }
            }
        }
        if by.is_empty() {
            continue;
        }
        match r.state {
            ReviewState::Approve => {
                out.counted.push(r.login.clone());
                if !via.is_empty() {
                    out.via.insert(lower.clone(), via.into_iter().collect());
                }
                admits.insert(lower.clone(), by);
            }
            ReviewState::RequestChanges => out.blockers.push(r.login.clone()),
        }
    }
    out.missing = rules
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let n = admits.values().filter(|by| by.contains(&i)).count() as u64;
            (n < r.count).then(|| Unmet {
                rule: r.clone(),
                needed: r.count - n,
            })
        })
        .collect();
    out.unreadable = unreadable.into_iter().collect();
    out.met = out.missing.is_empty() && out.blockers.is_empty();
    out
}

/// The owner and repository a GitHub remote URL names (https, ssh or
/// scp-like, with or without `.git`), or `None` for other hosts: for
/// refusing teams of another owner (`Approvals::check_owner`).
pub fn github_repo(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    let path = [
        "https://github.com/",
        "http://github.com/",
        "ssh://git@github.com/",
        "git@github.com:",
    ]
    .iter()
    .find_map(|p| url.strip_prefix(p))?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (ok(owner) && ok(repo)).then(|| (owner.to_owned(), repo.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn part(s: &str) -> Id {
        Id::parse(s, "part").unwrap()
    }

    #[test]
    fn a_rule_with_priority_is_an_ecos() {
        let v = json!({"count": 2, "from": ["@acme/quality"], "parts": ["*"],
                       "priority": ["critical"]});
        let r = Rule::from_json(&v, "/approvals/rules/0").unwrap();
        assert_eq!(r.priority, ["critical"]);
        assert!(r.is_eco());
        assert_eq!(r.to_json(), v);
        assert_eq!(r.text(), "2 of @acme/quality for critical ECOs of *");
        let any = json!({"count": 1, "from": ["alice"], "parts": ["*"], "priority": ["*"]});
        let any = Rule::from_json(&any, "/r").unwrap();
        assert_eq!(any.text(), "1 of alice for ECOs of *");
        let two = json!({"count": 1, "from": ["alice"], "parts": ["*"], "priority": ["high", "critical"]});
        assert_eq!(
            Rule::from_json(&two, "/r").unwrap().text(),
            "1 of alice for high, critical ECOs of *"
        );
        // A release rule writes no priority.
        let plain = json!({"count": 1, "from": ["alice"], "parts": ["*"]});
        let p = Rule::from_json(&plain, "/r").unwrap();
        assert!(!p.is_eco() && p.priority.is_empty());
        assert_eq!(p.to_json(), plain);
        for (bad, pointer) in [
            (json!([]), "/r/priority"),
            (json!("critical"), "/r/priority"),
            (json!(["urgent"]), "/r/priority/0"),
            (json!(["high", "high"]), "/r/priority/1"),
            (json!(["*", "high"]), "/r/priority"),
        ] {
            let mut v = plain.clone();
            v["priority"] = bad.clone();
            let e = Rule::from_json(&v, "/r").unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (Code::ApprovalRuleInvalid, Some(pointer)),
                "{bad}"
            );
        }
    }

    #[test]
    fn releases_and_ecos_each_take_their_own_rules() {
        let a = Approvals::from_json(
            &json!({"rules": [
                {"count": 1, "from": ["alice"], "parts": ["*"]},
                {"count": 2, "from": ["@acme/quality"], "parts": ["*"], "priority": ["critical"]},
                {"count": 1, "from": ["bob"], "parts": ["motor-*"], "priority": ["*"]}
            ]}),
            "/approvals",
        )
        .unwrap();
        // Releases: the rule without priority, whatever the part.
        let rel = a.applicable(&part("motor-1"));
        assert_eq!(rel.len(), 1);
        assert_eq!(rel[0].from, ["alice"]);
        // ECOs: by priority, and by any affected part.
        let crit = a.for_eco("critical", &[part("bracket"), part("motor-1")]);
        assert_eq!(crit.len(), 2);
        assert_eq!(crit[0].from, ["@acme/quality"]);
        assert_eq!(a.for_eco("low", &[part("motor-1")]).len(), 1);
        assert!(a.for_eco("low", &[part("bracket")]).is_empty());
        assert!(
            a.for_eco("critical", &[]).is_empty(),
            "an ECO affecting nothing"
        );
    }

    #[test]
    fn approvals_for_another_product_refuse_what_only_ryuplm_reads() {
        let v = json!({"rules": [{"count": 1, "from": ["a"], "parts": ["*"], "priority": ["*"]}]});
        assert!(Approvals::from_json_in(&v, "/approvals", "ryuplm").is_ok());
        let e = Approvals::from_json_in(&v, "/approvals", "ryucad").unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidDocument, Some("/approvals/rules/0/priority"))
        );
        let plain = json!({"rules": [{"count": 1, "from": ["a"], "parts": ["*"]}]});
        assert!(Approvals::from_json_in(&plain, "/approvals", "ryucad").is_ok());
    }

    #[test]
    fn an_ecos_proposer_counts_only_under_self() {
        let rules = vec![Rule {
            parts: vec!["*".into()],
            count: 1,
            from: vec!["dana".into()],
            priority: vec!["*".into()],
        }];
        let mine = [approve("Dana")];
        // Without self, the proposer never counts.
        let j = judge_eco_with(&rules, &mine, "dana", false, &NoTeams);
        assert!(!j.met && !j.by_self && j.counted.is_empty());
        // With it, their own approval counts where a rule admits them.
        let j = judge_eco_with(&rules, &mine, "dana", true, &NoTeams);
        assert!(j.met && j.by_self, "{j:?}");
        assert_eq!(j.counted, ["Dana"]);
        // A rule not naming them still needs someone else.
        let others = vec![Rule {
            from: vec!["erin".into()],
            ..rules[0].clone()
        }];
        let j = judge_eco_with(&others, &mine, "dana", true, &NoTeams);
        assert!(!j.met && !j.by_self);
        // Someone else's approval is no self-approval.
        let j = judge_eco_with(&others, &[approve("erin")], "dana", true, &NoTeams);
        assert!(j.met && !j.by_self);
        // Releases are judged as ever.
        assert_eq!(
            judge(&rules, &mine, "dana"),
            judge_eco_with(&rules, &mine, "dana", false, &NoTeams)
        );
    }

    #[test]
    fn globs_take_star_and_question_mark() {
        for (p, id, ok) in [
            ("*", "anything", true),
            ("motor-*", "motor-12", true),
            ("motor-*", "motor-", true),
            ("motor-*", "gearbox", false),
            ("gearbox", "gearbox", true),
            ("gearbox", "gearbox2", false),
            ("b?x", "box", true),
            ("b?x", "bx", false),
            ("*-a*b", "x-aqqb", true),
            ("*-a*b", "x-aqqc", false),
            ("**", "", true),
        ] {
            assert_eq!(glob(p, id), ok, "{p} {id}");
        }
        assert!(glob_ok("motor-*") && glob_ok("p?_2"));
        assert!(!glob_ok("") && !glob_ok("Motor") && !glob_ok("a/b") && !glob_ok("[ab]"));
    }

    #[test]
    fn logins_are_githubs() {
        for ok in ["alice", "a", "dave-2", "A-b-C", &"x".repeat(39)] {
            assert!(login_ok(ok), "{ok}");
        }
        for bad in [
            "",
            "-a",
            "a-",
            "a--b",
            "a_b",
            "a.b",
            &"x".repeat(40),
            "@org/team",
        ] {
            assert!(!login_ok(bad), "{bad}");
        }
    }

    #[test]
    fn a_rule_reads_and_writes_itself() {
        let v =
            json!({"count": 2, "from": ["dave", "erin", "frank"], "parts": ["motor-*", "gearbox"]});
        let r = Rule::from_json(&v, "/approvals/rules/0").unwrap();
        assert_eq!(r.count, 2);
        assert_eq!(r.to_json(), v);
        assert_eq!(r.text(), "2 of dave, erin, frank for motor-*, gearbox");
        assert!(r.applies(&part("motor-1")) && !r.applies(&part("frame")));
        assert!(r.names("Dave") && !r.names("alice"));
    }

    #[test]
    fn rule_faults_point_at_their_field() {
        let at = "/approvals/rules/1";
        let cases = [
            (
                "/approvals/rules/1/parts",
                json!({"count": 1, "from": ["a"], "parts": []}),
            ),
            (
                "/approvals/rules/1/parts/0",
                json!({"count": 1, "from": ["a"], "parts": ["A"]}),
            ),
            (
                "/approvals/rules/1/from",
                json!({"count": 1, "from": "a", "parts": ["*"]}),
            ),
            (
                "/approvals/rules/1/from/1",
                json!({"count": 1, "from": ["a", "-b"], "parts": ["*"]}),
            ),
            (
                "/approvals/rules/1/from/1",
                json!({"count": 1, "from": ["al", "AL"], "parts": ["*"]}),
            ),
            (
                "/approvals/rules/1/count",
                json!({"count": 0, "from": ["a"], "parts": ["*"]}),
            ),
            (
                "/approvals/rules/1/count",
                json!({"count": 2, "from": ["a"], "parts": ["*"]}),
            ),
            (
                "/approvals/rules/1/count",
                json!({"count": 1.5, "from": ["a", "b"], "parts": ["*"]}),
            ),
            (
                "/approvals/rules/1/count",
                json!({"from": ["a"], "parts": ["*"]}),
            ),
            (
                "/approvals/rules/1/extra",
                json!({"count": 1, "extra": 1, "from": ["a"], "parts": ["*"]}),
            ),
            ("/approvals/rules/1", json!([1])),
        ];
        for (pointer, v) in cases {
            let e = Rule::from_json(&v, at).unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (Code::ApprovalRuleInvalid, Some(pointer)),
                "{v}"
            );
        }
        // A team that isn't one, and a count past what a team allows.
        let bad = json!({"count": 1, "from": ["@acme"], "parts": ["*"]});
        let e = Rule::from_json(&bad, at).unwrap_err();
        assert_eq!(e.details["pointer"], "/approvals/rules/1/from/0");
        let many = json!({"count": 101, "from": ["@acme/qa"], "parts": ["*"]});
        let e = Rule::from_json(&many, at).unwrap_err();
        assert_eq!(e.details["pointer"], "/approvals/rules/1/count");
    }

    #[test]
    fn rules_name_teams_beside_logins() {
        for ok in ["@acme/quality", "@a/b", "@Acme-2/release_team.v2"] {
            assert!(team_ok(ok), "{ok}");
        }
        for bad in [
            "@acme",
            "@acme/",
            "@/qa",
            "@-a/qa",
            "acme/qa",
            "@acme/q a",
            "@acme/qa/x",
        ] {
            assert!(!team_ok(bad), "{bad}");
        }
        assert_eq!(team_org("@acme/quality"), Some("acme"));
        let v = json!({"count": 3, "from": ["@acme/quality", "dave"], "parts": ["*"]});
        let r = Rule::from_json(&v, "/approvals/rules/0").unwrap();
        // A team's size isn't known offline: the count may pass `from`'s.
        assert_eq!(r.count, 3);
        assert_eq!(r.teams().collect::<Vec<_>>(), ["@acme/quality"]);
        assert!(r.names("@ACME/Quality") && r.names("dave"));
        assert_eq!(r.to_json(), v);
        assert_eq!(r.text(), "3 of @acme/quality, dave for *");
        // Named twice whatever the case.
        let twice = json!({"count": 1, "from": ["@acme/qa", "@ACME/QA"], "parts": ["*"]});
        let e = Rule::from_json(&twice, "/approvals/rules/0").unwrap_err();
        assert_eq!(e.details["pointer"], "/approvals/rules/0/from/1");
    }

    #[test]
    fn teams_are_of_one_organization_the_owners() {
        let v = json!({"rules": [
            {"count": 1, "from": ["@acme/qa"], "parts": ["*"]},
            {"count": 1, "from": ["alice", "@other/qa"], "parts": ["motor-*"]}
        ]});
        let e = Approvals::from_json(&v, "/approvals").unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::ApprovalRuleInvalid, Some("/approvals/rules/1/from/1"))
        );
        let v = json!({"rules": [{"count": 1, "from": ["alice", "@Acme/qa"], "parts": ["*"]}]});
        let a = Approvals::from_json(&v, "/approvals").unwrap();
        assert!(a.check_owner("acme", "/approvals").is_ok());
        let e = a.check_owner("widgets", "/approvals").unwrap_err();
        assert_eq!(e.details["pointer"], "/approvals/rules/0/from/1");
        assert_eq!(e.details["owner"], "widgets");
        assert_eq!(
            a.format_3_at("/approvals").as_deref(),
            Some("/approvals/rules/0/from/1")
        );
        // Logins alone need nothing new.
        let plain = json!({"rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]});
        assert_eq!(
            Approvals::from_json(&plain, "/approvals")
                .unwrap()
                .format_3_at("/approvals"),
            None
        );
    }

    #[test]
    fn a_key_may_be_revoked_on_a_day() {
        let public = ed25519_dalek::SigningKey::from_bytes(&[9; 32])
            .verifying_key()
            .to_bytes();
        let id = crate::attest::key_id(&public);
        let rules = json!([{"count": 1, "from": ["alice"], "parts": ["*"]}]);
        let v = json!({"keys": {id.clone(): {"key": crate::attest::hex(&public), "revoked": "2026-11-10"}},
                       "rules": rules});
        let a = Approvals::from_json(&v, "/approvals").unwrap();
        assert_eq!(
            (a.keys[&id], a.revoked[&id].as_str()),
            (public, "2026-11-10")
        );
        assert_eq!(a.to_json(), v);
        assert_eq!(
            a.format_3_at("/approvals"),
            Some(format!("/approvals/keys/{id}"))
        );
        for (pointer, entry) in [
            (
                format!("/approvals/keys/{id}/revoked"),
                json!({"key": crate::attest::hex(&public), "revoked": "yesterday"}),
            ),
            (
                format!("/approvals/keys/{id}/revoked"),
                json!({"key": crate::attest::hex(&public), "revoked": "2026-13-01"}),
            ),
            (
                format!("/approvals/keys/{id}/revoked"),
                json!({"key": crate::attest::hex(&public)}),
            ),
            (
                format!("/approvals/keys/{id}/when"),
                json!({"key": crate::attest::hex(&public), "revoked": "2026-11-10", "when": 1}),
            ),
            (
                format!("/approvals/keys/{id}"),
                json!({"key": "00", "revoked": "2026-11-10"}),
            ),
        ] {
            let v = json!({"keys": {id.clone(): entry}, "rules": rules});
            let e = Approvals::from_json(&v, "/approvals").unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (Code::ApprovalRuleInvalid, Some(pointer.as_str())),
                "{v}"
            );
        }
        assert!(is_date("2026-02-28") && !is_date("2026-2-28") && !is_date("2026-00-10"));
    }

    fn rules() -> Vec<Rule> {
        vec![
            Rule {
                priority: vec![],
                parts: vec!["*".into()],
                count: 1,
                from: vec!["alice".into(), "bob".into(), "carol".into()],
            },
            Rule {
                priority: vec![],
                parts: vec!["motor-*".into()],
                count: 2,
                from: vec!["dave".into(), "erin".into(), "alice".into()],
            },
        ]
    }

    fn approve(login: &str) -> Review {
        Review {
            login: login.into(),
            state: ReviewState::Approve,
        }
    }

    #[test]
    fn approvals_read_rules_and_keys() {
        let public = ed25519_dalek::SigningKey::from_bytes(&[9; 32])
            .verifying_key()
            .to_bytes();
        let id = crate::attest::key_id(&public);
        let v = json!({
            "keys": {id.clone(): crate::attest::hex(&public)},
            "rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]
        });
        let a = Approvals::from_json(&v, "/approvals").unwrap();
        assert_eq!(a.keys[&id], public);
        assert_eq!(a.to_json(), v);
        assert_eq!(a.applicable(&part("x")).len(), 1);
        // Without keys, none are written.
        let bare = json!({"rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]});
        assert_eq!(
            Approvals::from_json(&bare, "/approvals").unwrap().to_json(),
            bare
        );
        let faults = [
            ("/approvals/rules", json!({"rules": []})),
            ("/approvals/rules", json!({})),
            (
                "/approvals/rules/0/count",
                json!({"rules": [{"count": 3, "from": ["a"], "parts": ["*"]}]}),
            ),
            (
                "/approvals/keys",
                json!({"keys": [], "rules": bare["rules"]}),
            ),
            (
                &*format!("/approvals/keys/{id}"),
                json!({"keys": {id.clone(): "00"}, "rules": bare["rules"]}),
            ),
            (
                "/approvals/keys/0123456789abcdef",
                json!({"keys": {"0123456789abcdef": crate::attest::hex(&public)}, "rules": bare["rules"]}),
            ),
            ("/approvals/x", json!({"rules": bare["rules"], "x": 1})),
            ("/approvals", json!("all")),
        ];
        for (pointer, v) in faults {
            let e = Approvals::from_json(&v, "/approvals").unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (Code::ApprovalRuleInvalid, Some(pointer)),
                "{v}"
            );
        }
    }

    #[test]
    fn judging_counts_named_approvers_but_never_the_proposer() {
        let r = rules();
        // A part matching only the first rule: one of alice, bob, carol.
        let one = &r[..1];
        assert!(!judge(one, &[], "dstonely").met);
        assert!(judge(one, &[approve("Bob")], "dstonely").met);
        // Someone the rule doesn't name doesn't count.
        let j = judge(one, &[approve("mallory")], "dstonely");
        assert!(!j.met && j.counted.is_empty());
        assert_eq!(j.missing[0].needed, 1);
        // The proposer never counts, whatever the case.
        assert!(!judge(one, &[approve("alice")], "ALICE").met);
        // One approval counts towards every rule naming it.
        let j = judge(&r, &[approve("alice"), approve("dave")], "x");
        assert!(j.met, "{j:?}");
        let j = judge(&r, &[approve("alice")], "x");
        assert_eq!(j.missing.len(), 1);
        assert_eq!((j.missing[0].needed, &j.missing[0].rule), (1, &r[1]));
        assert_eq!(j.missing[0].to_json()["needed"], 1);
    }

    #[test]
    fn a_change_request_blocks_until_the_reviewer_approves() {
        let r = rules();
        let no = Review {
            login: "carol".into(),
            state: ReviewState::RequestChanges,
        };
        let j = judge(&r[..1], &[approve("alice"), no.clone()], "x");
        assert!(!j.met);
        assert_eq!(j.blockers, ["carol"]);
        // Her later approval stands.
        let j = judge(&r[..1], &[no, approve("Carol")], "x");
        assert!(j.met && j.blockers.is_empty());
        // A change request from someone no rule names blocks nothing.
        let other = Review {
            login: "mallory".into(),
            state: ReviewState::RequestChanges,
        };
        assert!(judge(&r[..1], &[approve("bob"), other], "x").met);
    }

    fn teams() -> impl Fn(&str, &str) -> Membership {
        |team: &str, login: &str| match (team, login.to_ascii_lowercase().as_str()) {
            ("@acme/quality", "quinn" | "rae") => Membership::Member,
            ("@acme/locked", _) => Membership::Unreadable,
            _ => Membership::NotMember,
        }
    }

    #[test]
    fn a_team_admits_its_members() {
        let rule = |count, from: &[&str]| Rule {
            priority: vec![],
            parts: vec!["*".into()],
            count,
            from: from.iter().map(|s| (*s).to_owned()).collect(),
        };
        let r = [rule(2, &["@acme/quality", "dave"])];
        // A member and a login named directly: two distinct approvers.
        let j = judge_with(&r, &[approve("Quinn"), approve("dave")], "x", &teams());
        assert!(j.met, "{j:?}");
        assert_eq!(j.counted, ["dave", "Quinn"]);
        assert_eq!(
            j.via,
            BTreeMap::from([("quinn".to_owned(), vec!["@acme/quality".to_owned()])])
        );
        // Not a member: nothing.
        let j = judge_with(&r, &[approve("mallory"), approve("dave")], "x", &teams());
        assert!(!j.met && j.counted == ["dave"]);
        // Without teams known, a team admits no one.
        assert!(!judge(&r, &[approve("quinn"), approve("dave")], "x").met);
        // The proposer never counts, even through a team.
        assert!(!judge_with(&r, &[approve("quinn"), approve("dave")], "QUINN", &teams()).met);
        // A login named directly and through a team counts once.
        let both = [rule(2, &["@acme/quality", "quinn"])];
        let j = judge_with(&both, &[approve("quinn")], "x", &teams());
        assert_eq!((j.met, j.missing[0].needed), (false, 1));
        assert!(j.via.is_empty(), "named directly: no via");
        // Two rules, one naming her and one her team: via names the team.
        let two = [rule(1, &["quinn"]), rule(1, &["@acme/quality"])];
        let j = judge_with(&two, &[approve("quinn")], "x", &teams());
        assert!(j.met);
        assert_eq!(j.via["quinn"], ["@acme/quality"]);
        // A member's change request blocks.
        let no = Review {
            login: "rae".into(),
            state: ReviewState::RequestChanges,
        };
        let j = judge_with(&r, &[approve("quinn"), approve("dave"), no], "x", &teams());
        assert_eq!(
            (j.met, j.blockers.as_slice()),
            (false, &["rae".to_owned()][..])
        );
        // A team that can't be read is never quietly met.
        let locked = [rule(1, &["@acme/locked"])];
        let j = judge_with(&locked, &[approve("quinn")], "x", &teams());
        assert!(!j.met);
        assert_eq!(j.unreadable, ["@acme/locked"]);
    }
}
