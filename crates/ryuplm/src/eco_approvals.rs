//! ECO approvals (design 1027, plan 4.B): for each implemented ECO the
//! rules that applied where it arrived on the release branch and how its
//! attestation's tag stands; for each open ECO the rules the release
//! branch's tip would judge it by. Read through ryupdm's rules, judgement
//! and verification, which are product-neutral; cached in the session by
//! the refs. A catalogue with no implemented ECO under rules reads
//! nothing.

use crate::catalogue::NAME;
use crate::eco::Eco;
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::session::Session;
use ryupdm::approvals::{Approvals, Rule};
use ryupdm::attest::{self, Clause, RecordKind, Verdict};
use ryupdm::history::{self, Releases};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// An implemented ECO under rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    /// The rules that applied, read at `rules_at`.
    pub rules: Vec<Rule>,
    /// The arrival's first parent.
    pub rules_at: String,
    /// The arrival: its official commit.
    pub official: String,
    /// BLAKE3 (64 hex) of its bytes there.
    pub record: String,
    /// `approvals.self` at `rules_at`.
    pub allow_self: bool,
    /// Its tag's name.
    pub tag: String,
    pub verdict: Verdict,
}

/// Implemented ECOs under rules, by ID.
pub type Judgements = BTreeMap<Id, Judged>;

#[cfg(test)]
thread_local! {
    /// ECO files read for judging, for the cost tests.
    pub(crate) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// `ryupdm.json`s read at arrivals' parents, for the cost tests.
    pub(crate) static CONFIG_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Every implemented ECO under rules, by ID; cached by the refs' key.
/// Nothing is read when no ECO has arrived on the release branch, nor
/// when the release branch's tip holds no ECO rule.
pub fn implemented(session: &mut Session) -> Result<Arc<Judgements>> {
    let h = crate::eco_history::history(session)?;
    if h.arrived.is_empty() {
        return Ok(Arc::default());
    }
    let (repo, releases) = crate::release::history(session)?;
    // No ECO rule at the tip: nothing judged, nothing read (plan 1041's
    // Decision 12, #1222).
    if !releases
        .tip_approvals
        .as_ref()
        .is_some_and(|a| a.rules.iter().any(Rule::is_eco))
    {
        return Ok(Arc::default());
    }
    let key = session
        .pdm
        .as_ref()
        .map(|(k, _)| k.clone())
        .unwrap_or_default();
    if let Some((k, a)) = &session.eco_approvals
        && *k == key
    {
        return Ok(a.clone());
    }
    let out = Arc::new(judge_all(&repo, &releases, &h, session.catalogue())?);
    session.eco_approvals = Some((key, out.clone()));
    Ok(out)
}

fn judge_all(
    repo: &ryu_git::Repo<crate::Plm>,
    releases: &Releases,
    h: &crate::eco_history::History,
    cat: &crate::load::Catalogue,
) -> Result<Judgements> {
    let g = repo.gix();
    let prefix = repo.prefix();
    let tip_revoked = releases
        .tip_approvals
        .as_ref()
        .map(|a| a.revoked.clone())
        .unwrap_or_default();
    let mut configs: BTreeMap<String, Option<Approvals>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (id, arrival) in &h.arrived {
        let Some(blob) = h.at_tip.get(id) else {
            continue;
        };
        let commit =
            gix::ObjectId::from_hex(arrival.commit.as_bytes()).map_err(history::git_error)?;
        let Some(parent) = g
            .find_commit(commit)
            .map_err(history::git_error)?
            .parent_ids()
            .next()
            .map(|p| p.detach())
        else {
            continue; // a root: no rules were read before it
        };
        if !g.has_object(parent) {
            continue; // a shallow clone's end
        }
        let parent = parent.to_string();
        let approvals = configs
            .entry(parent.clone())
            .or_insert_with(|| {
                #[cfg(test)]
                CONFIG_READS.with(|r| r.set(r.get() + 1));
                history::config_at_in(g, &parent, prefix, NAME)
                    .ok()
                    .and_then(|c| c.approvals)
            })
            .clone();
        let Some(approvals) = approvals.filter(|a| a.rules.iter().any(Rule::is_eco)) else {
            continue;
        };
        let bytes = g
            .find_object(*blob)
            .map_err(history::git_error)?
            .data
            .clone();
        #[cfg(test)]
        READS.with(|r| r.set(r.get() + 1));
        // A file that doesn't read is check's other finding.
        let Ok(e) = Eco::read(id, &bytes) else {
            continue;
        };
        if e.resolution.is_some() {
            continue;
        }
        let parts: Vec<Id> = e.affected.iter().map(|a| a.part().clone()).collect();
        let rules = approvals.for_eco(e.priority.as_str(), &parts);
        if rules.is_empty() {
            continue;
        }
        let record = blake3::hash(&bytes).to_hex().to_string();
        let tag = history::eco_tag_name(prefix, id);
        let verdict = match releases.eco_tags.get(id.as_str()) {
            None => Verdict::Missing,
            Some((Some(c), Some(object))) if *c == arrival.commit => {
                let keys = attest::trusted(&approvals.keys);
                let mut revoked = attest::revoked(&approvals.revoked);
                for (k, day) in &tip_revoked {
                    revoked.entry(k.clone()).or_insert_with(|| day.clone());
                }
                history::verdict_of(
                    g,
                    *object,
                    &attest::Expect {
                        project: &cat.manifest.project,
                        part: id,
                        label: &e.number,
                        kind: RecordKind::Eco,
                        commit: &arrival.commit,
                        record: &record,
                        rules: &rules,
                        rules_at: &parent,
                        keys: &keys,
                        revoked: &revoked,
                        allow_self: approvals.self_approval,
                    },
                )
            }
            // At another commit, or at something that isn't one.
            Some(_) => Verdict::Invalid(Clause::Mismatch("commit")),
        };
        out.insert(
            id.clone(),
            Judged {
                rules,
                rules_at: parent,
                official: arrival.commit.clone(),
                record,
                allow_self: approvals.self_approval,
                tag,
                verdict,
            },
        );
    }
    Ok(out)
}

/// An implemented ECO's `approval`: `release list`'s shape with its tag,
/// record and `self`.
pub fn json(j: &Judged) -> Value {
    let mut v = ryupdm::release::approval(&history::Approval {
        rules: j.rules.clone(),
        rules_at: j.rules_at.clone(),
        verdict: Some(j.verdict.clone()),
    });
    v["tag"] = json!(j.tag);
    v["record"] = json!(j.record);
    v["self"] = json!(j.allow_self);
    v
}

/// An open ECO's `approval` under the rules `approvals` (the release
/// branch's tip): `{required: true, rules, record, self}`, or `None` when
/// none applies. `bytes` are its working file's, what a reviewer reviews.
pub fn required_for(approvals: Option<&Approvals>, e: &Eco, bytes: &[u8]) -> Option<Value> {
    let a = approvals?;
    if e.resolution.is_some() {
        return None;
    }
    let parts: Vec<Id> = e.affected.iter().map(|x| x.part().clone()).collect();
    let rules = a.for_eco(e.priority.as_str(), &parts);
    (!rules.is_empty()).then(|| {
        json!({"required": true, "rules": rules.iter().map(Rule::to_json).collect::<Vec<_>>(),
               "record": blake3::hash(bytes).to_hex().to_string(), "self": a.self_approval})
    })
}

/// The finding an implemented ECO's verdict gives, if any.
pub fn finding(id: &Id, number: &str, j: &Judged) -> Option<Fault> {
    let tag = &j.tag;
    let short = &j.official[..j.official.len().min(12)];
    let (severity, err) = match &j.verdict {
        Verdict::Approved { .. } => return None,
        Verdict::Unapproved { attestation, key } => (
            Severity::Error,
            Error::new(
                Code::EcoUnapproved,
                format!(
                    "ECO {number} arrived at {short} without the approvals its rules need: the service attested it unapproved"
                ),
            )
            .with("key", key)
            .with(
                "approvers",
                attestation
                    .approvals
                    .iter()
                    .map(|x| &x.github.login)
                    .collect::<Vec<_>>(),
            )
            .with(
                "missing",
                attestation
                    .missing
                    .iter()
                    .map(ryupdm::approvals::Unmet::to_json)
                    .collect::<Vec<_>>(),
            ),
        ),
        Verdict::Invalid(clause) => (
            Severity::Error,
            Error::new(
                Code::EcoAttestationInvalid,
                format!("the attestation on {tag} {}", clause.text()),
            )
            .with("clause", clause.name()),
        ),
        Verdict::Missing => (
            Severity::Warning,
            Error::new(
                Code::EcoAttestationMissing,
                format!(
                    "ECO {number} is under approval rules but has no tag {tag} here: fetch it ({}), or the service hasn't signed it yet",
                    ryupdm::check::FETCH_TAGS
                ),
            )
            .with("fetch", ryupdm::check::FETCH_TAGS),
        ),
        Verdict::Revoked { key, revoked } => (
            Severity::Warning,
            Error::new(
                Code::EcoAttestationRevoked,
                format!(
                    "the attestation on {tag} is signed by key {key}, revoked on {revoked}: ECO {number} stays implemented, but its approvals have no proof"
                ),
            )
            .with("key", key)
            .with("revoked", revoked),
        ),
        Verdict::Unknown { key, format } => (
            Severity::Warning,
            Error::new(
                Code::EcoAttestationUnknown,
                format!(
                    "the attestation on {tag} is format {format}, newer than this ryuplm reads ({}): upgrade ryuplm to judge it",
                    attest::FORMAT
                ),
            )
            .with("key", key)
            .with("format", format),
        ),
    };
    Some(Fault::of(
        severity,
        err.with("eco", id)
            .with("number", number)
            .with("tag", tag)
            .with("official", &j.official)
            .with(
                "rules",
                j.rules.iter().map(Rule::to_json).collect::<Vec<_>>(),
            )
            .with("rules_at", &j.rules_at),
    ))
}

/// `check`'s ECO attestation findings, in ECO ID order.
pub fn findings(session: &mut Session) -> Result<Vec<Fault>> {
    let judged = implemented(session)?;
    let cat = session.catalogue();
    Ok(judged
        .iter()
        .filter_map(|(id, j)| finding(id, cat.ecos.get(id).map_or("", |e| e.number.as_str()), j))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_catalogue_without_ecos_reads_nothing() {
        let (_d, root) = crate::server::tests::catalogue();
        let mut s = Session::open(&root).unwrap();
        let a = implemented(&mut s).unwrap();
        assert!(a.is_empty());
        assert_eq!(READS.with(|r| r.get()), 0, "no ECO arrived: nothing read");
    }

    fn git(root: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn implemented_ecos_without_eco_rules_read_nothing() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        crate::server::init(&root, None).unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "catalogue"]);
        git(&root, &["checkout", "-q", "-b", "change"]);
        let mut s = Session::open(&root).unwrap();
        crate::ecos::create(
            &mut s,
            crate::ecos::New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "an ECO"]);
        git(&root, &["checkout", "-q", "main"]);
        git(&root, &["merge", "-q", "--no-ff", "change", "-m", "merge"]);
        let mut s = Session::open(&root).unwrap();
        assert!(
            !crate::eco_history::history(&mut s)
                .unwrap()
                .arrived
                .is_empty()
        );
        READS.with(|r| r.set(0));
        CONFIG_READS.with(|r| r.set(0));
        assert!(implemented(&mut s).unwrap().is_empty());
        assert_eq!(
            (READS.with(|r| r.get()), CONFIG_READS.with(|r| r.get())),
            (0, 0),
            "no ECO rule at the tip: nothing read (#1222)"
        );
    }

    fn eco(priority: &str) -> Eco {
        let mut e = Eco::new("ECO-00001", "Thicker");
        e.priority = crate::eco::Priority::parse(priority).unwrap();
        e.affected = vec![crate::eco::Affected::Document {
            document: Id::parse("p4c1k3v9q2m8x", "document").unwrap(),
            notes: None,
        }];
        e
    }

    #[test]
    fn an_open_eco_says_the_rules_the_tip_would_judge_it_by() {
        let mut a = Approvals::from_json(
            &json!({"rules": [{"count": 1, "from": ["alice"], "parts": ["*"], "priority": ["high"]}]}),
            "/approvals",
        )
        .unwrap();
        let v = required_for(Some(&a), &eco("high"), b"bytes").unwrap();
        assert_eq!(v["required"], true);
        assert_eq!(v["rules"][0]["priority"], json!(["high"]));
        assert_eq!(v["record"], blake3::hash(b"bytes").to_hex().to_string());
        assert_eq!(v["self"], false);
        a.self_approval = true;
        assert_eq!(
            required_for(Some(&a), &eco("high"), b"bytes").unwrap()["self"],
            true
        );
        assert!(required_for(None, &eco("high"), b"bytes").is_none());
        assert!(required_for(Some(&a), &eco("low"), b"bytes").is_none());
    }

    #[test]
    fn our_priorities_are_the_rules() {
        let ours: Vec<&str> = crate::eco::Priority::ALL
            .iter()
            .map(|p| p.as_str())
            .collect();
        assert_eq!(ours, ryupdm::approvals::PRIORITIES);
    }

    #[test]
    fn each_verdict_is_its_finding() {
        let base = Judged {
            rules: vec![],
            rules_at: "1".repeat(40),
            official: "2".repeat(40),
            record: "3".repeat(64),
            allow_self: false,
            tag: "ryupdm/x/eco/attestation".into(),
            verdict: Verdict::Missing,
        };
        let id = Id::parse("k3v9q2m8x4c1p", "eco").unwrap();
        let of = |v: Verdict| {
            finding(
                &id,
                "ECO-1",
                &Judged {
                    verdict: v,
                    ..base.clone()
                },
            )
        };
        let f = of(Verdict::Missing).unwrap();
        assert_eq!(
            (f.error.code, f.severity),
            (Code::EcoAttestationMissing, Severity::Warning)
        );
        assert_eq!(f.error.details["fetch"], ryupdm::check::FETCH_TAGS);
        assert_eq!(f.error.details["eco"], json!(id));
        let f = of(Verdict::Invalid(Clause::BadSignature)).unwrap();
        assert_eq!(
            (f.error.code, f.severity),
            (Code::EcoAttestationInvalid, Severity::Error)
        );
        assert_eq!(f.error.details["clause"], "bad_signature");
        let f = of(Verdict::Revoked {
            key: "k".into(),
            revoked: "2026-11-10".into(),
        })
        .unwrap();
        assert_eq!(
            (f.error.code, f.severity),
            (Code::EcoAttestationRevoked, Severity::Warning)
        );
        let f = of(Verdict::Unknown {
            key: "k".into(),
            format: 9,
        })
        .unwrap();
        assert_eq!(
            (f.error.code, f.severity),
            (Code::EcoAttestationUnknown, Severity::Warning)
        );
        let at = ryupdm::attest::testing_eco_sample();
        assert!(
            of(Verdict::Approved {
                attestation: at.clone(),
                key: "k".into()
            })
            .is_none()
        );
        let f = of(Verdict::Unapproved {
            attestation: at,
            key: "k".into(),
        })
        .unwrap();
        assert_eq!(
            (f.error.code, f.severity),
            (Code::EcoUnapproved, Severity::Error)
        );
    }
}
