//! `SystemService.Overview`: owner-only, read-only facts for the dashboard.

use jarvis_contracts::v1::{
    ConnectorInfo, EngineStatus, InferenceStatus, OverviewRequest, OverviewResponse,
    system_service_server::SystemService,
};
use tonic::{Request, Response, Status};

use crate::service::Svc;

/// When this process started serving; initialised when the Daemon is created.
pub(crate) static BOOTED: std::sync::LazyLock<std::time::Instant> =
    std::sync::LazyLock::new(std::time::Instant::now);

#[tonic::async_trait]
impl SystemService for Svc {
    async fn overview(
        &self,
        req: Request<OverviewRequest>,
    ) -> Result<Response<OverviewResponse>, Status> {
        // The local owner, or a paired device whose policy allows `system.read` (it acts only as itself).
        if let crate::service::Caller::Device { principal, .. } = self.caller(&req).await? {
            crate::stream::authorize(&self.0, &principal, "system.read").await?;
        } else {
            self.check_peer(&req)?;
        }
        let d = &self.0;
        let connectors = d.store.list_connectors().await.unwrap_or_default();
        let inference = match d.inference_info.get() {
            None => InferenceStatus::default(),
            Some(i) => InferenceStatus {
                configured: d.inference.get().is_some(),
                provider: i.provider.clone(),
                model_id: i.model_id.clone(),
                connector_enabled: connectors
                    .iter()
                    .any(|c| c.host == i.host && c.port == i.port && c.enabled),
                requests_total: d.counters().get("inference.requests").copied().unwrap_or(0),
                requests_last_minute: u64::from(d.model_requests_last_minute()),
                in_flight: d.model_in_flight(),
            },
        };
        let now = d.clock.now();
        let pending = d.store.pending_approvals(now).await.unwrap_or(0);
        let size = d.store.database_size_bytes().await.ok();
        let started = std::time::Instant::now();
        let facts = d.store.engine_facts(now).await;
        let ping = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
        let facts_ok = facts.is_ok();
        let f = facts.unwrap_or_default();
        let suspended = d.store.autonomy_status().await.is_ok_and(|(s, _)| s);
        Ok(Response::new(OverviewResponse {
            inference: Some(inference),
            connectors: connectors
                .into_iter()
                .map(|c| ConnectorInfo {
                    host: c.host,
                    port: u32::from(c.port),
                    purposes: c.purposes,
                    enabled: c.enabled,
                })
                .collect(),
            pending_approvals: u32::try_from(pending).unwrap_or(0),
            database_size_known: size.is_some(),
            database_size_bytes: size.and_then(|s| u64::try_from(s).ok()).unwrap_or(0),
            engine: Some(EngineStatus {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                uptime_secs: BOOTED.elapsed().as_secs(),
                database_ping_ms: if facts_ok { ping } else { 0 },
                database_ok: facts_ok,
                memories: f.memories,
                agents_approved: u32::try_from(f.agents_approved).unwrap_or(u32::MAX),
                agents_total: u32::try_from(f.agents_total).unwrap_or(u32::MAX),
                goals_active: u32::try_from(f.goals_active).unwrap_or(u32::MAX),
                goals_total: u32::try_from(f.goals_total).unwrap_or(u32::MAX),
                tool_runs_24h: f.tool_runs_24h,
                audit_records: f.audit_records,
                autonomy_suspended: suspended,
            }),
        }))
    }
}
