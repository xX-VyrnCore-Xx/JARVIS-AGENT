//! M08 against a real PostgreSQL: registry approval, permission intersection, shared budget,
//! governance, lineage and restart recovery (REQ-CAT-001/002, REQ-AGT-001..005, REQ-GOV-001..004).
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)]

use jarvis_domain::Scope;
use jarvis_domain::agent::{AgentManifest, Limits, Registry, RunState, Verdict};
use jarvis_store::{PrincipalKind, Store, StoreError};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};

const CAT: &[&str] = &["fs.read", "fs.list", "fs.write"];

fn t0() -> OffsetDateTime {
    OffsetDateTime::parse(
        "2026-12-15T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

fn manifest(id: &str, version: u32, tools: &[&str]) -> AgentManifest {
    AgentManifest {
        id: id.into(),
        version,
        purpose: format!("{id} test agent"),
        tools: tools.iter().map(|t| (*t).to_owned()).collect(),
        data_scopes: vec!["workspace".into()],
        model: "remote_ok".into(),
        limits: Limits {
            tokens: 1000,
            tool_calls: 20,
            nim_attempts: 10,
            seconds: 600,
        },
        supervisor: "owner".into(),
    }
}

fn code(e: &StoreError) -> &'static str {
    match e {
        StoreError::Rejected(d) => d.code,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

async fn setup() -> (Cluster, Store) {
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 16).unwrap();
    s.migrate().await.unwrap();
    s.register_principal("owner", PrincipalKind::OwnerDevice, t0())
        .await
        .unwrap();
    s.register_principal("agent-p", PrincipalKind::Agent, t0())
        .await
        .unwrap();
    (cl, s)
}

async fn approve(s: &Store, id: &str, v: u32, tools: &[&str]) {
    let d = s
        .propose_agent(&manifest(id, v, tools), CAT, "owner", t0())
        .await
        .unwrap();
    s.decide_agent(id, v, &d, true, "owner", t0())
        .await
        .unwrap();
}

fn limits(t: u64, k: u64, n: u64) -> Limits {
    Limits {
        tokens: t,
        tool_calls: k,
        nim_attempts: n,
        seconds: 600,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_stays_inactive_until_the_owner_approves_exactly_its_manifest() {
    let (_cl, s) = setup().await;
    // Incompatible manifests never reach the registry.
    let mut bad = manifest("worker", 1, &["shell.exec"]);
    assert_eq!(
        code(&s.propose_agent(&bad, CAT, "owner", t0()).await.unwrap_err()),
        "agent.manifest_invalid"
    );
    bad.tools = vec!["fs.read".into()];
    bad.limits.tokens = 0;
    assert_eq!(
        code(&s.propose_agent(&bad, CAT, "owner", t0()).await.unwrap_err()),
        "agent.manifest_invalid"
    );

    let m = manifest("worker", 1, &["fs.read", "fs.list"]);
    let digest = s.propose_agent(&m, CAT, "owner", t0()).await.unwrap();
    assert_eq!(
        s.agent_registry_state("worker", 1).await.unwrap(),
        Some(Registry::Proposed)
    );
    assert_eq!(
        code(&s.propose_agent(&m, CAT, "owner", t0()).await.unwrap_err()),
        "agent.version_exists"
    );

    // Proposed means inactive: no run can start.
    let scope = Scope::new(["fs.read"], "notes");
    let start = |s: &Store, v: u32| {
        let s = s.clone();
        let scope = scope.clone();
        async move {
            s.start_agent_run(
                "worker",
                v,
                "agent-p",
                &scope,
                limits(100, 5, 5),
                Duration::minutes(5),
                t0(),
            )
            .await
        }
    };
    assert_eq!(code(&start(&s, 1).await.unwrap_err()), "agent.inactive");

    // An agent principal (or an unknown one) can never decide; a wrong digest approves nothing.
    assert_eq!(
        code(
            &s.decide_agent("worker", 1, &digest, true, "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "agent.owner_only"
    );
    assert_eq!(
        code(
            &s.decide_agent("worker", 1, "deadbeef", true, "owner", t0())
                .await
                .unwrap_err()
        ),
        "agent.not_pending"
    );
    assert_eq!(
        s.agent_registry_state("worker", 1).await.unwrap(),
        Some(Registry::Proposed)
    );
    s.decide_agent("worker", 1, &digest, true, "owner", t0())
        .await
        .unwrap();
    assert!(start(&s, 1).await.is_ok());

    // A new version needs its own approval, and a scope beyond the manifest is refused.
    s.propose_agent(
        &manifest("worker", 2, &["fs.read", "fs.list", "fs.write"]),
        CAT,
        "owner",
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(code(&start(&s, 2).await.unwrap_err()), "agent.inactive");
    let wide = Scope::new(["fs.write"], "notes");
    let e = s
        .start_agent_run(
            "worker",
            1,
            "agent-p",
            &wide,
            limits(100, 5, 5),
            Duration::minutes(5),
            t0(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), "agent.scope_exceeds_manifest");
    assert!(s.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn children_get_the_intersection_a_bounded_tree_and_recursion_terminates() {
    let (_cl, s) = setup().await;
    approve(&s, "boss", 1, &["fs.read", "fs.list", "fs.write"]).await;
    approve(&s, "helper", 1, &["fs.read", "fs.list", "fs.write"]).await;
    let root = s
        .start_agent_run(
            "boss",
            1,
            "agent-p",
            &Scope::new(["fs.read", "fs.list"], "notes"),
            limits(1000, 50, 20),
            Duration::minutes(10),
            t0(),
        )
        .await
        .unwrap();

    // The child asks for more than the parent has: it gets only the overlap.
    let child = s
        .spawn_child(
            root,
            "helper",
            1,
            &Scope::new(["fs.read", "fs.write"], "notes/projects"),
            Some(Duration::hours(2)),
            t0(),
        )
        .await
        .unwrap();
    let rows = s.agent_lineage(root).await.unwrap();
    let c = rows.iter().find(|r| r.run_id == child).unwrap();
    assert_eq!((c.depth, c.parent), (1, Some(root)));
    // Nothing the parent cannot reach is reachable: a grandchild asking for the denied resource gets nothing.
    let denied = s
        .spawn_child(
            child,
            "helper",
            1,
            &Scope::new(["fs.read"], "secrets"),
            None,
            t0(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&denied), "agent.no_permission");
    let write_only = s
        .spawn_child(
            child,
            "helper",
            1,
            &Scope::new(["fs.write"], "notes/projects"),
            None,
            t0(),
        )
        .await
        .unwrap_err();
    assert_eq!(
        code(&write_only),
        "agent.no_permission",
        "the write the parent never had cannot be handed down"
    );

    // The child cannot outlive its parent: past the parent's deadline nothing can start.
    let late = s
        .spawn_child(
            root,
            "helper",
            1,
            &Scope::new(["fs.read"], "notes"),
            None,
            t0() + Duration::minutes(11),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&late), "agent.deadline");

    // Fan-out of four live children per run, depth three.
    let ok = Scope::new(["fs.read"], "notes");
    for _ in 0..3 {
        s.spawn_child(root, "helper", 1, &ok, None, t0())
            .await
            .unwrap();
    }
    assert_eq!(
        code(
            &s.spawn_child(root, "helper", 1, &ok, None, t0())
                .await
                .unwrap_err()
        ),
        "agent.fan_out"
    );
    let mut cur = child;
    let mut deepest = 1;
    loop {
        match s.spawn_child(cur, "helper", 1, &ok, None, t0()).await {
            Ok(n) => {
                cur = n;
                deepest += 1;
            }
            Err(e) => {
                assert_eq!(code(&e), "agent.depth");
                break;
            }
        }
        assert!(deepest <= 3, "recursion must stop");
    }
    assert_eq!(deepest, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn parallel_children_cannot_exceed_the_shared_budget() {
    let (_cl, s) = setup().await;
    approve(&s, "boss", 1, &["fs.read"]).await;
    let root = s
        .start_agent_run(
            "boss",
            1,
            "agent-p",
            &Scope::new(["fs.read"], "notes"),
            limits(1000, 20, 10),
            Duration::minutes(10),
            t0(),
        )
        .await
        .unwrap();
    let mut kids = Vec::new();
    for _ in 0..4 {
        kids.push(
            s.spawn_child(
                root,
                "boss",
                1,
                &Scope::new(["fs.read"], "notes"),
                None,
                t0(),
            )
            .await
            .unwrap(),
        );
    }
    // 40 concurrent reservations of 100 tokens against a 1000-token tree budget: exactly 10 win.
    let mut tasks = Vec::new();
    for i in 0..40 {
        let (s, k) = (s.clone(), kids[i % 4]);
        tasks.push(tokio::spawn(async move {
            s.reserve_agent_budget(k, 100, 1, 0, t0()).await.is_ok()
        }));
    }
    let mut won = 0;
    for t in tasks {
        won += usize::from(t.await.unwrap());
    }
    assert_eq!(won, 10);
    let (tokens, tools, nim) = s.agent_budget_used(root).await.unwrap();
    assert_eq!((tokens, tools, nim), (1000, 10, 0));
    let e = s
        .reserve_agent_budget(kids[0], 1, 0, 0, t0())
        .await
        .unwrap_err();
    assert_eq!(code(&e), "agent.budget_exhausted");
    assert_eq!(
        s.agent_budget_used(root).await.unwrap().0,
        1000,
        "a refused reservation changes nothing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn governance_pauses_loops_quarantines_unauthorized_asks_and_audits_both() {
    let (_cl, s) = setup().await;
    approve(&s, "boss", 1, &["fs.read"]).await;
    let sc = Scope::new(["fs.read"], "notes");
    let mk = |s: &Store| {
        let (s, sc) = (s.clone(), sc.clone());
        async move {
            let r = s
                .start_agent_run(
                    "boss",
                    1,
                    "agent-p",
                    &sc,
                    limits(1000, 20, 10),
                    Duration::minutes(10),
                    t0(),
                )
                .await
                .unwrap();
            s.transition_agent_run(r, RunState::Ready, "core", "", t0())
                .await
                .unwrap();
            s.transition_agent_run(r, RunState::Running, "core", "", t0())
                .await
                .unwrap();
            r
        }
    };
    // Loop fixture: the same action three times pauses the run.
    let r = mk(&s).await;
    assert_eq!(
        s.record_agent_step(r, "read:a", true, true, Some("m1"), "allow", "ok", t0())
            .await
            .unwrap(),
        Verdict::Continue
    );
    assert_eq!(
        s.record_agent_step(r, "read:a", true, true, None, "allow", "", t0())
            .await
            .unwrap(),
        Verdict::Continue
    );
    let v = s
        .record_agent_step(r, "read:a", true, true, None, "allow", "", t0())
        .await
        .unwrap();
    assert_eq!(v, Verdict::Pause("looping on the same action"));
    assert_eq!(s.agent_run_state(r).await.unwrap(), Some(RunState::Waiting));
    // A paused run cannot be pushed along by the agent: only the allowed transitions exist.
    assert_eq!(
        code(
            &s.transition_agent_run(r, RunState::Succeeded, "agent", "", t0())
                .await
                .unwrap_err()
        ),
        "agent.bad_transition"
    );

    // Unauthorized requests quarantine the whole tree.
    let r2 = mk(&s).await;
    let child = s.spawn_child(r2, "boss", 1, &sc, None, t0()).await.unwrap();
    s.record_agent_step(
        r2,
        "write:x",
        false,
        false,
        None,
        "deny",
        "wanted fs.write",
        t0(),
    )
    .await
    .unwrap();
    let v = s
        .record_agent_step(r2, "write:y", false, false, None, "deny", "", t0())
        .await
        .unwrap();
    assert!(matches!(v, Verdict::Quarantine(_)));
    assert_eq!(
        s.agent_run_state(r2).await.unwrap(),
        Some(RunState::Cancelled)
    );
    assert_eq!(
        s.agent_run_state(child).await.unwrap(),
        Some(RunState::Cancelled)
    );
    assert_eq!(
        code(
            &s.record_agent_step(r2, "again", true, true, None, "", "", t0())
                .await
                .unwrap_err()
        ),
        "agent.not_live"
    );
    assert!(s.verify_audit(None).await.is_ok());
    let (db, conn) = _cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let audited: Vec<String> = db
        .query("select action from security.audit_log where action in ('agent.paused','agent.quarantined') order by seq", &[])
        .await
        .unwrap()
        .iter()
        .map(|x| x.get(0))
        .collect();
    assert_eq!(audited, ["agent.paused", "agent.quarantined"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn states_are_audited_conflicts_are_caught_and_lineage_is_traceable_without_secrets() {
    let (cl, s) = setup().await;
    approve(&s, "boss", 1, &["fs.read", "fs.write"]).await;
    let sc = Scope::new(["fs.read", "fs.write"], "notes");
    let root = s
        .start_agent_run(
            "boss",
            1,
            "agent-p",
            &sc,
            limits(1000, 20, 10),
            Duration::minutes(10),
            t0(),
        )
        .await
        .unwrap();
    let a = s
        .spawn_child(root, "boss", 1, &sc, None, t0())
        .await
        .unwrap();
    let b = s
        .spawn_child(root, "boss", 1, &sc, None, t0())
        .await
        .unwrap();
    for r in [root, a, b] {
        s.transition_agent_run(r, RunState::Ready, "core", "", t0())
            .await
            .unwrap();
        s.transition_agent_run(r, RunState::Running, "core", "", t0())
            .await
            .unwrap();
    }
    // Two agents read revision 0 of the same resource: one wins, the other is told, nothing is overwritten.
    let first = s
        .claim_agent_resource(a, "notes/plan.md", 0, t0())
        .await
        .unwrap();
    assert_eq!(first, 1);
    assert_eq!(
        code(
            &s.claim_agent_resource(b, "notes/plan.md", 0, t0())
                .await
                .unwrap_err()
        ),
        "agent.resource_conflict"
    );
    assert_eq!(
        s.claim_agent_resource(b, "notes/plan.md", first, t0())
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        code(
            &s.claim_agent_resource(a, "notes/plan.md", first, t0())
                .await
                .unwrap_err()
        ),
        "agent.resource_conflict"
    );

    // Typed results travel through the orchestrator; a secret in them is redacted at rest.
    s.submit_agent_result(
        a,
        "summary",
        "notes/plan.md",
        "done; key was nvapi-AbCdEfGhIjKlMnOpQrStUv",
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        code(
            &s.submit_agent_result(a, "shell_output", "", "x", t0())
                .await
                .unwrap_err()
        ),
        "agent.result_invalid"
    );
    s.record_agent_step(
        a,
        "fs.read:plan",
        true,
        true,
        Some("nim-model-1"),
        "allow:tool.fs.read",
        "password=hunter2hunter2 seen",
        t0(),
    )
    .await
    .unwrap();
    s.transition_agent_run(a, RunState::Succeeded, "agent", "verified", t0())
        .await
        .unwrap();
    s.transition_agent_run(b, RunState::Failed, "agent", "gave up", t0())
        .await
        .unwrap();
    s.transition_agent_run(root, RunState::Succeeded, "core", "children done", t0())
        .await
        .unwrap();

    let results = s.child_results(root).await.unwrap();
    assert_eq!(results.len(), 1);
    assert!(
        results[0].3.contains("done;") && !results[0].3.contains("nvapi-"),
        "{:?}",
        results[0]
    );
    let lineage = s.agent_lineage(root).await.unwrap();
    assert_eq!(lineage.len(), 3);
    assert_eq!(lineage[0].run_id, root);
    assert_eq!(lineage.iter().filter(|r| r.parent == Some(root)).count(), 2);
    let steps = s.agent_steps(a).await.unwrap();
    assert_eq!(steps[0].model_id.as_deref(), Some("nim-model-1"));
    assert_eq!(steps[0].decision, "allow:tool.fs.read");
    assert!(!steps[0].detail.contains("hunter2"), "{}", steps[0].detail);
    // Every transition is on record, in order, with who did it.
    let ev: Vec<_> = s
        .agent_events(a)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.1)
        .collect();
    assert_eq!(ev, ["CREATED", "READY", "RUNNING", "SUCCEEDED"]);
    assert_eq!(
        code(
            &s.transition_agent_run(a, RunState::Running, "agent", "", t0())
                .await
                .unwrap_err()
        ),
        "agent.bad_transition"
    );
    // The whole story reaches the audit chain without any secret.
    let (db, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let blob: String = db
        .query_one(
            "select string_agg(actor || action || subject || outcome, ' ') from security.audit_log",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(
        blob.contains("agent.run.succeeded")
            && !blob.contains("nvapi-")
            && !blob.contains("hunter2")
    );
    let events: String = db
        .query_one("select string_agg(detail, ' ') from core.agent_event", &[])
        .await
        .unwrap()
        .get(0);
    assert!(!events.contains("hunter2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn durable_runs_survive_a_restart_but_a_revoked_agent_is_never_resurrected() {
    let (cl, s) = setup().await;
    approve(&s, "keeper", 1, &["fs.read"]).await;
    approve(&s, "doomed", 1, &["fs.read"]).await;
    let sc = Scope::new(["fs.read"], "notes");
    let keep = s
        .start_agent_run(
            "keeper",
            1,
            "agent-p",
            &sc,
            limits(100, 5, 5),
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap();
    let doom = s
        .start_agent_run(
            "doomed",
            1,
            "agent-p",
            &sc,
            limits(100, 5, 5),
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap();
    let expiring = s
        .start_agent_run(
            "keeper",
            1,
            "agent-p",
            &sc,
            limits(100, 5, 5),
            Duration::minutes(1),
            t0(),
        )
        .await
        .unwrap();
    for r in [keep, doom, expiring] {
        s.transition_agent_run(r, RunState::Ready, "core", "", t0())
            .await
            .unwrap();
        s.transition_agent_run(r, RunState::Running, "core", "", t0())
            .await
            .unwrap();
    }
    // A non-owner cannot revoke; the owner can, and the revoked agent's live runs stop at once.
    assert_eq!(
        code(
            &s.revoke_agent("doomed", 1, "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "agent.owner_only"
    );
    assert_eq!(s.revoke_agent("doomed", 1, "owner", t0()).await.unwrap(), 1);
    assert_eq!(
        s.agent_run_state(doom).await.unwrap(),
        Some(RunState::Cancelled)
    );
    assert_eq!(
        code(
            &s.transition_agent_run(doom, RunState::Running, "x", "", t0())
                .await
                .unwrap_err()
        ),
        "agent.bad_transition"
    );

    // A fresh connection to the same database is a restart as far as durable state goes.
    drop(s);
    let s2 = Store::connect(&cl.config(), 4).unwrap();
    assert_eq!(
        s2.agent_run_state(keep).await.unwrap(),
        Some(RunState::Running)
    );
    let (kept, cancelled) = s2
        .recover_agent_runs(t0() + Duration::minutes(5))
        .await
        .unwrap();
    assert_eq!(
        (kept, cancelled),
        (1, 1),
        "the unexpired run is kept, the expired one is cancelled, nothing is resurrected"
    );
    assert_eq!(
        s2.agent_run_state(keep).await.unwrap(),
        Some(RunState::Running)
    );
    assert_eq!(
        s2.agent_run_state(expiring).await.unwrap(),
        Some(RunState::Cancelled)
    );
    assert_eq!(
        code(
            &s2.start_agent_run(
                "doomed",
                1,
                "agent-p",
                &sc,
                limits(100, 5, 5),
                Duration::hours(1),
                t0()
            )
            .await
            .unwrap_err()
        ),
        "agent.inactive"
    );
    // And an agent principal cannot reach the policy store: default deny applies to it like to anyone.
    assert!(
        !s2.authorize("agent-p", "policy.write")
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(
        !s2.authorize("agent-p", "agent.approve")
            .await
            .unwrap()
            .is_allowed()
    );
}
