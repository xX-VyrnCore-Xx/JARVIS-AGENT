//! `SecurityService`: what the owner needs to see to trust the machine (REQ-SEC-*, REQ-INC-*): the audit chain re-verified on
//! demand, open incidents, and the devices bound to the Core, with the power to revoke one.

use jarvis_contracts::v1::{
    AuditLineInfo, AuditRequest, AuditResponse, DeviceInfo, DevicesRequest, DevicesResponse,
    IncidentInfo, IncidentsRequest, IncidentsResponse, RevokeDeviceByPrintRequest,
    RevokeDeviceByPrintResponse, security_service_server::SecurityService,
};
use jarvis_store::StoreError;
use tonic::{Request, Response, Status};

use crate::service::Svc;

fn unavailable(_: StoreError) -> Status {
    Status::unavailable("the store is not available")
}

#[tonic::async_trait]
impl SecurityService for Svc {
    async fn audit(&self, req: Request<AuditRequest>) -> Result<Response<AuditResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "security.read")
            .await?;
        let store = &self.0.store;
        // The whole chain is re-walked: any edit, gap, reorder or truncation is reported, never smoothed over.
        let (intact, records, problem) = match store.verify_audit(None).await {
            Ok(r) => (true, r.records, String::new()),
            Err(StoreError::AuditViolation(why)) => (false, 0, why.to_owned()),
            Err(e) => return Err(unavailable(e)),
        };
        let tail = store
            .audit_tail(i64::from(req.get_ref().limit.max(1)))
            .await
            .map_err(unavailable)?;
        Ok(Response::new(AuditResponse {
            intact,
            records,
            problem,
            tail: tail
                .into_iter()
                .map(|l| AuditLineInfo {
                    seq: l.seq,
                    at: l.at,
                    actor: l.actor,
                    action: l.action,
                    subject: l.subject,
                    outcome: l.outcome,
                })
                .collect(),
        }))
    }

    async fn incidents(
        &self,
        req: Request<IncidentsRequest>,
    ) -> Result<Response<IncidentsResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "security.read")
            .await?;
        let rows = self.0.store.incident_queue().await.map_err(unavailable)?;
        Ok(Response::new(IncidentsResponse {
            incidents: rows
                .into_iter()
                .map(|i| IncidentInfo {
                    incident_id: i.incident_id.to_string(),
                    alert_id: i.alert_id.to_string(),
                    state: i.state,
                    severity: i.severity,
                })
                .collect(),
        }))
    }

    async fn devices(
        &self,
        req: Request<DevicesRequest>,
    ) -> Result<Response<DevicesResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "security.read")
            .await?;
        let rows = self.0.store.list_devices().await.map_err(unavailable)?;
        Ok(Response::new(DevicesResponse {
            devices: rows
                .into_iter()
                .map(|d| DeviceInfo {
                    short: d.short,
                    fingerprint: d.fingerprint,
                    principal: d.principal,
                    paired_at: d.paired_at,
                    revoked_at: d.revoked_at,
                })
                .collect(),
        }))
    }

    async fn revoke_device(
        &self,
        req: Request<RevokeDeviceByPrintRequest>,
    ) -> Result<Response<RevokeDeviceByPrintResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "security.devices")
            .await?;
        let now = self.0.clock.now();
        jarvis_store::owner_only(&self.0.store, &principal, now)
            .await
            .map_err(|_| Status::permission_denied("only the owner device may revoke a device"))?;
        let hex = &req.get_ref().fingerprint;
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .filter_map(|i| {
                hex.get(i..i + 2)
                    .and_then(|p| u8::from_str_radix(p, 16).ok())
            })
            .collect();
        let print: [u8; 32] = bytes
            .try_into()
            .map_err(|_| Status::invalid_argument("fingerprint"))?;
        let revoked = self
            .0
            .store
            .revoke_device(&print, now)
            .await
            .map_err(unavailable)?;
        Ok(Response::new(RevokeDeviceByPrintResponse { revoked }))
    }
}

/// Remote view of this service: reads pass to the normal handlers (default-deny policy, the device acts only as itself); every
/// other call is refused before any policy is consulted (ADR-029).
#[derive(Clone)]
pub(crate) struct ReadOnlySecurity(pub(crate) Svc);

#[tonic::async_trait]
impl jarvis_contracts::v1::security_service_server::SecurityService for ReadOnlySecurity {
    async fn audit(
        &self,
        req: tonic::Request<jarvis_contracts::v1::AuditRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::AuditResponse>, tonic::Status> {
        <Svc as jarvis_contracts::v1::security_service_server::SecurityService>::audit(&self.0, req)
            .await
    }

    async fn incidents(
        &self,
        req: tonic::Request<jarvis_contracts::v1::IncidentsRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::IncidentsResponse>, tonic::Status> {
        <Svc as jarvis_contracts::v1::security_service_server::SecurityService>::incidents(
            &self.0, req,
        )
        .await
    }

    async fn devices(
        &self,
        req: tonic::Request<jarvis_contracts::v1::DevicesRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::DevicesResponse>, tonic::Status> {
        <Svc as jarvis_contracts::v1::security_service_server::SecurityService>::devices(
            &self.0, req,
        )
        .await
    }

    async fn revoke_device(
        &self,
        _: tonic::Request<jarvis_contracts::v1::RevokeDeviceByPrintRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::RevokeDeviceByPrintResponse>, tonic::Status>
    {
        Err(tonic::Status::permission_denied(
            "security settings can only be changed on the Core host",
        ))
    }
}
