//! Alerts, incident queue and gauges against a real PostgreSQL (REQ-OBS-002, OBS-004, INC-001, INC-004).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_store::{AlertKind, Closure, PrincipalKind, Severity, Store};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};

fn t0() -> OffsetDateTime {
    OffsetDateTime::parse(
        "2026-12-15T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

async fn setup() -> (Cluster, Store) {
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 8).unwrap();
    s.migrate().await.unwrap();
    s.register_principal("owner", PrincipalKind::OwnerDevice, t0())
        .await
        .unwrap();
    s.register_principal("svc", PrincipalKind::Service, t0())
        .await
        .unwrap();
    (cl, s)
}

fn code(e: &jarvis_store::StoreError) -> &'static str {
    match e {
        jarvis_store::StoreError::Rejected(d) => d.code,
        o => panic!("{o:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_failures_trigger_one_alert_and_renotify_only_after_the_cooldown() {
    let (_cl, s) = setup().await;
    let cd = Duration::minutes(10);
    let first = s
        .raise_alert(
            "worker.failure",
            Severity::Warning,
            "worker-1:fail",
            "worker failed",
            cd,
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(
        (first.kind, first.occurrences, first.incident),
        (AlertKind::New, 1, None)
    );
    let mut ids = vec![first.alert_id];
    for i in 1..=5 {
        let r = s
            .raise_alert(
                "worker.failure",
                Severity::Warning,
                "worker-1:fail",
                "worker failed",
                cd,
                t0() + Duration::seconds(i),
            )
            .await
            .unwrap();
        assert_eq!(r.kind, AlertKind::Duplicate);
        ids.push(r.alert_id);
    }
    assert!(
        ids.iter().all(|i| *i == first.alert_id),
        "one deduplicated alert"
    );
    let again = s
        .raise_alert(
            "worker.failure",
            Severity::Warning,
            "worker-1:fail",
            "worker failed",
            cd,
            t0() + Duration::minutes(11),
        )
        .await
        .unwrap();
    assert_eq!((again.kind, again.occurrences), (AlertKind::Renotify, 7));
    // A different key is a different alert.
    let other = s
        .raise_alert(
            "worker.failure",
            Severity::Warning,
            "worker-2:fail",
            "x",
            cd,
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(other.kind, AlertKind::New);
    assert_eq!(s.queue_metrics(t0()).await.unwrap().open_alerts, Some(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_identical_alerts_collapse_to_one() {
    let (_cl, s) = setup().await;
    let mut hs = Vec::new();
    for _ in 0..6 {
        let s = s.clone();
        hs.push(tokio::spawn(async move {
            s.raise_alert(
                "k",
                Severity::Critical,
                "same",
                "boom",
                Duration::hours(1),
                t0(),
            )
            .await
            .unwrap()
        }));
    }
    let mut news = 0;
    let mut incidents = 0;
    for h in hs {
        let r = h.await.unwrap();
        news += usize::from(r.kind == AlertKind::New);
        incidents += usize::from(r.incident.is_some());
    }
    assert_eq!((news, incidents), (1, 1));
    assert_eq!(s.incident_queue().await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_critical_alert_opens_an_incident_deterministically_and_closure_needs_evidence_and_signoff()
 {
    let (_cl, s) = setup().await;
    let a = s
        .raise_alert(
            "integrity.audit",
            Severity::Critical,
            "audit-chain",
            "audit chain mismatch",
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap();
    let inc = a.incident.expect("critical alert opens an incident");
    let q = s.incident_queue().await.unwrap();
    assert_eq!(
        (q.len(), q[0].state.as_str(), q[0].incident_id),
        (1, "OPEN", inc)
    );
    assert_eq!(s.incident_timeline(inc).await.unwrap()[0].0, "opened");
    // Not closable before containment, nor without evidence, nor signed by a non-owner.
    let ok = Closure {
        root_cause: "bug",
        residual_risk: "low",
        remediation_evidence: "test T-1 green",
        signed_off_by: "owner",
    };
    assert_eq!(
        code(&s.close_incident(inc, &ok, t0()).await.unwrap_err()),
        "incident.not_contained"
    );
    s.mark_contained(inc, "suspend=true", t0()).await.unwrap();
    assert_eq!(
        code(&s.mark_contained(inc, "again", t0()).await.unwrap_err()),
        "incident.not_open"
    );
    for bad in [
        Closure {
            remediation_evidence: "  ",
            ..ok.clone()
        },
        Closure {
            root_cause: "",
            ..ok.clone()
        },
        Closure {
            residual_risk: "",
            ..ok.clone()
        },
    ] {
        assert_eq!(
            code(&s.close_incident(inc, &bad, t0()).await.unwrap_err()),
            "incident.closure_incomplete"
        );
    }
    let by_service = Closure {
        signed_off_by: "svc",
        ..ok.clone()
    };
    assert_eq!(
        code(&s.close_incident(inc, &by_service, t0()).await.unwrap_err()),
        "incident.signoff_invalid"
    );
    s.close_incident(inc, &ok, t0() + Duration::hours(1))
        .await
        .unwrap();
    assert!(s.incident_queue().await.unwrap().is_empty());
    let kinds: Vec<String> = s
        .incident_timeline(inc)
        .await
        .unwrap()
        .into_iter()
        .map(|x| x.0)
        .collect();
    assert_eq!(kinds, ["opened", "contained", "closed"]);
    // The alert is resolved, so the same condition raises a new incident later.
    let again = s
        .raise_alert(
            "integrity.audit",
            Severity::Critical,
            "audit-chain",
            "again",
            Duration::hours(1),
            t0() + Duration::hours(2),
        )
        .await
        .unwrap();
    assert!(again.incident.is_some());
    assert!(s.verify_audit(None).await.unwrap().records >= 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn gauges_report_real_values_and_unknown_when_there_is_no_sample() {
    let (_cl, s) = setup().await;
    let empty = s.queue_metrics(t0()).await.unwrap();
    assert_eq!(empty.ready, Some(0));
    assert_eq!(
        empty.oldest_ready_age_seconds, None,
        "an empty queue has no age, not zero"
    );
    let run = s.create_run("owner", t0()).await.unwrap();
    s.add_task(run, "k", 3, t0()).await.unwrap();
    let m = s.queue_metrics(t0() + Duration::seconds(42)).await.unwrap();
    assert_eq!(m.ready, Some(1));
    let age = m.oldest_ready_age_seconds.unwrap();
    assert!((age - 42.0).abs() < 0.001, "age {age}");
    // Storage unreachable: the call errors and the Core reports every gauge unknown.
    assert_eq!(jarvis_store::QueueMetrics::unknown().ready, None);
}
