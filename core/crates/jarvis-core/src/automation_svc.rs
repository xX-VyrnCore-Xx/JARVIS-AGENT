//! `AutomationService`: the owner's goals, the schedules that start them and the kill switch (REQ-GOAL-*, REQ-AUT-*).
//! Every decision that gives something power (approving a goal, adding a trigger, resuming autonomy) is the owner device's
//! alone; the Core refuses it for any other principal regardless of what the interface sends.

use jarvis_contracts::v1::{
    AddTriggerRequest, AddTriggerResponse, AttestRequest, AttestResponse, AutonomyRequest,
    AutonomyResponse, AutonomySwitchRequest, AutonomySwitchResponse, CreateGoalRequest,
    CreateGoalResponse, GoalInfo, ListGoalsRequest, ListGoalsResponse, ListTriggersRequest,
    ListTriggersResponse, MoveGoalRequest, MoveGoalResponse, SetTriggerRequest, SetTriggerResponse,
    TriggerInfo, automation_service_server::AutomationService,
};
use jarvis_domain::Scope;
use jarvis_domain::autonomy::{GoalDraft, GoalState, Schedule, Trigger};
use jarvis_store::StoreError;
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::service::Svc;

fn store_err(e: StoreError) -> Status {
    match e {
        StoreError::Rejected(d) => match d.class {
            jarvis_contracts::v1::ErrorClass::PermissionDenied => {
                Status::permission_denied(d.message)
            }
            jarvis_contracts::v1::ErrorClass::Conflict => Status::failed_precondition(d.message),
            _ => Status::invalid_argument(d.message),
        },
        StoreError::Corrupt(m) => Status::not_found(m),
        _ => Status::unavailable("the store is not available"),
    }
}

fn id(s: &str, what: &'static str) -> Result<Uuid, Status> {
    Uuid::parse_str(s).map_err(|_| Status::invalid_argument(what))
}

#[tonic::async_trait]
impl AutomationService for Svc {
    async fn list_goals(
        &self,
        req: Request<ListGoalsRequest>,
    ) -> Result<Response<ListGoalsResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "goal.read")
            .await?;
        let goals = self.0.store.list_goals().await.map_err(store_err)?;
        Ok(Response::new(ListGoalsResponse {
            goals: goals
                .into_iter()
                .map(|g| GoalInfo {
                    goal_id: g.goal_id.to_string(),
                    description: g.description,
                    state: g.state,
                    priority: g.priority,
                    runs_started: g.runs_started,
                    budget_runs: g.budget_runs,
                    criteria_met: g.criteria_met,
                    criteria_total: g.criteria_total,
                    needs_review: g.needs_review,
                    blocked_by: g.blocked_by,
                    scope_actions: g.scope_actions,
                    criteria: g.criteria,
                })
                .collect(),
        }))
    }

    async fn create_goal(
        &self,
        req: Request<CreateGoalRequest>,
    ) -> Result<Response<CreateGoalResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "goal.write")
            .await?;
        let r = req.into_inner();
        let criteria: Vec<(String, String)> = r
            .criteria
            .iter()
            .map(|c| c.trim())
            .filter(|c| !c.is_empty())
            .enumerate()
            .map(|(i, c)| (format!("c{}", i + 1), c.to_owned()))
            .collect();
        let draft = GoalDraft {
            description: r.description.trim().to_owned(),
            criteria,
            scope: Scope::new(r.actions.iter().map(|a| a.trim().to_owned()), String::new()),
            budget_runs: u32::try_from(r.budget_runs).unwrap_or(0),
        };
        let goal = self
            .0
            .store
            .create_goal(
                &principal,
                &draft,
                r.priority.clamp(1, 5),
                None,
                None,
                self.0.clock.now(),
            )
            .await
            .map_err(store_err)?;
        Ok(Response::new(CreateGoalResponse {
            goal_id: goal.to_string(),
        }))
    }

    async fn move_goal(
        &self,
        req: Request<MoveGoalRequest>,
    ) -> Result<Response<MoveGoalResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "goal.decide")
            .await?;
        let r = req.into_inner();
        let to = GoalState::parse(&r.to.to_uppercase())
            .ok_or_else(|| Status::invalid_argument("unknown state"))?;
        let goal = id(&r.goal_id, "goal_id")?;
        self.0
            .store
            .transition_goal(goal, to, &principal, &r.note, self.0.clock.now())
            .await
            .map_err(store_err)?;
        Ok(Response::new(MoveGoalResponse {
            state: to.as_str().to_owned(),
        }))
    }

    async fn attest(
        &self,
        req: Request<AttestRequest>,
    ) -> Result<Response<AttestResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "goal.decide")
            .await?;
        let r = req.into_inner();
        let goal = id(&r.goal_id, "goal_id")?;
        let now = self.0.clock.now();
        // Only the owner may vouch that a criterion holds (verified evidence).
        jarvis_store::owner_only(&self.0.store, &principal, now)
            .await
            .map_err(store_err)?;
        self.0
            .store
            .add_goal_evidence(goal, &r.key, r.ok, true, &r.detail, now)
            .await
            .map_err(store_err)?;
        let (met, total) = self.0.store.goal_progress(goal).await.map_err(store_err)?;
        Ok(Response::new(AttestResponse {
            criteria_met: i64::try_from(met).unwrap_or(0),
            criteria_total: i64::try_from(total).unwrap_or(0),
        }))
    }

    async fn list_triggers(
        &self,
        req: Request<ListTriggersRequest>,
    ) -> Result<Response<ListTriggersResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "goal.read")
            .await?;
        let rows = self.0.store.list_triggers().await.map_err(store_err)?;
        Ok(Response::new(ListTriggersResponse {
            triggers: rows
                .into_iter()
                .map(|t| TriggerInfo {
                    trigger_id: t.trigger_id.to_string(),
                    goal_id: t.goal_id.to_string(),
                    goal: t.goal,
                    kind: t.kind,
                    arg: t.arg,
                    source: t.source,
                    enabled: t.enabled,
                    last_fire: t.last_fire,
                    expires: t.expires,
                    fires: t.fires,
                })
                .collect(),
        }))
    }

    async fn add_trigger(
        &self,
        req: Request<AddTriggerRequest>,
    ) -> Result<Response<AddTriggerResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "goal.write")
            .await?;
        let r = req.into_inner();
        let schedule = match r.kind.as_str() {
            "every" => Schedule::Every {
                secs: r.every_seconds,
            },
            "daily" if (0..1440).contains(&r.minute_of_day) => Schedule::Daily {
                minute_of_day: r.minute_of_day,
            },
            _ => {
                return Err(Status::invalid_argument(
                    "a trigger is every N seconds or daily at a minute of the day",
                ));
            }
        };
        let now = self.0.clock.now();
        let days = r.valid_days.clamp(1, 365);
        let t = Trigger {
            source: "schedule".to_owned(),
            predicate: String::new(),
            tz_offset_min: r.tz_offset_min.clamp(-840, 840),
            schedule,
            cooldown_secs: 0,
            expires_at: now.unix_timestamp() + days * 86_400,
        };
        let trigger = self
            .0
            .store
            .create_trigger(id(&r.goal_id, "goal_id")?, &t, &principal, now)
            .await
            .map_err(store_err)?;
        Ok(Response::new(AddTriggerResponse {
            trigger_id: trigger.to_string(),
        }))
    }

    async fn set_trigger(
        &self,
        req: Request<SetTriggerRequest>,
    ) -> Result<Response<SetTriggerResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "goal.write")
            .await?;
        let r = req.into_inner();
        self.0
            .store
            .set_trigger_enabled(
                id(&r.trigger_id, "trigger_id")?,
                r.enabled,
                &principal,
                self.0.clock.now(),
            )
            .await
            .map_err(store_err)?;
        Ok(Response::new(SetTriggerResponse {}))
    }

    async fn autonomy(
        &self,
        req: Request<AutonomyRequest>,
    ) -> Result<Response<AutonomyResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "autonomy.read")
            .await?;
        let (suspended, p) = self.0.store.autonomy_status().await.map_err(store_err)?;
        let since = self.0.clock.now() - time::Duration::hours(24);
        Ok(Response::new(AutonomyResponse {
            suspended,
            quiet_start: p.quiet_start,
            quiet_end: p.quiet_end,
            tz_offset_min: p.tz_offset_min,
            max_runs_per_day: p.max_runs_per_day,
            max_concurrent: p.max_concurrent,
            max_run_secs: p.max_run_secs,
            starts_24h: self.0.store.recent_fires(since).await.map_err(store_err)?,
        }))
    }

    async fn set_autonomy(
        &self,
        req: Request<AutonomySwitchRequest>,
    ) -> Result<Response<AutonomySwitchResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "autonomy.control")
            .await?;
        let now = self.0.clock.now();
        if req.get_ref().suspend {
            let (runs, unknown) = self
                .0
                .store
                .suspend_autonomy(&principal, now)
                .await
                .map_err(store_err)?;
            Ok(Response::new(AutonomySwitchResponse {
                runs_cancelled: runs,
                unknown_effects: unknown,
            }))
        } else {
            self.0
                .store
                .resume_autonomy(&principal, now)
                .await
                .map_err(store_err)?;
            Ok(Response::new(AutonomySwitchResponse {
                runs_cancelled: 0,
                unknown_effects: 0,
            }))
        }
    }
}
