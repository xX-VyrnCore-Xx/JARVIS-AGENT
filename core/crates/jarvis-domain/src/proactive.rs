//! When JARVIS speaks first, and what it says (ADR-042). Pure: no I/O, no clock, no model.
//!
//! Only two kinds of notice exist here: a morning brief once per local day, and a reminder shortly before a calendar event.
//! Both are decided by fixed rules from the clock and the owner's calendar, so the same inputs always give the same notice
//! and nothing a model wrote can start one.

use std::collections::BTreeSet;

const DAY: i64 = 86_400;

/// How long after the brief time a brief may still be sent (a Core started a little late still says good morning).
pub const BRIEF_WINDOW_MIN: i64 = 180;

/// One upcoming event with a known start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upcoming {
    /// Stable within one event: start and title together.
    pub id: String,
    /// Title as written in the calendar.
    pub title: String,
    /// Start, Unix seconds. `None` for an all-day event.
    pub start: Option<i64>,
    /// The start exactly as the calendar gave it (for all-day events a date).
    pub when: String,
}

/// Minute of the local day for `now`.
#[must_use]
pub fn local_minute(now: i64, tz_offset_min: i64) -> i64 {
    (now + tz_offset_min * 60).rem_euclid(DAY) / 60
}

/// Local calendar day number (days since 1970-01-01 in local time).
#[must_use]
pub fn local_day(now: i64, tz_offset_min: i64) -> i64 {
    (now + tz_offset_min * 60).div_euclid(DAY)
}

/// Whether the morning brief is due: the brief time has come, the window has not closed, and none was sent today.
#[must_use]
pub fn brief_due(
    now: i64,
    tz_offset_min: i64,
    brief_at_min: i64,
    last_brief_day: Option<i64>,
) -> bool {
    let m = local_minute(now, tz_offset_min);
    m >= brief_at_min
        && m < brief_at_min + BRIEF_WINDOW_MIN
        && last_brief_day != Some(local_day(now, tz_offset_min))
}

/// Events that start within `lead_secs` from now, have not started, and were not announced yet.
#[must_use]
pub fn reminders_due<'a>(
    events: &'a [Upcoming],
    now: i64,
    lead_secs: i64,
    announced: &BTreeSet<String>,
) -> Vec<&'a Upcoming> {
    events
        .iter()
        .filter(|e| e.start.is_some_and(|s| s > now && s <= now + lead_secs))
        .filter(|e| !announced.contains(&e.id))
        .collect()
}

fn hhmm(unix: i64, tz_offset_min: i64) -> String {
    let m = local_minute(unix, tz_offset_min);
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// The morning brief: today's events (local day), in time order, titles only.
#[must_use]
pub fn compose_brief(events: &[Upcoming], now: i64, tz_offset_min: i64) -> String {
    let today = local_day(now, tz_offset_min);
    let mut timed: Vec<(i64, &Upcoming)> = events
        .iter()
        .filter_map(|e| e.start.map(|s| (s, e)))
        .filter(|(s, _)| local_day(*s, tz_offset_min) == today && *s >= now - 3_600)
        .collect();
    timed.sort_by_key(|(s, _)| *s);
    let all_day: Vec<&Upcoming> = events.iter().filter(|e| e.start.is_none()).collect();
    if timed.is_empty() && all_day.is_empty() {
        return "Buongiorno. Oggi non hai eventi in calendario.".to_owned();
    }
    let mut out = String::from("Buongiorno. Oggi in calendario:");
    for (s, e) in timed {
        out.push_str(&format!("\n- {} {}", hhmm(s, tz_offset_min), e.title));
    }
    for e in all_day {
        out.push_str(&format!("\n- tutto il giorno: {}", e.title));
    }
    out
}

/// The reminder for one event.
#[must_use]
pub fn compose_reminder(e: &Upcoming, now: i64, tz_offset_min: i64) -> String {
    let start = e.start.unwrap_or(now);
    let mins = ((start - now) + 59) / 60;
    format!(
        "Tra {mins} min ({}): {}",
        hhmm(start, tz_offset_min),
        e.title
    )
}

/// What the security watch looks at, in one reading.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecuritySnapshot {
    /// The audit chain verified end to end.
    pub audit_intact: bool,
    /// Why it did not, when it did not.
    pub audit_problem: String,
    /// Devices that are paired and not revoked (short fingerprints).
    pub active_devices: BTreeSet<String>,
    /// Incidents that are not closed: `(id, severity)`.
    pub open_incidents: BTreeSet<(String, String)>,
}

/// What changed since `prev`. The first reading is only a baseline (nothing is announced about devices or incidents that
/// already existed), but a broken audit chain is always reported, every time it is seen.
#[must_use]
pub fn security_changes(prev: Option<&SecuritySnapshot>, cur: &SecuritySnapshot) -> Vec<String> {
    let mut out = Vec::new();
    if !cur.audit_intact
        && prev.is_none_or(|p| p.audit_intact || p.audit_problem != cur.audit_problem)
    {
        out.push(format!(
            "ALLARME: la catena di audit non è integra ({}). Controlla subito il Core.",
            cur.audit_problem
        ));
    }
    let Some(p) = prev else {
        return out;
    };
    for d in cur.active_devices.difference(&p.active_devices) {
        out.push(format!(
            "Nuovo dispositivo abbinato: {d}. Se non sei stato tu, revocalo in Sicurezza."
        ));
    }
    for d in p.active_devices.difference(&cur.active_devices) {
        out.push(format!("Dispositivo revocato: {d}."));
    }
    for (_, sev) in cur.open_incidents.difference(&p.open_incidents) {
        out.push(format!(
            "Nuovo incidente di sicurezza (gravità {sev}). Aprilo in Sicurezza."
        ));
    }
    out
}

/// Whether a security notice may go out now. Quiet hours hold everything except a broken audit chain; the owner's autonomy
/// switch does not hold it back, because this only reads and tells, and the alarm must not be muted by the very switch it may
/// report on.
#[must_use]
pub fn security_may_notify(in_quiet_hours: bool, notice: &str) -> bool {
    !in_quiet_hours || notice.starts_with("ALLARME")
}

/// A tool that keeps failing: what the owner is told, and what is stored as a proposal for them to review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Tool name.
    pub tool: String,
    /// Failures in the window.
    pub count: usize,
    /// The reason of the most recent failure (already short; the store redacts it).
    pub detail: String,
}

/// Tools with at least `min` failures. `failures` is `(tool, reason)`, newest first. Most failures first, then by name.
#[must_use]
pub fn recurring_failures(failures: &[(String, String)], min: usize) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = Vec::new();
    for (tool, detail) in failures {
        if let Some(s) = out.iter_mut().find(|s| &s.tool == tool) {
            s.count += 1;
        } else {
            out.push(Suggestion {
                tool: tool.clone(),
                count: 1,
                detail: detail.clone(),
            });
        }
    }
    out.retain(|s| s.count >= min);
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tool.cmp(&b.tool)));
    out
}

/// The proposal text stored for the owner's review. It only describes; it changes nothing.
#[must_use]
pub fn suggestion_proposal(s: &Suggestion) -> String {
    let why = if s.detail.is_empty() {
        "motivo non registrato"
    } else {
        s.detail.as_str()
    };
    format!(
        "Lo strumento {} è fallito {} volte nelle ultime 24 ore (ultimo motivo: {why}). Verificare la causa e coprire la correzione con un test di regressione prima di approvare.",
        s.tool, s.count
    )
}

/// The notice sent to the owner.
#[must_use]
pub fn compose_suggestion(s: &Suggestion) -> String {
    format!(
        "Suggerimento: lo strumento {} è fallito {} volte nelle ultime 24 ore. L'ho salvato come proposta di miglioramento da rivedere; non ho cambiato nulla.",
        s.tool, s.count
    )
}

/// How many refused requests from one principal in the watch window are worth a notice.
pub const DENIED_BURST: i64 = 10;

/// A backup older than this (or none recorded) is worth a notice.
pub const BACKUP_MAX_AGE_SECS: i64 = 7 * 86_400;

/// Notices for principals whose refused requests reached `min` in the window: `(principal, text)`. Counts only; what the
/// requests asked for is not part of the notice.
#[must_use]
pub fn denial_notices(
    denied: &[(String, i64)],
    min: i64,
    window_min: i64,
) -> Vec<(String, String)> {
    denied
        .iter()
        .filter(|(_, n)| *n >= min)
        .map(|(who, n)| {
            (
                who.clone(),
                format!(
                    "Attenzione: {n} richieste rifiutate negli ultimi {window_min} minuti da «{who}». Potrebbe essere un'app configurata male o un tentativo non autorizzato: controlla i dispositivi abbinati."
                ),
            )
        })
        .collect()
}

/// A notice when the newest recorded backup is older than `max_age`, or when none was ever recorded.
#[must_use]
pub fn backup_notice(last_backup_at: Option<i64>, now: i64, max_age: i64) -> Option<String> {
    match last_backup_at {
        None => {
            Some("Nessun backup registrato: crea una copia con `jarvis-core backup`.".to_owned())
        }
        Some(t) if now - t > max_age => Some(format!(
            "L'ultimo backup risale a {} giorni fa: creane uno nuovo con `jarvis-core backup`.",
            (now - t) / 86_400
        )),
        Some(_) => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    // 2026-12-18 07:30 UTC is 08:30 in UTC+1.
    const T: i64 = 1_797_579_000;

    fn ev(title: &str, start: Option<i64>) -> Upcoming {
        Upcoming {
            id: format!("{start:?}{title}"),
            title: title.into(),
            start,
            when: String::new(),
        }
    }

    #[test]
    fn the_brief_is_due_once_per_local_day_inside_its_window() {
        let tz = 60;
        assert_eq!(local_minute(T, tz), 8 * 60 + 30);
        assert!(brief_due(T, tz, 8 * 60, None));
        assert!(
            !brief_due(T - 3_600, tz, 8 * 60, None),
            "not before the time"
        );
        assert!(
            !brief_due(T + 3 * 3_600, tz, 8 * 60, None),
            "not after the window"
        );
        assert!(
            !brief_due(T, tz, 8 * 60, Some(local_day(T, tz))),
            "not twice a day"
        );
        assert!(
            brief_due(T, tz, 8 * 60, Some(local_day(T, tz) - 1)),
            "again the next day"
        );
    }

    #[test]
    fn a_reminder_is_due_only_inside_the_lead_time_and_only_once() {
        let events = [
            ev("Dentista", Some(T + 600)),
            ev("Cena", Some(T + 7_200)),
            ev("Passato", Some(T - 60)),
            ev("Tutto il giorno", None),
        ];
        let mut done = BTreeSet::new();
        let due = reminders_due(&events, T, 900, &done);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].title, "Dentista");
        done.insert(due[0].id.clone());
        assert!(reminders_due(&events, T, 900, &done).is_empty());
    }

    #[test]
    fn notices_are_plain_italian_text_from_the_calendar_alone() {
        let tz = 60;
        let events = [
            ev("Cena", Some(T + 11 * 3_600)),
            ev("Dentista", Some(T + 3_600)),
            ev("Domani", Some(T + 30 * 3_600)),
            ev("Compleanno", None),
        ];
        let b = compose_brief(&events, T, tz);
        assert_eq!(
            b,
            "Buongiorno. Oggi in calendario:\n- 09:30 Dentista\n- 19:30 Cena\n- tutto il giorno: Compleanno"
        );
        assert_eq!(
            compose_brief(&[], T, tz),
            "Buongiorno. Oggi non hai eventi in calendario."
        );
        assert_eq!(
            compose_reminder(&events[1], T, tz),
            "Tra 60 min (09:30): Dentista"
        );
    }

    fn snap(devices: &[&str], incidents: &[(&str, &str)], intact: bool) -> SecuritySnapshot {
        SecuritySnapshot {
            audit_intact: intact,
            audit_problem: if intact {
                String::new()
            } else {
                "sequence gap".into()
            },
            active_devices: devices.iter().map(|d| (*d).to_owned()).collect(),
            open_incidents: incidents
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn the_first_reading_is_a_baseline_and_only_changes_are_announced() {
        let a = snap(&["aaa"], &[("i1", "high")], true);
        assert!(
            security_changes(None, &a).is_empty(),
            "what already existed is not news"
        );
        assert!(security_changes(Some(&a), &a).is_empty());
        let b = snap(&["bbb"], &[("i1", "high"), ("i2", "critical")], true);
        let c = security_changes(Some(&a), &b);
        assert_eq!(c.len(), 3, "{c:?}");
        assert!(c[0].contains("Nuovo dispositivo abbinato: bbb"));
        assert!(c[1].contains("Dispositivo revocato: aaa"));
        assert!(c[2].contains("gravità critical"));
    }

    #[test]
    fn a_broken_audit_chain_is_reported_at_first_sight_and_not_repeated_while_it_stays_the_same() {
        let bad = snap(&[], &[], false);
        assert_eq!(security_changes(None, &bad).len(), 1);
        assert!(security_changes(Some(&bad), &bad).is_empty());
        let ok = snap(&[], &[], true);
        assert_eq!(security_changes(Some(&ok), &bad).len(), 1);
    }

    #[test]
    fn quiet_hours_hold_everything_but_the_audit_alarm() {
        assert!(security_may_notify(false, "Nuovo dispositivo abbinato: x."));
        assert!(!security_may_notify(true, "Nuovo dispositivo abbinato: x."));
        assert!(security_may_notify(
            true,
            "ALLARME: la catena di audit non è integra (x)."
        ));
    }

    #[test]
    fn a_tool_is_suggested_only_when_it_keeps_failing() {
        let f = |t: &str, d: &str| (t.to_owned(), d.to_owned());
        let rows = vec![
            f("calendar.event.create", "http 500"),
            f("file.write", "disk full"),
            f("calendar.event.create", "http 500"),
            f("calendar.event.create", "timeout"),
            f("file.write", "disk full"),
        ];
        let s = recurring_failures(&rows, 3);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].tool, "calendar.event.create");
        assert_eq!(s[0].count, 3);
        assert_eq!(s[0].detail, "http 500", "the newest reason");
        assert_eq!(recurring_failures(&rows, 2).len(), 2);
        assert!(recurring_failures(&[], 1).is_empty());
        assert!(compose_suggestion(&s[0]).contains("non ho cambiato nulla"));
        assert!(suggestion_proposal(&s[0]).contains("test di regressione"));
    }

    #[test]
    fn only_a_burst_of_refusals_and_only_an_old_backup_are_worth_a_notice() {
        let d = vec![("tablet".to_owned(), 12), ("mac".to_owned(), 3)];
        let n = denial_notices(&d, DENIED_BURST, 10);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].0, "tablet");
        assert!(n[0].1.contains("12 richieste rifiutate"));
        assert!(denial_notices(&[], DENIED_BURST, 10).is_empty());
        let day = 86_400;
        assert!(
            backup_notice(None, 100 * day, BACKUP_MAX_AGE_SECS)
                .unwrap()
                .contains("Nessun backup")
        );
        assert!(backup_notice(Some(100 * day - 3 * day), 100 * day, BACKUP_MAX_AGE_SECS).is_none());
        assert!(
            backup_notice(Some(100 * day - 9 * day), 100 * day, BACKUP_MAX_AGE_SECS)
                .unwrap()
                .contains("9 giorni")
        );
    }
}
