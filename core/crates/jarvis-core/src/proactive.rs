//! The proactive engine (ADR-042): the morning brief and event reminders, sent on their own.
//!
//! What it may do is deliberately small. It reads the owner's calendar (the same read-only connector call as a chat
//! question), applies fixed rules from `jarvis_domain::proactive`, and sends plain text to the allow-listed Telegram ids.
//! It runs only while autonomy is not suspended and outside quiet hours, so the owner's kill switch and limits apply to it
//! exactly as to goals. It never calls a model, writes nothing, and a notice that cannot be delivered is not retried.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use jarvis_domain::autonomy::{AutonomyPolicy, in_quiet_hours};
use jarvis_domain::proactive::{
    BACKUP_MAX_AGE_SECS, DENIED_BURST, SecuritySnapshot, Upcoming, backup_notice, brief_due,
    compose_brief, compose_reminder, compose_suggestion, denial_notices, recurring_failures,
    reminders_due, security_changes, security_may_notify, suggestion_proposal,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::Daemon;
use crate::telegram;

/// What the owner switched on.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// Minute of the local day for the morning brief; `None` = no brief.
    pub brief_at_min: Option<i64>,
    /// How long before an event to remind; `None` = no reminders.
    pub remind_lead_secs: Option<i64>,
    /// Watch the Core's own security state and report changes.
    pub security: bool,
    /// Turn tools that keep failing into improvement proposals for the owner to review.
    pub learn: bool,
    /// Seconds between decisions.
    pub tick_secs: u64,
}

/// What the engine remembers between decisions. Lost on restart: a restart inside the brief window sends the brief again once.
#[derive(Debug, Default)]
pub struct State {
    last_brief_day: Option<i64>,
    announced: BTreeSet<String>,
    cache: Vec<Upcoming>,
    fetched_at: i64,
    security_prev: Option<SecuritySnapshot>,
    security_at: Option<i64>,
    learn_at: Option<i64>,
    anomaly_at: Option<i64>,
    anomaly_sent: BTreeSet<String>,
    suggested: BTreeSet<String>,
}

/// How often the security state is read (the audit chain is re-walked each time).
const SECURITY_SECS: i64 = 600;

/// How often the failed runs are looked at, the window they are counted in, and how many failures make a pattern.
const LEARN_SECS: i64 = 3600;
const LEARN_WINDOW_SECS: i64 = 86_400;
const LEARN_MIN: usize = 3;

/// How long a calendar read is reused.
const CACHE_SECS: i64 = 300;

impl State {
    /// The state of a previous run: what was already announced in the last days, so a restart repeats nothing.
    pub async fn load(d: &Arc<Daemon>, now: i64) -> Self {
        let mut st = Self::default();
        let _ = d.store.proactive_prune(now - MARK_KEEP_SECS).await;
        for (key, _) in d.store.proactive_marks().await.unwrap_or_default() {
            if let Some(day) = key
                .strip_prefix("brief|")
                .and_then(|v| v.parse::<i64>().ok())
            {
                st.last_brief_day = st.last_brief_day.max(Some(day));
            } else if let Some(id) = key.strip_prefix("remind|") {
                st.announced.insert(id.to_owned());
            } else if let Some(k) = key.strip_prefix("learn|") {
                st.suggested.insert(k.to_owned());
            } else if let Some(k) = key.strip_prefix("anom|") {
                st.anomaly_sent.insert(k.to_owned());
            }
        }
        st
    }
}

/// How long an announcement is remembered across restarts.
const MARK_KEEP_SECS: i64 = 3 * 86_400;

/// Remembers that something was announced (best effort: the in-memory copy still prevents a repeat while the Core runs).
async fn remember(d: &Arc<Daemon>, key: String, now: i64) {
    let _ = d.store.proactive_mark(&key, now).await;
}

/// Offset of the machine's local time from UTC, in minutes (what `date` says; DST included).
#[must_use]
pub fn local_offset_min(unix: i64) -> i64 {
    let arg = if cfg!(target_os = "macos") {
        vec!["-r".to_owned(), unix.to_string()]
    } else {
        vec!["-d".to_owned(), format!("@{unix}")]
    };
    std::process::Command::new("/bin/date")
        .args(&arg)
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|t| {
            let t = t.trim();
            let sign = if t.starts_with('-') { -1 } else { 1 };
            let d = t.get(1..5)?;
            Some(sign * (d.get(..2)?.parse::<i64>().ok()? * 60 + d.get(2..)?.parse::<i64>().ok()?))
        })
        .unwrap_or(0)
}

/// One decision. `fetch` reads the upcoming events and is called only when a notice could be due and the cache is stale.
pub async fn tick<F>(
    d: &Arc<Daemon>,
    cfg: &Config,
    tg: &telegram::Config,
    st: &mut State,
    now: i64,
    tz_offset_min: i64,
    fetch: F,
) where
    F: AsyncFnOnce() -> Option<Vec<Upcoming>>,
{
    let Ok((suspended, policy)) = d.store.autonomy_status().await else {
        return;
    };
    let local = AutonomyPolicy {
        tz_offset_min,
        ..policy
    };
    if suspended || in_quiet_hours(&local, now) {
        return;
    }
    let brief = cfg
        .brief_at_min
        .is_some_and(|at| brief_due(now, tz_offset_min, at, st.last_brief_day));
    if !brief && cfg.remind_lead_secs.is_none() {
        return;
    }
    if now - st.fetched_at >= CACHE_SECS {
        let Some(events) = fetch().await else {
            return;
        };
        st.cache = events;
        st.fetched_at = now;
        let keep: BTreeSet<String> = st.cache.iter().map(|e| e.id.clone()).collect();
        st.announced.retain(|id| keep.contains(id));
    }
    let mut notices = Vec::new();
    if brief {
        let day = jarvis_domain::proactive::local_day(now, tz_offset_min);
        st.last_brief_day = Some(day);
        remember(d, format!("brief|{day}"), now).await;
        notices.push(compose_brief(&st.cache, now, tz_offset_min));
    }
    if let Some(lead) = cfg.remind_lead_secs {
        for e in reminders_due(&st.cache, now, lead, &st.announced) {
            notices.push(compose_reminder(e, now, tz_offset_min));
            st.announced.insert(e.id.clone());
            remember(d, format!("remind|{}", e.id), now).await;
        }
    }
    for text in notices {
        for chat in &tg.allowed {
            telegram::send(tg, *chat, &text).await;
        }
        d.inc("proactive.notices");
    }
}

/// One reading of the security state; `None` when the store cannot be read (nothing is concluded from that).
pub async fn security_snapshot(d: &Arc<Daemon>) -> Option<SecuritySnapshot> {
    let (audit_intact, audit_problem) = match d.store.verify_audit(None).await {
        Ok(_) => (true, String::new()),
        Err(jarvis_store::StoreError::AuditViolation(why)) => (false, why.to_owned()),
        Err(_) => return None,
    };
    let devices = d.store.list_devices().await.ok()?;
    let incidents = d.store.incident_queue().await.ok()?;
    Some(SecuritySnapshot {
        audit_intact,
        audit_problem,
        active_devices: devices
            .into_iter()
            .filter(|x| x.revoked_at == 0)
            .map(|x| x.short)
            .collect(),
        open_incidents: incidents
            .into_iter()
            .map(|i| (i.incident_id.to_string(), i.severity))
            .collect(),
    })
}

/// One security decision: report what changed since the last reading. Changes held back by quiet hours are not lost: the
/// reading is only stored once its notices were allowed out, so they are reported when the hours end.
pub async fn security_tick<F>(
    d: &Arc<Daemon>,
    cfg: &Config,
    tg: &telegram::Config,
    st: &mut State,
    now: i64,
    tz_offset_min: i64,
    read: F,
) where
    F: AsyncFnOnce() -> Option<SecuritySnapshot>,
{
    if !cfg.security || st.security_at.is_some_and(|t| now - t < SECURITY_SECS) {
        return;
    }
    let Ok((_, policy)) = d.store.autonomy_status().await else {
        return;
    };
    let quiet = in_quiet_hours(
        &AutonomyPolicy {
            tz_offset_min,
            ..policy
        },
        now,
    );
    let Some(cur) = read().await else {
        return;
    };
    let notices = security_changes(st.security_prev.as_ref(), &cur);
    if notices.iter().any(|n| !security_may_notify(quiet, n)) {
        // Something is waiting for the quiet hours to end: keep the old reading and look again next time.
        return;
    }
    st.security_prev = Some(cur);
    st.security_at = Some(now);
    for text in notices {
        for chat in &tg.allowed {
            telegram::send(tg, *chat, &text).await;
        }
        d.inc("proactive.security_notices");
    }
}

/// One learning decision: a tool that failed at least three times in the last day becomes a stored improvement proposal
/// (reflection + proposal, reviewed by the owner with a regression test) and one notice. It is announced once per tool per
/// local day, and nothing is applied by it.
pub async fn learn_tick(
    d: &Arc<Daemon>,
    cfg: &Config,
    tg: &telegram::Config,
    st: &mut State,
    now: i64,
    tz_offset_min: i64,
) {
    if !cfg.learn || st.learn_at.is_some_and(|t| now - t < LEARN_SECS) {
        return;
    }
    let Ok((suspended, policy)) = d.store.autonomy_status().await else {
        return;
    };
    if suspended
        || in_quiet_hours(
            &AutonomyPolicy {
                tz_offset_min,
                ..policy
            },
            now,
        )
    {
        return;
    }
    st.learn_at = Some(now);
    let Ok(since) = OffsetDateTime::from_unix_timestamp(now - LEARN_WINDOW_SECS) else {
        return;
    };
    let Ok(failed) = d.store.failed_tool_runs_since(since).await else {
        return;
    };
    let day = jarvis_domain::proactive::local_day(now, tz_offset_min);
    st.suggested.retain(|k| k.ends_with(&format!("|{day}")));
    for s in recurring_failures(&failed, LEARN_MIN) {
        let key = format!("{}|{day}", s.tool);
        if st.suggested.contains(&key) {
            continue;
        }
        let at = d.clock.now();
        let Ok(reflection) = d
            .store
            .record_reflection(None, "failed", &suggestion_proposal(&s), at)
            .await
        else {
            continue;
        };
        if d.store
            .propose_improvement(reflection, &suggestion_proposal(&s), at)
            .await
            .is_err()
        {
            continue;
        }
        remember(d, format!("learn|{key}"), now).await;
        st.suggested.insert(key);
        let text = compose_suggestion(&s);
        for chat in &tg.allowed {
            telegram::send(tg, *chat, &text).await;
        }
        d.inc("proactive.suggestions");
    }
}

/// One anomaly decision (runs with the security watch): a burst of refused requests from one principal, and a backup that is
/// old or missing. Each is announced at most once per hour (refusals) or per local day (backup). Quiet hours hold both.
pub async fn anomaly_tick(
    d: &Arc<Daemon>,
    cfg: &Config,
    tg: &telegram::Config,
    st: &mut State,
    now: i64,
    tz_offset_min: i64,
) {
    if !cfg.security || st.anomaly_at.is_some_and(|t| now - t < SECURITY_SECS) {
        return;
    }
    let Ok((_, policy)) = d.store.autonomy_status().await else {
        return;
    };
    if in_quiet_hours(
        &AutonomyPolicy {
            tz_offset_min,
            ..policy
        },
        now,
    ) {
        return;
    }
    st.anomaly_at = Some(now);
    let (hour, day) = (
        now / 3600,
        jarvis_domain::proactive::local_day(now, tz_offset_min),
    );
    st.anomaly_sent
        .retain(|k| k.ends_with(&format!("|{hour}")) || k.ends_with(&format!("|d{day}")));
    let mut notices = Vec::new();
    if let Ok(since) = OffsetDateTime::from_unix_timestamp(now - SECURITY_SECS)
        && let Ok(denied) = d.store.denied_since(since).await
    {
        for (who, text) in denial_notices(&denied, DENIED_BURST, SECURITY_SECS / 60) {
            notices.push((format!("denied|{who}|{hour}"), text));
        }
    }
    if let Ok(last) = d.store.last_audit_at("backup.created").await
        && let Some(text) = backup_notice(last, now, BACKUP_MAX_AGE_SECS)
    {
        notices.push((format!("backup|d{day}"), text));
    }
    for (key, text) in notices {
        if !st.anomaly_sent.insert(key.clone()) {
            continue;
        }
        remember(d, format!("anom|{key}"), now).await;
        for chat in &tg.allowed {
            telegram::send(tg, *chat, &text).await;
        }
        d.inc("proactive.anomaly_notices");
    }
}

/// Upcoming events from the connector, as the engine wants them.
pub async fn upcoming_events(d: &Arc<Daemon>, principal: &str) -> Option<Vec<Upcoming>> {
    let r = d
        .read_google(principal, "calendar.events.list", 10)
        .await
        .ok()?;
    Some(
        r.items
            .into_iter()
            .map(|i| {
                let start = OffsetDateTime::parse(&i.when, &Rfc3339)
                    .ok()
                    .map(OffsetDateTime::unix_timestamp);
                Upcoming {
                    id: format!("{}|{}", i.when, i.title),
                    title: i.title,
                    start,
                    when: i.when,
                }
            })
            .collect(),
    )
}

/// Runs until `stop` completes.
pub async fn run(
    d: Arc<Daemon>,
    principal: String,
    cfg: Config,
    tg: telegram::Config,
    stop: impl std::future::Future<Output = ()>,
) {
    tokio::pin!(stop);
    let mut st = State::load(&d, d.clock.now().unix_timestamp()).await;
    loop {
        let now = d.clock.now().unix_timestamp();
        let tz = local_offset_min(now);
        tick(&d, &cfg, &tg, &mut st, now, tz, async || {
            upcoming_events(&d, &principal).await
        })
        .await;
        security_tick(&d, &cfg, &tg, &mut st, now, tz, async || {
            security_snapshot(&d).await
        })
        .await;
        learn_tick(&d, &cfg, &tg, &mut st, now, tz).await;
        anomaly_tick(&d, &cfg, &tg, &mut st, now, tz).await;
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(cfg.tick_secs)) => {}
            () = &mut stop => return,
        }
    }
}
