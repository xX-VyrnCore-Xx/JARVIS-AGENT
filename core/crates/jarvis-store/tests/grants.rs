//! Capabilities and approvals against a real PostgreSQL (REQ-IAM-003, REQ-IAM-004).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_domain::{Decision, Effect, Scope};
use jarvis_store::{ApprovalToken, CapDecision, Origin, OriginRule, PrincipalKind, Store};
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
    for p in ["owner", "agent", "sub", "mallory"] {
        s.register_principal(p, PrincipalKind::Service, t0())
            .await
            .unwrap();
    }
    for p in ["agent", "sub", "mallory"] {
        for a in ["fs.read", "fs.write"] {
            s.add_rule(p, a, Effect::Allow, t0()).await.unwrap();
        }
    }
    (cl, s)
}

fn code(e: &jarvis_store::StoreError) -> &'static str {
    match e {
        jarvis_store::StoreError::Rejected(d) => d.code,
        o => panic!("{o:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn capability_checks_are_cross_scope_safe_and_expire() {
    let (_cl, s) = setup().await;
    let scope = Scope::new(["fs.read"], "home/docs");
    let tok = s
        .issue_capability(
            "owner",
            "agent",
            &scope,
            OriginRule::Any,
            Duration::minutes(10),
            t0(),
        )
        .await
        .unwrap();
    let ask = |who: &'static str, a: &'static str, r: &'static str, o, at| {
        let s = s.clone();
        async move { s.authorize_capability(tok, who, a, r, o, at).await.unwrap() }
    };
    assert_eq!(
        ask("agent", "fs.read", "home/docs/a.txt", Origin::Local, t0()).await,
        CapDecision::Allow
    );
    // Cross-scope negatives: other action, other resource, sibling prefix, other principal.
    assert_eq!(
        ask("agent", "fs.write", "home/docs/a.txt", Origin::Local, t0()).await,
        CapDecision::DenyScope
    );
    assert_eq!(
        ask("agent", "fs.read", "home/secret", Origin::Local, t0()).await,
        CapDecision::DenyScope
    );
    assert_eq!(
        ask(
            "agent",
            "fs.read",
            "home/docs-private/x",
            Origin::Local,
            t0()
        )
        .await,
        CapDecision::DenyScope
    );
    assert_eq!(
        ask("mallory", "fs.read", "home/docs/a.txt", Origin::Local, t0()).await,
        CapDecision::DenyHolder
    );
    // Expiry is enforced at the boundary.
    let edge = t0() + Duration::minutes(10);
    assert_eq!(
        ask(
            "agent",
            "fs.read",
            "home/docs/a.txt",
            Origin::Local,
            edge - Duration::seconds(1)
        )
        .await,
        CapDecision::Allow
    );
    assert_eq!(
        ask("agent", "fs.read", "home/docs/a.txt", Origin::Local, edge).await,
        CapDecision::DenyExpired
    );
    // Unknown token.
    let none = s
        .authorize_capability(
            uuid::Uuid::new_v4(),
            "agent",
            "fs.read",
            "home/docs",
            Origin::Local,
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(none, CapDecision::DenyUnknown);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_capability_never_widens_rbac_and_deny_overrides_it() {
    let (_cl, s) = setup().await;
    let wide = Scope::new(["fs.read", "net.send"], "");
    let tok = s
        .issue_capability(
            "owner",
            "agent",
            &wide,
            OriginRule::Any,
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap();
    // net.send is in the token but RBAC never allowed it: default deny.
    assert_eq!(
        s.authorize_capability(tok, "agent", "net.send", "x", Origin::Local, t0())
            .await
            .unwrap(),
        CapDecision::DenyPolicy(Decision::DenyDefault)
    );
    assert_eq!(
        s.authorize_capability(tok, "agent", "fs.read", "x", Origin::Local, t0())
            .await
            .unwrap(),
        CapDecision::Allow
    );
    // An explicit deny overrides the token.
    s.add_rule("agent", "fs.read", Effect::Deny, t0())
        .await
        .unwrap();
    assert_eq!(
        s.authorize_capability(tok, "agent", "fs.read", "x", Origin::Local, t0())
            .await
            .unwrap(),
        CapDecision::DenyPolicy(Decision::DenyExplicit)
    );
    // A revoked principal is refused even with a valid token.
    s.revoke_principal("agent", t0()).await.unwrap();
    assert_eq!(
        s.authorize_capability(tok, "agent", "fs.read", "x", Origin::Local, t0())
            .await
            .unwrap(),
        CapDecision::DenyPolicy(Decision::DenyPrincipal)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn delegation_is_intersection_only_and_revocation_cascades() {
    let (_cl, s) = setup().await;
    let root = s
        .issue_capability(
            "owner",
            "agent",
            &Scope::new(["fs.read", "fs.write"], "home/docs"),
            OriginRule::Any,
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap();
    // The sub-agent asks for more than the parent has; it receives only the intersection.
    let child = s
        .delegate_capability(
            root,
            "agent",
            "sub",
            &Scope::new(["fs.read", "net.send"], "home"),
            Duration::hours(5),
            t0(),
        )
        .await
        .unwrap();
    let ok = |a: &'static str, r: &'static str, at| {
        let s = s.clone();
        async move {
            s.authorize_capability(child, "sub", a, r, Origin::Local, at)
                .await
                .unwrap()
        }
    };
    assert_eq!(ok("fs.read", "home/docs/a", t0()).await, CapDecision::Allow);
    assert_eq!(
        ok("fs.write", "home/docs/a", t0()).await,
        CapDecision::DenyScope,
        "write was not requested"
    );
    assert_eq!(
        ok("fs.read", "home/other", t0()).await,
        CapDecision::DenyScope,
        "outside the parent's prefix"
    );
    // The child cannot outlive the parent even though a longer TTL was requested.
    assert_eq!(
        ok("fs.read", "home/docs/a", t0() + Duration::hours(2)).await,
        CapDecision::DenyExpired
    );
    // Only the holder may delegate; empty intersections are refused.
    let e = s
        .delegate_capability(
            root,
            "mallory",
            "sub",
            &Scope::new(["fs.read"], "home/docs"),
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), "capability.not_holder");
    let e = s
        .delegate_capability(
            root,
            "agent",
            "sub",
            &Scope::new(["net.send"], "home/docs"),
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), "capability.empty_scope");
    // Revoking the parent kills the child.
    assert!(s.revoke_capability(root, t0()).await.unwrap());
    assert_eq!(
        ok("fs.read", "home/docs/a", t0()).await,
        CapDecision::DenyRevoked
    );
    let e = s
        .delegate_capability(
            root,
            "agent",
            "sub",
            &Scope::new(["fs.read"], "home/docs"),
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), "capability.revoked");
}

#[tokio::test(flavor = "multi_thread")]
async fn origin_restrictions_apply_through_the_whole_chain() {
    let (_cl, s) = setup().await;
    let root = s
        .issue_capability(
            "owner",
            "agent",
            &Scope::new(["fs.read"], ""),
            OriginRule::Local,
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap();
    let child = s
        .delegate_capability(
            root,
            "agent",
            "sub",
            &Scope::new(["fs.read"], ""),
            Duration::hours(1),
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(
        s.authorize_capability(child, "sub", "fs.read", "x", Origin::Local, t0())
            .await
            .unwrap(),
        CapDecision::Allow
    );
    assert_eq!(
        s.authorize_capability(child, "sub", "fs.read", "x", Origin::Remote, t0())
            .await
            .unwrap(),
        CapDecision::DenyOrigin
    );
}

async fn approval(s: &Store) -> ApprovalToken {
    s.grant_approval(
        "agent",
        "fs.write",
        "home/docs/a.txt",
        b"content-v1",
        Duration::minutes(5),
        t0(),
    )
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_is_bound_to_exact_parameters_and_consumed_once() {
    let (_cl, s) = setup().await;
    let tok = approval(&s).await;
    // Parameter substitution, target substitution, other action, other principal: all rejected.
    for (who, act, target, params) in [
        ("agent", "fs.write", "home/docs/a.txt", &b"content-v2"[..]),
        ("agent", "fs.write", "home/docs/b.txt", b"content-v1"),
        ("agent", "fs.read", "home/docs/a.txt", b"content-v1"),
        ("mallory", "fs.write", "home/docs/a.txt", b"content-v1"),
    ] {
        let e = s
            .consume_approval(&tok, who, act, target, params, t0())
            .await
            .unwrap_err();
        assert_eq!(code(&e), "approval.invalid");
    }
    // A wrong nonce is rejected, and failed probes did not burn the approval.
    let forged = ApprovalToken {
        approval_id: tok.approval_id,
        nonce: "guess".into(),
    };
    assert_eq!(
        code(
            &s.consume_approval(
                &forged,
                "agent",
                "fs.write",
                "home/docs/a.txt",
                b"content-v1",
                t0()
            )
            .await
            .unwrap_err()
        ),
        "approval.invalid"
    );
    s.consume_approval(
        &tok,
        "agent",
        "fs.write",
        "home/docs/a.txt",
        b"content-v1",
        t0(),
    )
    .await
    .unwrap();
    // Replay.
    let e = s
        .consume_approval(
            &tok,
            "agent",
            "fs.write",
            "home/docs/a.txt",
            b"content-v1",
            t0(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), "approval.invalid");
}

#[tokio::test(flavor = "multi_thread")]
async fn approvals_expire_and_are_invalidated_by_policy_changes_or_revocation() {
    let (_cl, s) = setup().await;
    let exp = approval(&s).await;
    let late = t0() + Duration::minutes(5);
    assert_eq!(
        code(
            &s.consume_approval(
                &exp,
                "agent",
                "fs.write",
                "home/docs/a.txt",
                b"content-v1",
                late
            )
            .await
            .unwrap_err()
        ),
        "approval.invalid"
    );

    // A policy revision change after approval invalidates it (re-evaluation, no TOCTOU).
    let moved = approval(&s).await;
    s.add_rule("sub", "fs.list", Effect::Allow, t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.consume_approval(
                &moved,
                "agent",
                "fs.write",
                "home/docs/a.txt",
                b"content-v1",
                t0()
            )
            .await
            .unwrap_err()
        ),
        "approval.invalid"
    );

    // A principal revoked between approval and execution cannot use it.
    let revoked = approval(&s).await;
    s.revoke_principal("agent", t0()).await.unwrap();
    assert_eq!(
        code(
            &s.consume_approval(
                &revoked,
                "agent",
                "fs.write",
                "home/docs/a.txt",
                b"content-v1",
                t0()
            )
            .await
            .unwrap_err()
        ),
        "approval.invalid"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_consumption_has_exactly_one_winner() {
    let (_cl, s) = setup().await;
    let tok = approval(&s).await;
    let mut hs = Vec::new();
    for _ in 0..8 {
        let (s, tok) = (s.clone(), tok.clone());
        hs.push(tokio::spawn(async move {
            s.consume_approval(
                &tok,
                "agent",
                "fs.write",
                "home/docs/a.txt",
                b"content-v1",
                t0(),
            )
            .await
            .is_ok()
        }));
    }
    let mut wins = 0;
    for h in hs {
        wins += usize::from(h.await.unwrap());
    }
    assert_eq!(wins, 1);
}
