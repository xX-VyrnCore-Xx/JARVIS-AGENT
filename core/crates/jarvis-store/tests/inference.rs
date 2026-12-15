//! Rate limit, budget reservation and usage ledger against a real PostgreSQL
//! (REQ-INF-002/003, REQ-CST-002, REQ-ANA-001/002/004).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_domain::inference::{CostMode, Price, Provider, Tokens, retry_delay_ms};
use jarvis_store::{PrincipalKind, Reserve, Slot, Store, UsageInput};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};
use tokio_postgres::NoTls;
use uuid::Uuid;

async fn boot() -> (Cluster, Store) {
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 24).unwrap();
    s.migrate().await.unwrap();
    s.register_principal(
        "owner",
        PrincipalKind::OwnerDevice,
        OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    (cl, s)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn one_hundred_concurrent_requests_never_exceed_the_cap_in_any_rolling_minute() {
    let (cl, s) = boot().await;
    // A second store handle over its own pool stands in for another process sharing the database.
    let other = Store::connect(&cl.config(), 24).unwrap();
    let now = OffsetDateTime::now_utc();
    let mut tasks = Vec::new();
    for i in 0..100 {
        let st = if i % 2 == 0 { s.clone() } else { other.clone() };
        tasks.push(tokio::spawn(async move {
            st.acquire_slot(Provider::Nim, &format!("r{i}"), now)
                .await
                .unwrap()
        }));
    }
    let mut granted = 0;
    for t in tasks {
        match t.await.unwrap() {
            Slot::Granted(_) => granted += 1,
            Slot::Denied { retry_after_ms } => assert!((1..=60_000).contains(&retry_after_ms)),
        }
    }
    assert_eq!(granted, 35, "default cap is 35, strictly below 40");
    // Ex-post proof over the stored attempts: no 60 s window holds more than 35.
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    let worst: i64 = c
        .query_one(
            "select coalesce(max(n), 0) from (select (select count(*) from inference.attempt b
                where b.provider = 'nim' and b.at > a.at - interval '60 seconds' and b.at <= a.at) n
              from inference.attempt a where a.provider = 'nim') w",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(worst, 35);
    // The window rolls: a minute later capacity is back.
    assert!(matches!(
        s.acquire_slot(Provider::Nim, "later", now + Duration::seconds(61))
            .await
            .unwrap(),
        Slot::Granted(_)
    ));
    // Owner cap is bounded; the effective cap is the minimum of owner and known provider limit.
    assert!(s.set_owner_cap(40, now).await.is_err() && s.set_owner_cap(0, now).await.is_err());
    s.set_owner_cap(39, now).await.unwrap();
    s.set_provider_cap(Some(20)).await.unwrap();
    let later = now + Duration::seconds(200);
    let mut g = 0;
    for i in 0..30 {
        if matches!(
            s.acquire_slot(Provider::Nim, &format!("p{i}"), later)
                .await
                .unwrap(),
            Slot::Granted(_)
        ) {
            g += 1;
        }
    }
    assert_eq!(g, 20);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_429_with_retry_after_does_not_cause_a_retry_storm() {
    let (cl, s) = boot().await;
    let start = OffsetDateTime::now_utc();
    // The provider answers 429 "Retry-After: 7" to everything. The client loop below honours the
    // gateway (cooldown + jittered backoff) on a simulated clock for five simulated minutes.
    let mut clock = start;
    let (mut attempts, mut denied) = (0u32, 0u32);
    let mut tries = 0u32;
    while clock < start + Duration::seconds(300) {
        match s.acquire_slot(Provider::Nim, "storm", clock).await.unwrap() {
            Slot::Granted(_) => {
                attempts += 1;
                tries += 1;
                s.note_rate_limited(7_000, clock).await.unwrap();
                let wait = retry_delay_ms(tries, 500, 30_000, Some(7_000), 500);
                clock += Duration::milliseconds(i64::try_from(wait).unwrap());
            }
            Slot::Denied { retry_after_ms } => {
                denied += 1;
                clock += Duration::milliseconds(i64::try_from(retry_after_ms).unwrap());
            }
        }
    }
    assert!(
        attempts <= 300 / 7 + 1,
        "{attempts} attempts in 300 s with Retry-After 7 s"
    );
    assert!(
        denied <= attempts + 1,
        "denials stay proportional, not a hot loop: {denied}"
    );
    // Every retry was counted in the shared window.
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    let stored: i64 = c
        .query_one("select count(*) from inference.attempt", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, i64::from(attempts));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn parallel_claude_reservations_cannot_overshoot_and_a_key_alone_enables_nothing() {
    let (_cl, s) = boot().await;
    let now = OffsetDateTime::now_utc();
    // Default policy (what importing a key leaves behind): free only, zero budgets.
    let p = s.cost_policy().await.unwrap();
    assert_eq!(
        (p.mode, p.monthly_limit_nano, p.per_request_limit_nano),
        (CostMode::FreeOnly, 0, 0)
    );
    assert_eq!(
        s.reserve(Uuid::new_v4(), 1, now).await.unwrap(),
        Reserve::Denied("cost.not_opted_in")
    );
    // Only an owner can opt in, and only with sane budgets and a model.
    s.register_principal("agent", PrincipalKind::Agent, now)
        .await
        .unwrap();
    assert!(
        s.set_cost_policy(
            "agent",
            CostMode::ClaudeOptIn,
            1_000_000_000,
            600_000_000,
            Some("claude-x"),
            now
        )
        .await
        .is_err()
    );
    assert!(
        s.set_cost_policy("owner", CostMode::ClaudeOptIn, 0, 0, Some("claude-x"), now)
            .await
            .is_err()
    );
    assert!(
        s.set_cost_policy(
            "owner",
            CostMode::ClaudeOptIn,
            1_000_000_000,
            600_000_000,
            None,
            now
        )
        .await
        .is_err()
    );
    let pol = s
        .set_cost_policy(
            "owner",
            CostMode::ClaudeOptIn,
            1_000_000_000,
            600_000_000,
            Some("claude-x"),
            now,
        )
        .await
        .unwrap();
    assert_eq!(pol.revision, 1);
    assert_eq!(
        s.reserve(Uuid::new_v4(), 700_000_000, now).await.unwrap(),
        Reserve::Denied("cost.per_request_exceeded")
    );

    let mut tasks = Vec::new();
    for _ in 0..12 {
        let st = s.clone();
        tasks.push(tokio::spawn(async move {
            st.reserve(Uuid::new_v4(), 300_000_000, now).await.unwrap()
        }));
    }
    let mut held = Vec::new();
    let mut denied = 0;
    for t in tasks {
        match t.await.unwrap() {
            Reserve::Granted(id) => held.push(id),
            Reserve::Denied(code) => {
                assert_eq!(code, "cost.monthly_exceeded");
                denied += 1;
            }
        }
    }
    assert_eq!(
        (held.len(), denied),
        (3, 9),
        "3 x 0.3 fit in 1.0, a fourth does not"
    );
    assert_eq!(s.budget_state().await.unwrap(), (900_000_000, 0));
    // Settle one below its hold, release one, settle one above its hold (capped at the hold).
    s.settle_reservation(held[0], 100_000_000, now)
        .await
        .unwrap();
    s.release_reservation(held[1], now).await.unwrap();
    s.settle_reservation(held[2], 999_000_000, now)
        .await
        .unwrap();
    assert_eq!(s.budget_state().await.unwrap(), (0, 400_000_000));
    assert!(
        s.settle_reservation(held[0], 1, now).await.is_err(),
        "a closed reservation cannot be settled twice"
    );
    // Replaying the same attempt id cannot double-hold.
    let a = Uuid::new_v4();
    assert!(matches!(
        s.reserve(a, 100, now).await.unwrap(),
        Reserve::Granted(_)
    ));
    assert_eq!(
        s.reserve(a, 100, now).await.unwrap(),
        Reserve::Denied("cost.already_reserved")
    );
    // Back to free-only: nothing can be reserved again.
    s.set_cost_policy("owner", CostMode::FreeOnly, 0, 0, None, now)
        .await
        .unwrap();
    assert_eq!(
        s.reserve(Uuid::new_v4(), 1, now).await.unwrap(),
        Reserve::Denied("cost.not_opted_in")
    );
}

fn usage(
    attempt: Uuid,
    request: &str,
    provider: Provider,
    model: &str,
    at: OffsetDateTime,
    outcome: &'static str,
    tokens: Tokens,
) -> UsageInput {
    UsageInput {
        attempt_id: attempt,
        request_id: request.into(),
        provider,
        model_id: model.into(),
        agent_id: Some("agent-1".into()),
        task_id: None,
        started_at: at,
        ended_at: at + Duration::milliseconds(250),
        outcome,
        tokens,
        source: if tokens.input.is_some() {
            "provider_reported"
        } else {
            "unknown"
        },
        billed_nano: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ledger_counts_each_attempt_once_keeps_unknown_visible_and_prices_with_immutable_revisions()
{
    let (cl, s) = boot().await;
    let t0 = OffsetDateTime::now_utc() - Duration::days(2);
    let t1 = t0 + Duration::days(1);
    let known = Tokens {
        input: Some(100_000),
        output: Some(20_000),
        cache_read: Some(0),
        cache_write: Some(0),
    };
    let url = "https://platform.claude.com/docs/en/about-claude/pricing";
    let r1 = s
        .add_price_revision(
            Provider::Claude,
            "claude-x",
            t0,
            url,
            &Price {
                input: 3_000,
                output: 15_000,
                cache_read: Some(300),
                cache_write: Some(3_750),
            },
            t0,
        )
        .await
        .unwrap();
    assert!(
        s.add_price_revision(
            Provider::Claude,
            "claude-x",
            t0,
            url,
            &Price {
                input: 1,
                output: 1,
                cache_read: None,
                cache_write: None
            },
            t0
        )
        .await
        .is_err(),
        "duplicate revision"
    );
    assert!(
        s.add_price_revision(
            Provider::Claude,
            "claude-x",
            t1,
            "http://insecure",
            &Price {
                input: 1,
                output: 1,
                cache_read: None,
                cache_write: None
            },
            t0
        )
        .await
        .is_err()
    );

    // Synthetic fixture yields exactly $0.60.
    let a1 = Uuid::new_v4();
    let u1 = usage(
        a1,
        "req-1",
        Provider::Claude,
        "claude-x",
        t0 + Duration::hours(1),
        "completed",
        known,
    );
    assert!(s.record_usage(&u1).await.unwrap());
    // Replayed delivery is ignored; a cancelled stream with unknown usage stays visible as unknown.
    assert!(!s.record_usage(&u1).await.unwrap());
    let a2 = Uuid::new_v4();
    assert!(
        s.record_usage(&usage(
            a2,
            "req-2",
            Provider::Nim,
            "nim-big",
            t0 + Duration::hours(2),
            "cancelled",
            Tokens::default()
        ))
        .await
        .unwrap()
    );
    // Retries of one request are three attempts, each accounted once and correlated by request id.
    for i in 0..3 {
        let a = Uuid::new_v4();
        let outcome = if i < 2 { "rate_limited" } else { "completed" };
        assert!(
            s.record_usage(&usage(
                a,
                "req-3",
                Provider::Nim,
                "nim-big",
                t0 + Duration::hours(3) + Duration::seconds(i),
                outcome,
                known
            ))
            .await
            .unwrap()
        );
    }
    // A Claude call for a model with no price revision is unknown cost, never zero.
    assert!(
        s.record_usage(&usage(
            Uuid::new_v4(),
            "req-4",
            Provider::Claude,
            "claude-unpriced",
            t0 + Duration::hours(4),
            "completed",
            known
        ))
        .await
        .unwrap()
    );

    let sum = s.usage_summary(t0, t0 + Duration::days(1)).await.unwrap();
    assert_eq!(sum.attempts, 6);
    assert_eq!(
        sum.unknown_usage, 1,
        "the cancelled stream's usage is unknown"
    );
    assert_eq!(sum.unknown_cost, 1, "only the unpriced Claude call");
    assert_eq!(
        sum.calculated_nano, 600_000_000,
        "nim/local are a known zero; the priced Claude call is $0.60"
    );
    assert_eq!(sum.billed_nano, 0);
    assert_eq!(
        s.price_at(Provider::Claude, "claude-x", t0 + Duration::hours(1))
            .await
            .unwrap()
            .unwrap()
            .0,
        r1
    );

    // Change the tariff: history keeps its result, new usage uses the new revision.
    s.add_price_revision(
        Provider::Claude,
        "claude-x",
        t1,
        url,
        &Price {
            input: 6_000,
            output: 30_000,
            cache_read: Some(600),
            cache_write: Some(7_500),
        },
        t1,
    )
    .await
    .unwrap();
    assert!(
        s.record_usage(&usage(
            Uuid::new_v4(),
            "req-5",
            Provider::Claude,
            "claude-x",
            t1 + Duration::hours(1),
            "completed",
            known
        ))
        .await
        .unwrap()
    );
    let old = s.usage_summary(t0, t1).await.unwrap();
    let new = s.usage_summary(t1, t1 + Duration::days(1)).await.unwrap();
    assert_eq!(
        (old.calculated_nano, new.calculated_nano),
        (600_000_000, 1_200_000_000)
    );

    // Hypothetical Claude equivalent of the free usage, priced per attempt time; unknown is counted.
    let eq = s
        .claude_equivalent("claude-x", t0, t0 + Duration::days(1))
        .await
        .unwrap();
    assert_eq!(eq.known_nano, 3 * 600_000_000);
    assert_eq!(eq.unknown_rows, 1, "the cancelled stream has no counts");
    assert_eq!(
        s.claude_equivalent("claude-nope", t0, t1)
            .await
            .unwrap()
            .known_nano,
        0
    );

    // Price revisions are immutable even for the schema owner.
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    assert!(
        c.execute("update inference.price_revision set input_nano = 1", &[])
            .await
            .is_err()
    );
    assert!(
        c.execute("delete from inference.price_revision", &[])
            .await
            .is_err()
    );
}
