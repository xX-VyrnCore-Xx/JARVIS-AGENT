//! Goals and supervised autonomy (REQ-GOAL-001..004, REQ-AUT-001..003). Pure rules over plain values:
//! no clock is read here, so the same inputs always give the same answer after any restart.

use crate::Scope;

/// Autonomy level granted per capability (REQ-AUT-001).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Observe only.
    L0,
    /// Suggest; never act.
    L1,
    /// Act after the owner approves each effect.
    L2,
    /// Act within a pre-authorised bound.
    L3,
    /// May also start work on its own.
    L4,
    /// Supervised persistent goals.
    L5,
}

impl Level {
    /// Parses `0..=5`.
    #[must_use]
    pub const fn from_u8(n: u8) -> Option<Self> {
        Some(match n {
            0 => Self::L0,
            1 => Self::L1,
            2 => Self::L2,
            3 => Self::L3,
            4 => Self::L4,
            5 => Self::L5,
            _ => return None,
        })
    }
    /// Number.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// What an autonomous actor may do with one intended effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Look only.
    Observe,
    /// Propose to the owner.
    Suggest,
    /// The owner must approve this effect first.
    NeedApproval,
    /// Go ahead.
    Execute,
    /// Policy forbids it, whatever the level.
    Deny,
}

/// Decides one effect. Policy is checked first and no level can override a denial; a destructive effect
/// needs an approval at every level, L5 included.
#[must_use]
pub fn act(
    level: Level,
    policy_allows: bool,
    destructive: bool,
    within_bound: bool,
    approved: bool,
) -> Act {
    if !policy_allows {
        return Act::Deny;
    }
    match level {
        Level::L0 => Act::Observe,
        Level::L1 => Act::Suggest,
        Level::L2 => {
            if approved {
                Act::Execute
            } else {
                Act::NeedApproval
            }
        }
        Level::L3 | Level::L4 | Level::L5 => {
            if approved || (!destructive && within_bound) {
                Act::Execute
            } else {
                Act::NeedApproval
            }
        }
    }
}

/// Whether work may start without the owner asking for it (L4 and above).
#[must_use]
pub const fn may_initiate(level: Level) -> bool {
    matches!(level, Level::L4 | Level::L5)
}

/// Goal states (REQ-GOAL-002).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalState {
    /// Written, not approved.
    Draft,
    /// Approved by the owner.
    Approved,
    /// Being pursued.
    Active,
    /// Stopped for now.
    Paused,
    /// Every criterion verified.
    Completed,
    /// Given up.
    Failed,
    /// Withdrawn.
    Cancelled,
}

impl GoalState {
    /// Stored name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Approved => "APPROVED",
            Self::Active => "ACTIVE",
            Self::Paused => "PAUSED",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
        }
    }
    /// Parses a stored name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "DRAFT" => Self::Draft,
            "APPROVED" => Self::Approved,
            "ACTIVE" => Self::Active,
            "PAUSED" => Self::Paused,
            "COMPLETED" => Self::Completed,
            "FAILED" => Self::Failed,
            "CANCELLED" => Self::Cancelled,
            _ => return None,
        })
    }
    /// No way out.
    #[must_use]
    pub const fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
    /// Allowed moves: DRAFT→APPROVED→ACTIVE→PAUSED/COMPLETED/FAILED/CANCELLED, PAUSED→ACTIVE.
    #[must_use]
    pub fn can_become(self, to: Self) -> bool {
        use GoalState::{Active, Approved, Cancelled, Completed, Draft, Failed, Paused};
        matches!(
            (self, to),
            (Draft, Approved | Cancelled)
                | (Approved, Active | Cancelled)
                | (Active, Paused | Completed | Failed | Cancelled)
                | (Paused, Active | Failed | Cancelled)
        )
    }
}

/// What a goal needs before it can be approved (REQ-GOAL-001).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalDraft {
    /// What is wanted.
    pub description: String,
    /// Measurable criteria: a key each, verified by evidence.
    pub criteria: Vec<(String, String)>,
    /// What it may touch.
    pub scope: Scope,
    /// Runs it may start.
    pub budget_runs: u32,
}

/// Why a goal draft is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalError {
    /// No description.
    NoDescription,
    /// No measurable criteria, or a blank or duplicate key.
    NoCriteria,
    /// Scope grants nothing.
    NoScope,
    /// No budget.
    NoBudget,
}

/// A goal can only be created with measurable criteria, an authorised scope and a budget.
pub fn validate_goal(d: &GoalDraft) -> Result<(), GoalError> {
    if d.description.trim().is_empty() {
        return Err(GoalError::NoDescription);
    }
    let keys: std::collections::HashSet<&str> =
        d.criteria.iter().map(|(k, _)| k.as_str()).collect();
    if d.criteria.is_empty()
        || keys.len() != d.criteria.len()
        || d.criteria
            .iter()
            .any(|(k, t)| k.trim().is_empty() || t.trim().is_empty())
    {
        return Err(GoalError::NoCriteria);
    }
    if d.scope.actions().is_empty() {
        return Err(GoalError::NoScope);
    }
    if d.budget_runs == 0 {
        return Err(GoalError::NoBudget);
    }
    Ok(())
}

/// Progress from verified evidence only (REQ-GOAL-003): a criterion is met when its latest evidence is
/// verified and successful. `latest` holds `(criterion, ok, verified)` for the newest entry of each.
#[must_use]
pub fn progress(criteria: &[String], latest: &[(String, bool, bool)]) -> (usize, usize) {
    let met = criteria
        .iter()
        .filter(|c| {
            latest
                .iter()
                .any(|(k, ok, verified)| k == *c && *ok && *verified)
        })
        .count();
    (met, criteria.len())
}

/// How a trigger decides when to fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schedule {
    /// Every `n` seconds from a fixed anchor.
    Every {
        /// Period, at least 60.
        secs: i64,
    },
    /// Daily at a local time.
    Daily {
        /// Minute of the local day, 0..1440.
        minute_of_day: i64,
    },
    /// Only when an event with this source arrives.
    Event,
}

/// A trigger (REQ-AUT-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    /// Source, for example `schedule` or `file.changed`.
    pub source: String,
    /// Predicate over an event: `key=value`, empty = any.
    pub predicate: String,
    /// Timezone as a fixed offset from UTC in minutes.
    pub tz_offset_min: i64,
    /// Schedule.
    pub schedule: Schedule,
    /// Minimum seconds between two fires.
    pub cooldown_secs: i64,
    /// Unix time after which it never fires.
    pub expires_at: i64,
}

const DAY: i64 = 86_400;

impl Trigger {
    /// The latest scheduled slot at or before `now` (unix seconds), if the schedule has one.
    /// Slots depend only on the schedule, never on when a poll happened, so a restart or a late poll
    /// computes the same slot and therefore the same dedup key.
    #[must_use]
    pub fn latest_slot(&self, now: i64) -> Option<i64> {
        match self.schedule {
            Schedule::Every { secs } if secs >= 60 => Some(now - now.rem_euclid(secs)),
            Schedule::Daily { minute_of_day } if (0..1440).contains(&minute_of_day) => {
                let local = now + self.tz_offset_min * 60;
                let day_start = local - local.rem_euclid(DAY);
                let mut slot = day_start + minute_of_day * 60;
                if slot > local {
                    slot -= DAY;
                }
                Some(slot - self.tz_offset_min * 60)
            }
            _ => None,
        }
    }

    /// Whether an event matches the source and the `key=value` predicate.
    #[must_use]
    pub fn matches(&self, source: &str, fields: &[(&str, &str)]) -> bool {
        if self.source != source {
            return false;
        }
        match self.predicate.split_once('=') {
            None => self.predicate.is_empty(),
            Some((k, v)) => fields.iter().any(|(fk, fv)| *fk == k && *fv == v),
        }
    }
}

/// Owner-set limits on autonomous work (REQ-AUT-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutonomyPolicy {
    /// Quiet hours start, minute of the local day.
    pub quiet_start: i64,
    /// Quiet hours end, minute of the local day (start == end means none).
    pub quiet_end: i64,
    /// Timezone offset for quiet hours, minutes.
    pub tz_offset_min: i64,
    /// Autonomous runs per UTC day.
    pub max_runs_per_day: u32,
    /// Autonomous runs live at once.
    pub max_concurrent: u32,
    /// Longest an autonomous run may live, seconds.
    pub max_run_secs: i64,
}

/// Why autonomous dispatch is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// The owner suspended autonomy.
    Suspended,
    /// Quiet hours.
    QuietHours,
    /// The daily budget is used up.
    BudgetExhausted,
    /// Too many runs live.
    Concurrency,
    /// The cooldown has not passed.
    Cooldown,
    /// The trigger expired.
    Expired,
    /// The goal's own run budget is used up.
    GoalBudget,
}

/// Counters the gate looks at.
#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    /// Autonomous runs started today (UTC).
    pub runs_today: u32,
    /// Autonomous runs live now.
    pub live: u32,
    /// Unix time of this trigger's last fire.
    pub last_fire: Option<i64>,
    /// Runs the goal has started.
    pub goal_runs: u32,
    /// Runs the goal may start.
    pub goal_budget: u32,
}

/// Whether `now` falls in the quiet window.
#[must_use]
pub fn in_quiet_hours(p: &AutonomyPolicy, now: i64) -> bool {
    if p.quiet_start == p.quiet_end {
        return false;
    }
    let local = (now + p.tz_offset_min * 60).rem_euclid(DAY) / 60;
    if p.quiet_start < p.quiet_end {
        (p.quiet_start..p.quiet_end).contains(&local)
    } else {
        local >= p.quiet_start || local < p.quiet_end
    }
}

/// The dispatch gate, in a fixed order, no model involved.
pub fn gate(
    t: &Trigger,
    p: &AutonomyPolicy,
    u: &Usage,
    suspended: bool,
    now: i64,
) -> Result<(), Hold> {
    if suspended {
        return Err(Hold::Suspended);
    }
    if now >= t.expires_at {
        return Err(Hold::Expired);
    }
    if in_quiet_hours(p, now) {
        return Err(Hold::QuietHours);
    }
    if u.runs_today >= p.max_runs_per_day {
        return Err(Hold::BudgetExhausted);
    }
    if u.goal_runs >= u.goal_budget {
        return Err(Hold::GoalBudget);
    }
    if u.live >= p.max_concurrent {
        return Err(Hold::Concurrency);
    }
    if u.last_fire.is_some_and(|l| now - l < t.cooldown_secs) {
        return Err(Hold::Cooldown);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn no_level_bypasses_policy_and_destructive_effects_always_need_approval() {
        for l in [
            Level::L0,
            Level::L1,
            Level::L2,
            Level::L3,
            Level::L4,
            Level::L5,
        ] {
            assert_eq!(
                act(l, false, false, true, true),
                Act::Deny,
                "{l:?}: policy first"
            );
        }
        assert_eq!(act(Level::L0, true, false, true, true), Act::Observe);
        assert_eq!(act(Level::L1, true, false, true, true), Act::Suggest);
        assert_eq!(act(Level::L2, true, false, true, false), Act::NeedApproval);
        assert_eq!(act(Level::L2, true, false, true, true), Act::Execute);
        assert_eq!(act(Level::L3, true, false, true, false), Act::Execute);
        assert_eq!(
            act(Level::L3, true, false, false, false),
            Act::NeedApproval,
            "outside the bound"
        );
        for l in [Level::L3, Level::L4, Level::L5] {
            assert_eq!(
                act(l, true, true, true, false),
                Act::NeedApproval,
                "{l:?}: destructive"
            );
            assert_eq!(act(l, true, true, true, true), Act::Execute);
        }
        assert!(!may_initiate(Level::L3) && may_initiate(Level::L4) && may_initiate(Level::L5));
        for n in 0..=5 {
            assert_eq!(Level::from_u8(n).unwrap().as_u8(), n);
        }
        assert!(Level::from_u8(6).is_none());
    }

    #[test]
    fn goal_states_move_only_along_the_machine() {
        use GoalState::*;
        let all = [
            Draft, Approved, Active, Paused, Completed, Failed, Cancelled,
        ];
        assert!(
            Draft.can_become(Approved)
                && Approved.can_become(Active)
                && Active.can_become(Paused)
                && Paused.can_become(Active)
        );
        assert!(
            Active.can_become(Completed)
                && Active.can_become(Failed)
                && Paused.can_become(Cancelled)
        );
        assert!(
            !Draft.can_become(Active)
                && !Approved.can_become(Completed)
                && !Paused.can_become(Completed)
        );
        for t in [Completed, Failed, Cancelled] {
            assert!(all.iter().all(|to| !t.can_become(*to)), "{t:?} is final");
        }
        for s in all {
            assert_eq!(GoalState::parse(s.as_str()), Some(s));
        }
    }

    #[test]
    fn a_goal_needs_criteria_scope_and_budget() {
        let ok = GoalDraft {
            description: "keep notes tidy".into(),
            criteria: vec![("index".into(), "an index file exists".into())],
            scope: Scope::new(["fs.write"], "notes"),
            budget_runs: 3,
        };
        assert_eq!(validate_goal(&ok), Ok(()));
        let mut g = ok.clone();
        g.criteria.clear();
        assert_eq!(validate_goal(&g), Err(GoalError::NoCriteria));
        let mut g = ok.clone();
        g.criteria.push(("index".into(), "again".into()));
        assert_eq!(
            validate_goal(&g),
            Err(GoalError::NoCriteria),
            "duplicate key"
        );
        let mut g = ok.clone();
        g.scope = Scope::new(Vec::<String>::new(), "notes");
        assert_eq!(validate_goal(&g), Err(GoalError::NoScope));
        let mut g = ok.clone();
        g.budget_runs = 0;
        assert_eq!(validate_goal(&g), Err(GoalError::NoBudget));
        let mut g = ok;
        g.description = " ".into();
        assert_eq!(validate_goal(&g), Err(GoalError::NoDescription));
    }

    #[test]
    fn progress_counts_only_verified_successes() {
        let crit = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        let latest = vec![
            ("a".into(), true, true),
            ("b".into(), false, true),
            ("c".into(), true, false),
        ];
        assert_eq!(progress(&crit, &latest), (1, 3));
        assert_eq!(progress(&crit, &[]), (0, 3));
    }

    fn daily(minute: i64, tz: i64) -> Trigger {
        Trigger {
            source: "schedule".into(),
            predicate: String::new(),
            tz_offset_min: tz,
            schedule: Schedule::Daily {
                minute_of_day: minute,
            },
            cooldown_secs: 0,
            expires_at: i64::MAX,
        }
    }

    #[test]
    fn slots_depend_only_on_the_schedule_so_a_restart_finds_the_same_one() {
        let t = daily(9 * 60, 60); // 09:00 at UTC+1 = 08:00 UTC
        let day = 20_000 * DAY;
        let slot = day + 8 * 3600;
        assert_eq!(t.latest_slot(slot + 5), Some(slot));
        assert_eq!(
            t.latest_slot(slot + 3 * 3600),
            Some(slot),
            "a late poll, same slot"
        );
        assert_eq!(
            t.latest_slot(slot - 1),
            Some(slot - DAY),
            "before today's time: yesterday's slot"
        );
        let every = Trigger {
            schedule: Schedule::Every { secs: 600 },
            ..daily(0, 0)
        };
        assert_eq!(
            every.latest_slot(1_000_200 + 17),
            every.latest_slot(1_000_200 + 599)
        );
        assert_eq!(
            Trigger {
                schedule: Schedule::Every { secs: 5 },
                ..daily(0, 0)
            }
            .latest_slot(100),
            None,
            "no sub-minute polling"
        );
        assert_eq!(
            Trigger {
                schedule: Schedule::Event,
                ..daily(0, 0)
            }
            .latest_slot(100),
            None
        );
    }

    #[test]
    fn events_match_on_source_and_predicate() {
        let t = Trigger {
            source: "file.changed".into(),
            predicate: "path=notes/todo.txt".into(),
            schedule: Schedule::Event,
            ..daily(0, 0)
        };
        assert!(t.matches("file.changed", &[("path", "notes/todo.txt")]));
        assert!(!t.matches("file.changed", &[("path", "other")]));
        assert!(!t.matches("mail.received", &[("path", "notes/todo.txt")]));
    }

    fn policy() -> AutonomyPolicy {
        AutonomyPolicy {
            quiet_start: 22 * 60,
            quiet_end: 7 * 60,
            tz_offset_min: 0,
            max_runs_per_day: 2,
            max_concurrent: 1,
            max_run_secs: 600,
        }
    }

    #[test]
    fn the_gate_holds_for_quiet_hours_budget_concurrency_cooldown_expiry_and_suspension() {
        let t = Trigger {
            cooldown_secs: 3600,
            expires_at: 10 * DAY,
            ..daily(0, 0)
        };
        let noon = 5 * DAY + 12 * 3600;
        let u = Usage {
            goal_budget: 5,
            ..Usage::default()
        };
        assert_eq!(gate(&t, &policy(), &u, false, noon), Ok(()));
        assert_eq!(gate(&t, &policy(), &u, true, noon), Err(Hold::Suspended));
        assert_eq!(
            gate(&t, &policy(), &u, false, 5 * DAY + 23 * 3600),
            Err(Hold::QuietHours)
        );
        assert_eq!(
            gate(&t, &policy(), &u, false, 5 * DAY + 3 * 3600),
            Err(Hold::QuietHours),
            "past midnight too"
        );
        assert_eq!(
            gate(&t, &policy(), &Usage { runs_today: 2, ..u }, false, noon),
            Err(Hold::BudgetExhausted)
        );
        assert_eq!(
            gate(&t, &policy(), &Usage { goal_runs: 5, ..u }, false, noon),
            Err(Hold::GoalBudget)
        );
        assert_eq!(
            gate(&t, &policy(), &Usage { live: 1, ..u }, false, noon),
            Err(Hold::Concurrency)
        );
        assert_eq!(
            gate(
                &t,
                &policy(),
                &Usage {
                    last_fire: Some(noon - 60),
                    ..u
                },
                false,
                noon
            ),
            Err(Hold::Cooldown)
        );
        assert_eq!(
            gate(
                &t,
                &policy(),
                &Usage {
                    last_fire: Some(noon - 7200),
                    ..u
                },
                false,
                noon
            ),
            Ok(())
        );
        assert_eq!(
            gate(&t, &policy(), &u, false, 10 * DAY + 1),
            Err(Hold::Expired)
        );
        let none = AutonomyPolicy {
            quiet_start: 0,
            quiet_end: 0,
            ..policy()
        };
        assert!(!in_quiet_hours(&none, 3 * 3600));
    }
}
