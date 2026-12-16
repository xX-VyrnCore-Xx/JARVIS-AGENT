//! `AutomationService`: the owner's goals, the schedules that start them and the kill switch (REQ-GOAL-*, REQ-AUT-*).
//! Every decision that gives something power (approving a goal, adding a trigger, resuming autonomy) is the owner device's
//! alone; the Core refuses it for any other principal regardless of what the interface sends.

use jarvis_contracts::v1::{
    AddTriggerRequest, AddTriggerResponse, AttestRequest, AttestResponse, AutonomyRequest,
    AutonomyResponse, AutonomySwitchRequest, AutonomySwitchResponse, CapabilityLevel,
    CreateGoalRequest, CreateGoalResponse, GoalInfo, GoalStepInfo, ListGoalsRequest,
    ListGoalsResponse, ListTriggersRequest, ListTriggersResponse, MoveGoalRequest,
    MoveGoalResponse, RunGoalNowRequest, RunGoalNowResponse, SetLevelRequest, SetLevelResponse,
    SetPolicyRequest, SetPolicyResponse, SetTriggerRequest, SetTriggerResponse, StepResultInfo,
    TriggerInfo, automation_service_server::AutomationService,
};
use jarvis_domain::Scope;
use jarvis_domain::autonomy::{GoalDraft, GoalState, Hold, Schedule, Trigger};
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

/// Steps an autonomous run may perform: read-only, low-risk tools named in the goal's own scope, with valid arguments, each
/// tied (optionally) to a criterion the goal really has. Fixed once the goal exists.
fn validate_steps(
    specs: &[jarvis_contracts::v1::GoalStepSpec],
    draft: &GoalDraft,
) -> Result<Vec<jarvis_store::StepDef>, Status> {
    use jarvis_domain::tool::{self, Risk, SideEffect};
    if specs.len() > 8 {
        return Err(Status::invalid_argument("at most 8 steps"));
    }
    let mut out = Vec::new();
    for (i, sp) in specs.iter().enumerate() {
        let m = tool::manifest(&sp.tool)
            .ok_or_else(|| Status::invalid_argument("unknown tool in a step"))?;
        if m.side_effect != SideEffect::None || m.risk != Risk::Low {
            return Err(Status::invalid_argument(
                "autonomous steps must be read-only tools",
            ));
        }
        if !draft.scope.actions().contains(&format!("tool.{}", sp.tool)) {
            return Err(Status::invalid_argument(
                "a step uses a tool outside the goal's scope",
            ));
        }
        let mut args: Vec<(String, String)> = sp
            .args
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        args.sort();
        tool::validate(m, &args)
            .map_err(|_| Status::invalid_argument("a step has invalid arguments"))?;
        if !sp.criterion_key.is_empty()
            && !draft.criteria.iter().any(|(k, _)| *k == sp.criterion_key)
        {
            return Err(Status::invalid_argument(
                "a step names a criterion the goal does not have",
            ));
        }
        out.push(jarvis_store::StepDef {
            ord: i16::try_from(i + 1).unwrap_or(1),
            tool: sp.tool.clone(),
            args,
            criterion: (!sp.criterion_key.is_empty()).then(|| sp.criterion_key.clone()),
        });
    }
    Ok(out)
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
        let mut out = Vec::with_capacity(goals.len());
        for g in goals {
            let steps = self
                .0
                .store
                .goal_steps(g.goal_id)
                .await
                .map_err(store_err)?;
            let results = self
                .0
                .store
                .goal_results(g.goal_id, 12)
                .await
                .map_err(store_err)?;
            out.push(GoalInfo {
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
                steps: steps
                    .into_iter()
                    .map(|st| GoalStepInfo {
                        ord: i32::from(st.ord),
                        tool: st.tool,
                        args: st
                            .args
                            .iter()
                            .map(|(k, v)| format!("{k}={v}"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        criterion_key: st.criterion.unwrap_or_default(),
                    })
                    .collect(),
                results: results
                    .into_iter()
                    .map(|r| StepResultInfo {
                        run_id: r.run_id.to_string(),
                        ord: i32::from(r.ord),
                        tool: r.tool,
                        state: r.state,
                        detail: r.detail,
                        at: r.at,
                    })
                    .collect(),
            });
        }
        Ok(Response::new(ListGoalsResponse { goals: out }))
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
        let steps = validate_steps(&r.steps, &draft)?;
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
        if !steps.is_empty()
            && let Err(e) = self.0.store.add_goal_steps(goal, &steps).await
        {
            // A goal whose steps could not be stored must not exist half-made.
            let _ = self
                .0
                .store
                .transition_goal(
                    goal,
                    GoalState::Cancelled,
                    &principal,
                    "steps not stored",
                    self.0.clock.now(),
                )
                .await;
            return Err(store_err(e));
        }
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

    async fn run_goal_now(
        &self,
        req: Request<RunGoalNowRequest>,
    ) -> Result<Response<RunGoalNowResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "goal.activate")
            .await?;
        let r = req.into_inner();
        let goal = id(&r.goal_id, "goal_id")?;
        let now = self.0.clock.now();
        // A manual start is an event trigger of its own source, so it is counted, rate-limited (one a minute) and gated
        // exactly like an automatic start. The same trigger is reused while it is valid.
        let trigger = match self
            .0
            .store
            .find_trigger(goal, "manual", now)
            .await
            .map_err(store_err)?
        {
            Some(t) => t,
            None => {
                let t = Trigger {
                    source: "manual".to_owned(),
                    predicate: String::new(),
                    tz_offset_min: 0,
                    schedule: Schedule::Event,
                    cooldown_secs: 60,
                    expires_at: now.unix_timestamp() + 30 * 86_400,
                };
                self.0
                    .store
                    .create_trigger(goal, &t, &principal, now)
                    .await
                    .map_err(store_err)?
            }
        };
        let key = format!("manual:{}", Uuid::new_v4());
        let outcome = self
            .0
            .store
            .fire_trigger(trigger, &key, now)
            .await
            .map_err(store_err)?;
        let (outcome, run_id, reason) = match outcome {
            jarvis_store::FireOutcome::Started(run) => {
                let d = self.0.clone();
                tokio::spawn(async move { d.run_goal_steps(run).await });
                ("started", run.to_string(), String::new())
            }
            jarvis_store::FireOutcome::Duplicate => {
                ("duplicate", String::new(), "already started".to_owned())
            }
            jarvis_store::FireOutcome::Held(h) => (
                "held",
                String::new(),
                match h {
                    Hold::Suspended => "autonomy is suspended",
                    Hold::QuietHours => "quiet hours",
                    Hold::BudgetExhausted => "the daily limit is used up",
                    Hold::Concurrency => "too many runs are live",
                    Hold::Cooldown => "wait a minute between manual runs",
                    Hold::Expired => "the schedule expired",
                    Hold::GoalBudget => "the goal's own run budget is used up",
                }
                .to_owned(),
            ),
            jarvis_store::FireOutcome::Skipped(why) => ("skipped", String::new(), why.to_owned()),
        };
        Ok(Response::new(RunGoalNowResponse {
            outcome: outcome.to_owned(),
            run_id,
            reason,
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
            "event" => Schedule::Event,
            _ => {
                return Err(Status::invalid_argument(
                    "a trigger is every N seconds, daily at a minute of the day, or on a file event",
                ));
            }
        };
        let (source, predicate, cooldown) = if r.kind == "event" {
            let d = r.event_dir.trim();
            let ok = d.len() <= 200
                && !d.starts_with('/')
                && !d.split('/').any(|c| c == ".." || c.contains('='))
                && d.chars().all(|c| !c.is_control());
            if !ok {
                return Err(Status::invalid_argument(
                    "event_dir must be a relative workspace folder",
                ));
            }
            // A burst of saves is one occasion: at most one run a minute per trigger.
            (
                "file.changed".to_owned(),
                if d.is_empty() {
                    String::new()
                } else {
                    format!("dir={d}")
                },
                60,
            )
        } else {
            ("schedule".to_owned(), String::new(), 0)
        };
        let now = self.0.clock.now();
        let days = r.valid_days.clamp(1, 365);
        let t = Trigger {
            source,
            predicate,
            tz_offset_min: r.tz_offset_min.clamp(-840, 840),
            schedule,
            cooldown_secs: cooldown,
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
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "autonomy.read")
            .await?;
        let (suspended, p) = self.0.store.autonomy_status().await.map_err(store_err)?;
        let since = self.0.clock.now() - time::Duration::hours(24);
        let mut levels = Vec::new();
        for m in jarvis_domain::tool::MANIFESTS.iter().filter(|m| {
            m.side_effect == jarvis_domain::tool::SideEffect::None
                && m.risk == jarvis_domain::tool::Risk::Low
        }) {
            let cap = format!("tool.{}", m.name);
            let l = self
                .0
                .store
                .autonomy_level(&principal, &cap)
                .await
                .map_err(store_err)?;
            levels.push(CapabilityLevel {
                capability: cap,
                level: i32::from(l.as_u8()),
            });
        }
        Ok(Response::new(AutonomyResponse {
            suspended,
            quiet_start: p.quiet_start,
            quiet_end: p.quiet_end,
            tz_offset_min: p.tz_offset_min,
            max_runs_per_day: p.max_runs_per_day,
            max_concurrent: p.max_concurrent,
            max_run_secs: p.max_run_secs,
            starts_24h: self.0.store.recent_fires(since).await.map_err(store_err)?,
            levels,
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

    async fn set_level(
        &self,
        req: Request<SetLevelRequest>,
    ) -> Result<Response<SetLevelResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "autonomy.control")
            .await?;
        let r = req.into_inner();
        // Autonomy is only ever granted for read-only, low-risk tools; a write can never be made autonomous here.
        let allowed = r
            .capability
            .strip_prefix("tool.")
            .and_then(jarvis_domain::tool::manifest)
            .is_some_and(|m| {
                m.side_effect == jarvis_domain::tool::SideEffect::None
                    && m.risk == jarvis_domain::tool::Risk::Low
            });
        if !allowed {
            return Err(Status::invalid_argument(
                "autonomy can only be granted for read-only tools",
            ));
        }
        let level = u8::try_from(r.level)
            .ok()
            .and_then(jarvis_domain::autonomy::Level::from_u8)
            .ok_or_else(|| Status::invalid_argument("level must be 0..5"))?;
        self.0
            .store
            .set_autonomy_level(
                &principal,
                &r.capability,
                level,
                &principal,
                self.0.clock.now(),
            )
            .await
            .map_err(store_err)?;
        Ok(Response::new(SetLevelResponse {}))
    }

    async fn set_policy(
        &self,
        req: Request<SetPolicyRequest>,
    ) -> Result<Response<SetPolicyResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "autonomy.control")
            .await?;
        let r = req.into_inner();
        let ok = (0..1440).contains(&r.quiet_start)
            && (0..1440).contains(&r.quiet_end)
            && (-840..=840).contains(&r.tz_offset_min)
            && (1..=200).contains(&r.max_runs_per_day)
            && (1..=8).contains(&r.max_concurrent)
            && (10..=3600).contains(&r.max_run_secs);
        if !ok {
            return Err(Status::invalid_argument(
                "limits out of range: 1-200 runs a day, 1-8 at once, 10-3600 seconds each",
            ));
        }
        let p = jarvis_domain::autonomy::AutonomyPolicy {
            quiet_start: r.quiet_start,
            quiet_end: r.quiet_end,
            tz_offset_min: r.tz_offset_min,
            max_runs_per_day: r.max_runs_per_day,
            max_concurrent: r.max_concurrent,
            max_run_secs: r.max_run_secs,
        };
        self.0
            .store
            .set_autonomy_policy(&p, &principal, self.0.clock.now())
            .await
            .map_err(store_err)?;
        Ok(Response::new(SetPolicyResponse {}))
    }
}

/// What a paired remote device may do with goals: look, never change. Approving a goal, adding a trigger, starting a run and
/// every autonomy control stay on the Core host, whatever the device's policy rules say, because a stolen device must not be
/// able to give the Core power or switch the kill switch off (ADR-029).
#[derive(Clone)]
pub(crate) struct ReadOnlyAutomation(pub(crate) Svc);

fn host_only<T>() -> Result<Response<T>, Status> {
    Err(Status::permission_denied(
        "goals and autonomy can only be changed on the Core host",
    ))
}

#[tonic::async_trait]
impl AutomationService for ReadOnlyAutomation {
    async fn list_goals(
        &self,
        req: Request<ListGoalsRequest>,
    ) -> Result<Response<ListGoalsResponse>, Status> {
        AutomationService::list_goals(&self.0, req).await
    }

    async fn list_triggers(
        &self,
        req: Request<ListTriggersRequest>,
    ) -> Result<Response<ListTriggersResponse>, Status> {
        AutomationService::list_triggers(&self.0, req).await
    }

    async fn autonomy(
        &self,
        req: Request<AutonomyRequest>,
    ) -> Result<Response<AutonomyResponse>, Status> {
        AutomationService::autonomy(&self.0, req).await
    }

    async fn create_goal(
        &self,
        _: Request<CreateGoalRequest>,
    ) -> Result<Response<CreateGoalResponse>, Status> {
        host_only()
    }

    async fn move_goal(
        &self,
        _: Request<MoveGoalRequest>,
    ) -> Result<Response<MoveGoalResponse>, Status> {
        host_only()
    }

    async fn attest(&self, _: Request<AttestRequest>) -> Result<Response<AttestResponse>, Status> {
        host_only()
    }

    async fn add_trigger(
        &self,
        _: Request<AddTriggerRequest>,
    ) -> Result<Response<AddTriggerResponse>, Status> {
        host_only()
    }

    async fn run_goal_now(
        &self,
        _: Request<RunGoalNowRequest>,
    ) -> Result<Response<RunGoalNowResponse>, Status> {
        host_only()
    }

    async fn set_trigger(
        &self,
        _: Request<SetTriggerRequest>,
    ) -> Result<Response<SetTriggerResponse>, Status> {
        host_only()
    }

    async fn set_autonomy(
        &self,
        _: Request<AutonomySwitchRequest>,
    ) -> Result<Response<AutonomySwitchResponse>, Status> {
        host_only()
    }

    async fn set_level(
        &self,
        _: Request<SetLevelRequest>,
    ) -> Result<Response<SetLevelResponse>, Status> {
        host_only()
    }

    async fn set_policy(
        &self,
        _: Request<SetPolicyRequest>,
    ) -> Result<Response<SetPolicyResponse>, Status> {
        host_only()
    }
}
