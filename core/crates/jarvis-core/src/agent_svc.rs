//! `AgentService`: the owner reviews, approves, rejects and revokes the sub-agents (REQ-CAT-*, REQ-GOV-003).
//! Approval is bound to the digest the owner reviewed; an agent or remote device can never decide.

use jarvis_contracts::v1::{
    AgentInfo, DecideAgentRequest, DecideAgentResponse, ListAgentsRequest, ListAgentsResponse,
    agent_service_server::AgentService,
};
use jarvis_store::StoreError;
use tonic::{Request, Response, Status};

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
        _ => Status::unavailable("the store is not available"),
    }
}

#[tonic::async_trait]
impl AgentService for Svc {
    async fn list(
        &self,
        req: Request<ListAgentsRequest>,
    ) -> Result<Response<ListAgentsResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "agent.read")
            .await?;
        let rows = self.0.store.list_agents().await.map_err(store_err)?;
        Ok(Response::new(ListAgentsResponse {
            agents: rows
                .into_iter()
                .map(|r| AgentInfo {
                    agent_id: r.agent_id,
                    version: u32::try_from(r.version).unwrap_or(0),
                    digest: r.digest,
                    state: r.state,
                    purpose: r.purpose,
                    tools: r.tools,
                    data_scopes: r.scopes,
                    model: r.model,
                    supervisor: r.supervisor,
                    max_tool_calls: r.tool_calls,
                    max_seconds: r.seconds,
                })
                .collect(),
        }))
    }

    async fn decide(
        &self,
        req: Request<DecideAgentRequest>,
    ) -> Result<Response<DecideAgentResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "agent.decide")
            .await?;
        let r = req.into_inner();
        let now = self.0.clock.now();
        let store = &self.0.store;
        let cancelled = match r.decision.as_str() {
            "approve" | "reject" => {
                store
                    .decide_agent(
                        &r.agent_id,
                        r.version,
                        &r.reviewed_digest,
                        r.decision == "approve",
                        &principal,
                        now,
                    )
                    .await
                    .map_err(store_err)?;
                0
            }
            "revoke" => store
                .revoke_agent(&r.agent_id, r.version, &principal, now)
                .await
                .map_err(store_err)?,
            _ => {
                return Err(Status::invalid_argument(
                    "decision must be approve, reject or revoke",
                ));
            }
        };
        let state = store
            .agent_registry_state(&r.agent_id, r.version)
            .await
            .map_err(store_err)?
            .map_or("", |s| s.as_str())
            .to_owned();
        Ok(Response::new(DecideAgentResponse {
            state,
            cancelled_runs: cancelled,
        }))
    }
}

/// Remote view of this service: reads pass to the normal handlers (default-deny policy, the device acts only as itself); every
/// other call is refused before any policy is consulted (ADR-029).
#[derive(Clone)]
pub(crate) struct ReadOnlyAgents(pub(crate) Svc);

#[tonic::async_trait]
impl jarvis_contracts::v1::agent_service_server::AgentService for ReadOnlyAgents {
    async fn list(
        &self,
        req: tonic::Request<jarvis_contracts::v1::ListAgentsRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ListAgentsResponse>, tonic::Status> {
        <Svc as jarvis_contracts::v1::agent_service_server::AgentService>::list(&self.0, req).await
    }

    async fn decide(
        &self,
        _: tonic::Request<jarvis_contracts::v1::DecideAgentRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::DecideAgentResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "agents can only be changed on the Core host",
        ))
    }
}
