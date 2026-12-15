//! `SystemService.Overview`: owner-only, read-only facts for the dashboard.

use jarvis_contracts::v1::{
    ConnectorInfo, InferenceStatus, OverviewRequest, OverviewResponse,
    system_service_server::SystemService,
};
use tonic::{Request, Response, Status};

use crate::service::Svc;

#[tonic::async_trait]
impl SystemService for Svc {
    async fn overview(
        &self,
        req: Request<OverviewRequest>,
    ) -> Result<Response<OverviewResponse>, Status> {
        // Local owner only: a paired remote device never reads the owner's connector list.
        self.check_peer(&req)?;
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
        }))
    }
}
