//! M11 extension lifecycle against a real PostgreSQL (REQ-EXT-001, REQ-EXT-002, REQ-EXT-004).
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)]

use jarvis_domain::extension::{Limits, Manifest};
use jarvis_domain::tool::sha256_hex;
use jarvis_store::{Activation, PrincipalKind, Store, StoreError};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;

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

fn man(
    id: &str,
    version: &str,
    art: &[u8],
    perms: &[&str],
    deps: &[(&str, &str)],
    safe: bool,
) -> Manifest {
    Manifest {
        id: id.into(),
        version: version.into(),
        api_min: 1,
        api_max: 1,
        artifact_hash: sha256_hex(art),
        deps: deps
            .iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect(),
        permissions: perms.iter().map(|p| (*p).to_owned()).collect(),
        limits: Limits {
            memory_mb: 64,
            cpu_ms: 1000,
            network: false,
        },
        entrypoint: "bin/run".into(),
        rollback_safe: safe,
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

async fn install(s: &Store, m: &Manifest, art: &[u8], grant: &[&str]) {
    s.ext_stage(m, art, "owner", t0()).await.unwrap();
    s.ext_record_test(&m.id, &m.version, true, t0())
        .await
        .unwrap();
    assert_eq!(
        s.ext_activate(&m.id, &m.version, grant, "owner", t0())
            .await
            .unwrap(),
        Activation::Active
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn incompatible_tampered_and_cyclic_extensions_are_rejected_at_staging() {
    let (_cl, s) = setup().await;
    let art = b"lib-v1";
    // Incompatible API range, bad manifest, tampered artifact.
    let mut m = man("base-lib", "1.0.0", art, &["fs.read"], &[], true);
    m.api_min = 2;
    m.api_max = 3;
    assert_eq!(
        code(&s.ext_stage(&m, art, "owner", t0()).await.unwrap_err()),
        "ext.incompatible"
    );
    let mut bad = man("base-lib", "1.0.0", art, &["fs.read"], &[], true);
    bad.entrypoint = "../../etc/passwd".into();
    assert_eq!(
        code(&s.ext_stage(&bad, art, "owner", t0()).await.unwrap_err()),
        "ext.manifest_invalid"
    );
    let ok = man("base-lib", "1.0.0", art, &["fs.read"], &[], true);
    assert_eq!(
        code(
            &s.ext_stage(&ok, b"lib-v1-modified", "owner", t0())
                .await
                .unwrap_err()
        ),
        "ext.tampered"
    );
    assert_eq!(
        s.ext_state("base-lib", "1.0.0").await.unwrap(),
        None,
        "nothing was staged"
    );

    // A staged version is not active: dependents cannot build on it, and activation needs a test.
    s.ext_stage(&ok, art, "owner", t0()).await.unwrap();
    let top = man(
        "top-ext",
        "1.0.0",
        b"top",
        &["fs.read"],
        &[("base-lib", "1.0.0")],
        true,
    );
    assert_eq!(
        code(&s.ext_stage(&top, b"top", "owner", t0()).await.unwrap_err()),
        "ext.dependency"
    );
    assert_eq!(
        code(
            &s.ext_activate("base-lib", "1.0.0", &["fs.read"], "owner", t0())
                .await
                .unwrap_err()
        ),
        "ext.not_tested"
    );
    s.ext_record_test("base-lib", "1.0.0", true, t0())
        .await
        .unwrap();
    s.ext_activate("base-lib", "1.0.0", &["fs.read"], "owner", t0())
        .await
        .unwrap();
    // Dependency too old, then satisfied.
    let needs2 = man(
        "top-ext",
        "1.0.0",
        b"top",
        &["fs.read"],
        &[("base-lib", "2.0.0")],
        true,
    );
    assert_eq!(
        code(
            &s.ext_stage(&needs2, b"top", "owner", t0())
                .await
                .unwrap_err()
        ),
        "ext.dependency"
    );
    s.ext_stage(&top, b"top", "owner", t0()).await.unwrap();
    s.ext_record_test("top-ext", "1.0.0", true, t0())
        .await
        .unwrap();
    s.ext_activate("top-ext", "1.0.0", &["fs.read"], "owner", t0())
        .await
        .unwrap();
    // A cycle: base-lib 1.1.0 would depend on top-ext, which depends on base-lib.
    let cyc = man(
        "base-lib",
        "1.1.0",
        b"lib-v11",
        &["fs.read"],
        &[("top-ext", "1.0.0")],
        true,
    );
    assert_eq!(
        code(
            &s.ext_stage(&cyc, b"lib-v11", "owner", t0())
                .await
                .unwrap_err()
        ),
        "ext.cycle"
    );
    // Versions only move forward.
    let old = man("base-lib", "0.9.0", b"old", &["fs.read"], &[], true);
    assert_eq!(
        code(&s.ext_stage(&old, b"old", "owner", t0()).await.unwrap_err()),
        "ext.version_not_newer"
    );
    assert!(s.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upgrade_that_asks_for_new_permissions_stays_pending_until_the_owner_grants_them() {
    let (_cl, s) = setup().await;
    let v1 = man("tidy-notes", "1.0.0", b"v1", &["fs.read"], &[], true);
    s.ext_stage(&v1, b"v1", "owner", t0()).await.unwrap();
    s.ext_record_test("tidy-notes", "1.0.0", true, t0())
        .await
        .unwrap();
    // First install: the owner must grant what is requested, and only the owner can.
    assert_eq!(
        s.ext_activate("tidy-notes", "1.0.0", &[], "owner", t0())
            .await
            .unwrap(),
        Activation::Pending(vec!["fs.read".into()])
    );
    assert!(s.ext_active("tidy-notes").await.unwrap().is_none());
    assert_eq!(
        code(
            &s.ext_activate("tidy-notes", "1.0.0", &["fs.read"], "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    assert_eq!(
        s.ext_activate("tidy-notes", "1.0.0", &["fs.read"], "owner", t0())
            .await
            .unwrap(),
        Activation::Active
    );

    let v2 = man(
        "tidy-notes",
        "1.1.0",
        b"v2",
        &["fs.read", "fs.write", "net.fetch"],
        &[],
        true,
    );
    s.ext_stage(&v2, b"v2", "owner", t0()).await.unwrap();
    s.ext_record_test("tidy-notes", "1.1.0", true, t0())
        .await
        .unwrap();
    // No automatic privilege growth: the old version keeps running with its old grant.
    let p = s
        .ext_activate("tidy-notes", "1.1.0", &["fs.write"], "owner", t0())
        .await
        .unwrap();
    assert_eq!(p, Activation::Pending(vec!["net.fetch".into()]));
    assert_eq!(
        s.ext_state("tidy-notes", "1.1.0").await.unwrap().as_deref(),
        Some("PENDING")
    );
    assert_eq!(
        s.ext_active("tidy-notes").await.unwrap(),
        Some(("1.0.0".into(), vec!["fs.read".into()]))
    );
    // The owner grants everything new: now it activates, with exactly the granted set.
    assert_eq!(
        s.ext_activate(
            "tidy-notes",
            "1.1.0",
            &["fs.write", "net.fetch"],
            "owner",
            t0()
        )
        .await
        .unwrap(),
        Activation::Active
    );
    let (v, granted) = s.ext_active("tidy-notes").await.unwrap().unwrap();
    assert_eq!(v, "1.1.0");
    assert_eq!(granted.len(), 3);
    assert_eq!(
        s.ext_state("tidy-notes", "1.0.0").await.unwrap().as_deref(),
        Some("SUPERSEDED")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_upgrade_is_quarantined_leases_end_and_the_previous_version_returns_when_data_is_safe()
 {
    let (_cl, s) = setup().await;
    s.register_principal("ext:tidy-notes", PrincipalKind::Service, t0())
        .await
        .unwrap();
    install(
        &s,
        &man("tidy-notes", "1.0.0", b"v1", &["fs.read"], &[], true),
        b"v1",
        &["fs.read"],
    )
    .await;
    install(
        &s,
        &man("tidy-notes", "1.1.0", b"v2", &["fs.read"], &[], true),
        b"v2",
        &[],
    )
    .await;
    // The new version has work in flight with an effect on its way out.
    let run = s.create_run("ext:tidy-notes", t0()).await.unwrap();
    s.add_task(run, "work", 3, t0()).await.unwrap();
    let a = s
        .claim_task("w1", time::Duration::seconds(30), t0())
        .await
        .unwrap()
        .unwrap();
    s.begin_effect(a.attempt_id, a.fencing_token, "call-1", t0())
        .await
        .unwrap();

    let restored = s
        .ext_fail_update(
            "tidy-notes",
            "1.1.0",
            &format!(
                "crashed on start; {}={}",
                "tok".to_owned() + "en",
                "q".repeat(20)
            ),
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(restored.as_deref(), Some("1.0.0"));
    assert_eq!(
        s.ext_state("tidy-notes", "1.1.0").await.unwrap().as_deref(),
        Some("QUARANTINED")
    );
    assert_eq!(
        s.ext_active("tidy-notes").await.unwrap().unwrap().0,
        "1.0.0"
    );
    assert_eq!(
        s.run_state(run).await.unwrap().as_deref(),
        Some("CANCELLED")
    );
    assert_eq!(
        code(
            &s.heartbeat(
                a.attempt_id,
                a.fencing_token,
                time::Duration::seconds(30),
                t0()
            )
            .await
            .unwrap_err()
        ),
        "lease.stale",
        "the lease was revoked"
    );
    assert_eq!(
        s.unknown_effects().await.unwrap().len(),
        1,
        "the in-flight effect is unknown, not lost"
    );

    // A version that declared its data NOT rollback-safe is quarantined but the old one is not restored.
    install(
        &s,
        &man("tidy-notes", "2.0.0", b"v3", &["fs.read"], &[], false),
        b"v3",
        &[],
    )
    .await;
    assert_eq!(
        s.ext_fail_update("tidy-notes", "2.0.0", "migration failed", t0())
            .await
            .unwrap(),
        None
    );
    assert!(
        s.ext_active("tidy-notes").await.unwrap().is_none(),
        "no unsafe rollback: the owner must decide"
    );
    assert_eq!(
        s.ext_state("tidy-notes", "1.0.0").await.unwrap().as_deref(),
        Some("SUPERSEDED")
    );
    assert_eq!(
        code(
            &s.ext_fail_update("tidy-notes", "2.0.0", "again", t0())
                .await
                .unwrap_err()
        ),
        "ext.not_failable"
    );
    assert!(s.verify_audit(None).await.is_ok());
}
