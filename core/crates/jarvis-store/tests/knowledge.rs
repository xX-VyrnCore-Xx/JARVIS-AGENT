//! M10 against a real PostgreSQL: temporal knowledge graph with provenance and scoped retrieval, and
//! versioned capabilities (REQ-KNW-001..004, REQ-CAP-001..004).
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)]

use jarvis_domain::skill::{CapState, Case};
use jarvis_domain::tool::sha256_hex;
use jarvis_store::{AttemptOutcome, PrincipalKind, Proposal, Source, Store, StoreError};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn t0() -> OffsetDateTime {
    OffsetDateTime::parse(
        "2026-12-15T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

fn code(e: &StoreError) -> &'static str {
    match e {
        StoreError::Rejected(d) => d.code,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

async fn setup() -> (Cluster, Store) {
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 8).unwrap();
    s.migrate().await.unwrap();
    s.register_principal("owner", PrincipalKind::OwnerDevice, t0())
        .await
        .unwrap();
    s.register_principal("agent-p", PrincipalKind::Agent, t0())
        .await
        .unwrap();
    (cl, s)
}

fn h(s: &str) -> String {
    sha256_hex(s.as_bytes())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ontology_rejects_invalid_endpoints_and_unknown_types() {
    let (_cl, s) = setup().await;
    let ana = s
        .kg_add_entity(
            "person",
            "Ana Rossi",
            &["Ana", "A. Rossi"],
            "workspace",
            t0(),
        )
        .await
        .unwrap();
    let acme = s
        .kg_add_entity("organization", "Acme", &[], "workspace", t0())
        .await
        .unwrap();
    let rome = s
        .kg_add_entity("place", "Roma", &["Rome"], "public", t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.kg_add_entity("spaceship", "X", &[], "public", t0())
                .await
                .unwrap_err()
        ),
        "kg.bad_type"
    );
    assert_eq!(
        code(
            &s.kg_add_entity("person", "X", &[], "secret", t0())
                .await
                .unwrap_err()
        ),
        "kg.bad_scope"
    );
    assert_eq!(
        s.kg_find("a. rossi", &["workspace"]).await.unwrap(),
        [ana],
        "aliases resolve to the canonical entity"
    );
    assert!(
        s.kg_find("Ana", &["public"]).await.unwrap().is_empty(),
        "scope hides entities from the lookup too"
    );

    let from = t0();
    let ok = s
        .kg_assert(
            ana,
            "works_at",
            acme,
            0.9,
            from,
            None,
            "workspace",
            false,
            t0(),
        )
        .await
        .unwrap();
    let _ = ok;
    // Wrong direction, wrong type, unknown relation, dangling endpoint, bad confidence, empty interval.
    assert_eq!(
        code(
            &s.kg_assert(
                acme,
                "works_at",
                ana,
                0.9,
                from,
                None,
                "workspace",
                false,
                t0()
            )
            .await
            .unwrap_err()
        ),
        "kg.bad_endpoint"
    );
    assert_eq!(
        code(
            &s.kg_assert(
                ana,
                "works_at",
                rome,
                0.9,
                from,
                None,
                "workspace",
                false,
                t0()
            )
            .await
            .unwrap_err()
        ),
        "kg.bad_endpoint"
    );
    assert_eq!(
        code(
            &s.kg_assert(ana, "owns", acme, 0.9, from, None, "workspace", false, t0())
                .await
                .unwrap_err()
        ),
        "kg.bad_predicate"
    );
    assert_eq!(
        code(
            &s.kg_assert(
                ana,
                "knows",
                Uuid::new_v4(),
                0.9,
                from,
                None,
                "workspace",
                false,
                t0()
            )
            .await
            .unwrap_err()
        ),
        "kg.unknown_entity"
    );
    assert_eq!(
        code(
            &s.kg_assert(ana, "knows", ana, 1.5, from, None, "workspace", false, t0())
                .await
                .unwrap_err()
        ),
        "kg.bad_confidence"
    );
    assert_eq!(
        code(
            &s.kg_assert(
                ana,
                "knows",
                ana,
                0.5,
                from,
                Some(from),
                "workspace",
                false,
                t0()
            )
            .await
            .unwrap_err()
        ),
        "kg.bad_interval"
    );
    // A claim cannot be more open than the entities it connects.
    assert_eq!(
        code(
            &s.kg_assert(
                ana,
                "related_to",
                rome,
                0.5,
                from,
                None,
                "public",
                false,
                t0()
            )
            .await
            .unwrap_err()
        ),
        "kg.scope_too_open"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fact_needs_provenance_and_inferences_are_never_promoted() {
    let (_cl, s) = setup().await;
    let ana = s
        .kg_add_entity("person", "Ana", &[], "workspace", t0())
        .await
        .unwrap();
    let acme = s
        .kg_add_entity("organization", "Acme", &[], "workspace", t0())
        .await
        .unwrap();
    let c = s
        .kg_assert(
            ana,
            "works_at",
            acme,
            0.8,
            t0(),
            None,
            "workspace",
            false,
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(
        code(&s.kg_promote(c, "owner", t0()).await.unwrap_err()),
        "kg.no_provenance"
    );
    assert_eq!(
        code(
            &s.kg_add_source("", &h("x"), "workspace", t0())
                .await
                .unwrap_err()
        ),
        "kg.bad_source"
    );
    assert_eq!(
        code(
            &s.kg_add_source("file:///a", "not-a-hash", "workspace", t0())
                .await
                .unwrap_err()
        ),
        "kg.bad_source"
    );
    let private_src = s
        .kg_add_source("file:///diary", &h("diary"), "private", t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.kg_add_evidence(c, private_src, &h("e"))
                .await
                .unwrap_err()
        ),
        "kg.source_more_private"
    );
    let src = s
        .kg_add_source("file:///contract.pdf", &h("contract"), "workspace", t0())
        .await
        .unwrap();
    s.kg_add_evidence(c, src, &h("Ana works at Acme"))
        .await
        .unwrap();
    assert_eq!(
        code(&s.kg_promote(c, "agent-p", t0()).await.unwrap_err()),
        "owner.only"
    );
    s.kg_promote(c, "owner", t0()).await.unwrap();
    assert_eq!(
        code(&s.kg_promote(c, "owner", t0()).await.unwrap_err()),
        "kg.not_candidate"
    );
    let inf = s
        .kg_assert(
            ana,
            "related_to",
            acme,
            0.4,
            t0(),
            None,
            "workspace",
            true,
            t0(),
        )
        .await
        .unwrap();
    s.kg_add_evidence(inf, src, &h("guess")).await.unwrap();
    assert_eq!(
        code(&s.kg_promote(inf, "owner", t0()).await.unwrap_err()),
        "kg.inference"
    );
    // Retrieval shows the fact by default; the inference only on request, and labelled as such.
    let plain = s
        .kg_expand(&[ana], &["workspace"], 1, 10, false, t0())
        .await
        .unwrap();
    assert_eq!(plain.len(), 1);
    assert!(!plain[0].claim.inferred);
    let with = s
        .kg_expand(&[ana], &["workspace"], 1, 10, true, t0())
        .await
        .unwrap();
    assert_eq!(with.len(), 2);
    assert!(with.iter().any(|e| e.claim.inferred));
    assert!(s.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn history_keeps_superseded_claims_and_contradictions_stay_uncertain() {
    let (_cl, s) = setup().await;
    let ana = s
        .kg_add_entity("person", "Ana", &[], "workspace", t0())
        .await
        .unwrap();
    let acme = s
        .kg_add_entity("organization", "Acme", &[], "workspace", t0())
        .await
        .unwrap();
    let globex = s
        .kg_add_entity("organization", "Globex", &[], "workspace", t0())
        .await
        .unwrap();
    let initech = s
        .kg_add_entity("organization", "Initech", &[], "workspace", t0())
        .await
        .unwrap();
    let src = s
        .kg_add_source("file:///cv.pdf", &h("cv"), "workspace", t0())
        .await
        .unwrap();
    let day = Duration::days(1);

    let a = s
        .kg_assert(
            ana,
            "works_at",
            acme,
            0.9,
            t0(),
            None,
            "workspace",
            false,
            t0(),
        )
        .await
        .unwrap();
    s.kg_add_evidence(a, src, &h("acme")).await.unwrap();
    s.kg_promote(a, "owner", t0()).await.unwrap();
    // She changes job after 100 days: the old claim is closed, not deleted.
    let switch = t0() + 100 * day;
    let b = s
        .kg_supersede(a, globex, switch, 0.9, t0() + 101 * day)
        .await
        .unwrap();
    s.kg_add_evidence(b, src, &h("globex")).await.unwrap();
    s.kg_promote(b, "owner", t0() + 101 * day).await.unwrap();
    let w = ["workspace"];
    let then = s
        .kg_as_of(ana, t0() + 10 * day, t0() + 200 * day, &w)
        .await
        .unwrap();
    assert_eq!(then.len(), 1);
    assert_eq!(
        (then[0].claim_id, then[0].state.as_str()),
        (a, "SUPERSEDED"),
        "history returns the version that held then"
    );
    assert_eq!(then[0].object, acme);
    let now = s
        .kg_as_of(ana, t0() + 150 * day, t0() + 200 * day, &w)
        .await
        .unwrap();
    assert_eq!((now.len(), now[0].claim_id, now[0].object), (1, b, globex));
    // What was *known* on day 50 is different from what is known later: the new claim did not exist yet.
    let known_early = s
        .kg_as_of(ana, t0() + 150 * day, t0() + 50 * day, &w)
        .await
        .unwrap();
    assert!(
        known_early.is_empty(),
        "claim b was recorded on day 101: {known_early:?}"
    );
    assert_eq!(
        code(
            &s.kg_supersede(a, initech, t0() + 120 * day, 0.5, t0())
                .await
                .unwrap_err()
        ),
        "kg.cannot_supersede"
    );

    // Two employers at the same time: both claims become CONTESTED, nothing is overwritten.
    let c = s
        .kg_assert(
            ana,
            "works_at",
            initech,
            0.6,
            t0() + 120 * day,
            None,
            "workspace",
            false,
            t0() + 120 * day,
        )
        .await
        .unwrap();
    s.kg_add_evidence(c, src, &h("initech")).await.unwrap();
    assert_eq!(
        code(&s.kg_promote(c, "owner", t0()).await.unwrap_err()),
        "kg.not_candidate"
    );
    let during = s
        .kg_as_of(ana, t0() + 130 * day, t0() + 200 * day, &w)
        .await
        .unwrap();
    assert_eq!(during.len(), 2);
    assert!(
        during
            .iter()
            .all(|v| v.state == "CONTESTED" && v.contradiction_set.is_some())
    );
    let set = during[0].contradiction_set.unwrap();
    // The owner settles it; the loser is kept as superseded.
    s.kg_resolve(set, b, "owner", t0() + 130 * day)
        .await
        .unwrap();
    let after = s
        .kg_as_of(ana, t0() + 140 * day, t0() + 200 * day, &w)
        .await
        .unwrap();
    assert!(
        after
            .iter()
            .any(|v| v.claim_id == b && v.state == "PROMOTED")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn graph_expansion_is_bounded_and_never_leaks_through_unauthorised_edges() {
    let (_cl, s) = setup().await;
    let ws = |l: &'static str| (l, "organization", "workspace");
    let mut ids = Vec::new();
    for (l, t, sc) in [ws("A"), ws("B"), ws("C"), ws("D"), ws("E")] {
        ids.push(s.kg_add_entity(t, l, &[], sc, t0()).await.unwrap());
    }
    let secret = s
        .kg_add_entity("organization", "Secret", &[], "private", t0())
        .await
        .unwrap();
    let src = s
        .kg_add_source("file:///x", &h("x"), "workspace", t0())
        .await
        .unwrap();
    let psrc = s
        .kg_add_source("file:///y", &h("y"), "private", t0())
        .await
        .unwrap();
    // Chain A-B-C-D-E, plus a private claim between B and X and a private path A -> Secret -> E.
    let link = |a: Uuid, b: Uuid, scope: &'static str, src: Uuid| {
        let s = s.clone();
        async move {
            let c = s
                .kg_assert(a, "related_to", b, 0.9, t0(), None, scope, false, t0())
                .await
                .unwrap();
            s.kg_add_evidence(c, src, &h("e")).await.unwrap();
            s.kg_promote(c, "owner", t0()).await.unwrap();
            c
        }
    };
    for w in ids.windows(2) {
        link(w[0], w[1], "workspace", src).await;
    }
    link(ids[0], secret, "private", psrc).await;
    link(secret, ids[4], "private", psrc).await;
    // A workspace-only reader sees the chain but never the private entity or its edges.
    let seen = s
        .kg_expand(&[ids[0]], &["public", "workspace"], 3, 50, false, t0())
        .await
        .unwrap();
    let labels: Vec<_> = seen
        .iter()
        .flat_map(|e| [e.subject_label.clone(), e.object_label.clone()])
        .collect();
    assert!(!labels.contains(&"Secret".to_owned()), "{labels:?}");
    assert_eq!(seen.len(), 3, "depth 3 from A reaches A-B, B-C, C-D only");
    assert!(seen.iter().all(|e| e.depth <= 3));
    // The traversal cap is enforced even when the caller asks for more.
    let deep = s
        .kg_expand(&[ids[0]], &["workspace"], 99, 50, false, t0())
        .await
        .unwrap();
    assert_eq!(deep.len(), 3);
    // A tight node budget stops the expansion early.
    let tiny = s
        .kg_expand(&[ids[0]], &["workspace"], 3, 2, false, t0())
        .await
        .unwrap();
    assert!(tiny.len() < 3, "{}", tiny.len());
    // The owner scope does see the private part.
    let all = s
        .kg_expand(
            &[ids[0]],
            &["public", "workspace", "memory", "private"],
            1,
            50,
            false,
            t0(),
        )
        .await
        .unwrap();
    assert!(all.iter().any(|e| e.object_label == "Secret"));
    // A seed the reader may not see yields nothing.
    assert!(
        s.kg_expand(&[secret], &["workspace"], 3, 50, false, t0())
            .await
            .unwrap()
            .is_empty()
    );
}

async fn succeeded_run(s: &Store) -> Uuid {
    let run = s.create_run("owner", t0()).await.unwrap();
    s.add_task(run, "work", 1, t0()).await.unwrap();
    let a = s
        .claim_task("w", Duration::seconds(30), t0())
        .await
        .unwrap()
        .unwrap();
    s.complete_attempt(
        a.attempt_id,
        a.fencing_token,
        AttemptOutcome::Succeeded,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        s.run_state(run).await.unwrap().as_deref(),
        Some("SUCCEEDED")
    );
    run
}

fn good_cases() -> Vec<Case> {
    let mk = |b, k| Case {
        baseline_ok: b,
        candidate_ok: k,
        security_ok: true,
    };
    vec![
        mk(true, true),
        mk(true, true),
        mk(true, true),
        mk(false, true),
        mk(false, false),
    ]
}

async fn ready_tool(
    s: &Store,
    name: &str,
    code_text: &str,
    deps: &[(&str, i32)],
    run: Uuid,
) -> i32 {
    let p = Proposal {
        name,
        kind: "tool",
        summary: "adds numbers",
        prerequisites: "none",
        limits: "integers only",
        permissions: &["fs.read"],
        code: Some(code_text),
        deps,
    };
    let v = s
        .cap_propose(
            &p,
            &[Source::Run(run), Source::Feedback("owner liked it")],
            "agent-p",
            t0(),
        )
        .await
        .unwrap();
    assert!(s.cap_scan(name, v, t0()).await.unwrap().is_empty());
    s.cap_record_tests(name, v, 4, 0, t0()).await.unwrap();
    for (i, c) in good_cases().into_iter().enumerate() {
        s.cap_record_case(name, v, &format!("case{i}"), c)
            .await
            .unwrap();
    }
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_run_cannot_become_a_capability_and_generated_code_stays_inert_until_approved() {
    let (_cl, s) = setup().await;
    let failed = s.create_run("owner", t0()).await.unwrap();
    s.add_task(failed, "work", 1, t0()).await.unwrap();
    let a = s
        .claim_task("w", Duration::seconds(30), t0())
        .await
        .unwrap()
        .unwrap();
    s.complete_attempt(
        a.attempt_id,
        a.fencing_token,
        AttemptOutcome::PermanentFailure,
        t0(),
    )
    .await
    .unwrap();
    let proc_ = |name| Proposal {
        name,
        kind: "procedure",
        summary: "tidy notes",
        prerequisites: "",
        limits: "",
        permissions: &[],
        code: None,
        deps: &[],
    };
    assert_eq!(
        code(
            &s.cap_propose(
                &proc_("tidy.notes"),
                &[Source::Run(failed)],
                "agent-p",
                t0()
            )
            .await
            .unwrap_err()
        ),
        "cap.source_not_verified"
    );
    assert_eq!(
        code(
            &s.cap_propose(
                &proc_("tidy.notes"),
                &[Source::Run(Uuid::new_v4())],
                "agent-p",
                t0()
            )
            .await
            .unwrap_err()
        ),
        "cap.source_not_verified"
    );
    assert_eq!(
        code(
            &s.cap_propose(&proc_("tidy.notes"), &[], "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "cap.no_provenance"
    );
    assert_eq!(
        s.cap_state("tidy.notes", 1).await.unwrap(),
        None,
        "nothing was stored"
    );

    let ok = succeeded_run(&s).await;
    let v = s
        .cap_propose(
            &proc_("tidy.notes"),
            &[Source::Run(ok), Source::Feedback("liked")],
            "agent-p",
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(
        s.cap_sources("tidy.notes", v).await.unwrap().len(),
        2,
        "provenance is kept"
    );
    assert_eq!(
        s.cap_state("tidy.notes", v).await.unwrap(),
        Some(CapState::Proposed)
    );
    assert_eq!(
        code(
            &s.cap_activate("tidy.notes", v, "owner", t0())
                .await
                .unwrap_err()
        ),
        "cap.not_approved"
    );
    assert_eq!(
        code(
            &s.cap_approve("tidy.notes", v, "owner", t0())
                .await
                .unwrap_err()
        ),
        "cap.tests_required"
    );

    // Generated code: the scan blocks secrets and dangerous constructs before anything else.
    let evil = Proposal {
        name: "evil.tool",
        kind: "tool",
        summary: "s",
        prerequisites: "",
        limits: "",
        permissions: &[],
        code: Some(
            "use std::process::Command; Command::new(\"sh\"); let k=\"nvapi-AbCdEfGhIjKlMnOpQrStUvWx\";",
        ),
        deps: &[],
    };
    let ev = s
        .cap_propose(&evil, &[Source::Run(ok)], "agent-p", t0())
        .await
        .unwrap();
    let findings = s.cap_scan("evil.tool", ev, t0()).await.unwrap();
    assert!(
        findings.iter().any(|f| f.starts_with("secret:"))
            && findings.contains(&"forbidden:process_spawn".to_owned()),
        "{findings:?}"
    );
    s.cap_record_tests("evil.tool", ev, 3, 0, t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.cap_approve("evil.tool", ev, "owner", t0())
                .await
                .unwrap_err()
        ),
        "cap.scan_required"
    );
    assert!(
        s.cap_active_code("evil.tool").await.unwrap().is_none(),
        "unapproved code is never served for execution"
    );

    // The good path: only an owner approves and promotes; an agent cannot.
    let v = ready_tool(
        &s,
        "adder",
        "fn add(a: i64, b: i64) -> i64 { a + b }",
        &[],
        ok,
    )
    .await;
    assert_eq!(
        code(
            &s.cap_approve("adder", v, "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    assert!(s.cap_active_code("adder").await.unwrap().is_none());
    let att = s.cap_approve("adder", v, "owner", t0()).await.unwrap();
    assert_eq!(att.len(), 64);
    assert!(
        s.cap_active_code("adder").await.unwrap().is_none(),
        "approved is not active"
    );
    s.cap_activate("adder", v, "owner", t0()).await.unwrap();
    assert_eq!(s.cap_active_code("adder").await.unwrap().unwrap().0, v);
    assert!(s.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn versions_track_dependencies_and_rollback_and_a_revoked_dependency_blocks_activation() {
    let (_cl, s) = setup().await;
    let run = succeeded_run(&s).await;
    // base v1 active.
    let b1 = ready_tool(&s, "base", "fn f() {}", &[], run).await;
    s.cap_approve("base", b1, "owner", t0()).await.unwrap();
    s.cap_activate("base", b1, "owner", t0()).await.unwrap();
    // top needs base >= 2: not satisfiable yet.
    let t1 = ready_tool(&s, "top", "fn g() {}", &[("base", 2)], run).await;
    s.cap_approve("top", t1, "owner", t0()).await.unwrap();
    assert_eq!(
        code(&s.cap_activate("top", t1, "owner", t0()).await.unwrap_err()),
        "cap.dependency",
        "incompatible dependency"
    );
    // base v2 replaces v1; v1 becomes the rollback target.
    let b2 = ready_tool(&s, "base", "fn f() { /* v2 */ }", &[], run).await;
    s.cap_approve("base", b2, "owner", t0()).await.unwrap();
    s.cap_activate("base", b2, "owner", t0()).await.unwrap();
    assert_eq!(
        s.cap_state("base", b1).await.unwrap(),
        Some(CapState::Superseded)
    );
    s.cap_activate("top", t1, "owner", t0()).await.unwrap();
    // Revoking the dependency revokes the active dependant, so nothing runs on it; a fresh activation is refused.
    assert_eq!(s.cap_revoke("base", b2, "owner", t0()).await.unwrap(), 2);
    assert_eq!(
        s.cap_state("top", t1).await.unwrap(),
        Some(CapState::Revoked)
    );
    let t2 = ready_tool(&s, "top", "fn g() { /* v2 */ }", &[("base", 2)], run).await;
    s.cap_approve("top", t2, "owner", t0()).await.unwrap();
    assert_eq!(
        code(&s.cap_activate("top", t2, "owner", t0()).await.unwrap_err()),
        "cap.dependency",
        "revoked dependency"
    );
    // Rollback: base is gone (revoked), so there is nothing active to roll back; but a healthy chain can.
    assert_eq!(
        code(&s.cap_rollback("base", "owner", t0()).await.unwrap_err()),
        "cap.not_active"
    );
    let c1 = ready_tool(&s, "solo", "fn a() {}", &[], run).await;
    s.cap_approve("solo", c1, "owner", t0()).await.unwrap();
    s.cap_activate("solo", c1, "owner", t0()).await.unwrap();
    let c2 = ready_tool(&s, "solo", "fn b() {}", &[], run).await;
    s.cap_approve("solo", c2, "owner", t0()).await.unwrap();
    s.cap_activate("solo", c2, "owner", t0()).await.unwrap();
    assert_eq!(s.cap_rollback("solo", "owner", t0()).await.unwrap(), c1);
    assert_eq!(s.cap_active_code("solo").await.unwrap().unwrap().0, c1);
    assert_eq!(
        code(&s.cap_rollback("solo", "agent-p", t0()).await.unwrap_err()),
        "owner.only"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_regression_or_security_failure_blocks_promotion() {
    let (_cl, s) = setup().await;
    let run = succeeded_run(&s).await;
    let v = ready_tool(&s, "cand", "fn f() {}", &[], run).await;
    s.cap_approve("cand", v, "owner", t0()).await.unwrap();
    // A regression: the baseline passed this case and the candidate fails it.
    s.cap_record_case(
        "cand",
        v,
        "case0",
        Case {
            baseline_ok: true,
            candidate_ok: false,
            security_ok: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        code(&s.cap_activate("cand", v, "owner", t0()).await.unwrap_err()),
        "cap.regression"
    );
    // A security failure beats everything else.
    s.cap_record_case(
        "cand",
        v,
        "case0",
        Case {
            baseline_ok: true,
            candidate_ok: true,
            security_ok: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        code(&s.cap_activate("cand", v, "owner", t0()).await.unwrap_err()),
        "cap.security_failure"
    );
    assert_ne!(
        s.cap_state("cand", v).await.unwrap(),
        Some(CapState::Active)
    );
    // Fixed: promotion goes through, and only the owner may do it.
    s.cap_record_case(
        "cand",
        v,
        "case0",
        Case {
            baseline_ok: true,
            candidate_ok: true,
            security_ok: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        code(
            &s.cap_activate("cand", v, "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    s.cap_activate("cand", v, "owner", t0()).await.unwrap();
    assert_eq!(
        s.cap_state("cand", v).await.unwrap(),
        Some(CapState::Active)
    );
}
