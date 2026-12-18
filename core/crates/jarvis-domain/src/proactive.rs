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
}
