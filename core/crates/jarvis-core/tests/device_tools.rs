//! ADR-035 / ADR-029 strict carve-out: the owner on the Core host proposes and dispatches a device tool; the
//! paired device may only claim and report what the Core created for it. Real TLS, gRPC and PostgreSQL.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ClaimDeviceTaskRequest, ControlAction, ControlRequest, DeviceTaskStatus, ExecuteRequest,
    ListRunsRequest, PairRequest, ProposeRequest, ReportDeviceTaskRequest, ToolArg,
    control_service_client::ControlServiceClient,
    device_tool_service_client::DeviceToolServiceClient,
    pairing_service_client::PairingServiceClient, tool_service_client::ToolServiceClient,
};
use jarvis_core::Daemon;
use jarvis_core::tls::{Identity, client_config, fingerprint_hex, server_config};
use jarvis_domain::{Clock, Effect};
use jarvis_store::Store;
use jarvis_testkit::Cluster;
use rustls::pki_types::ServerName;
use time::OffsetDateTime;
use tokio::net::{TcpStream, UnixStream};
use tokio_rustls::TlsConnector;
use tonic::Code;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

struct Env {
    _cl: Cluster,
    store: Store,
    sock: PathBuf,
    addr: SocketAddr,
    server_fp: [u8; 32],
    _tasks: Vec<tokio::task::JoinHandle<()>>,
}

async fn boot() -> Env {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    // The cluster directory was created by this process, so its owner is the current uid (portable, unlike /proc).
    let uid = std::fs::metadata(cl.dir()).unwrap().uid();
    let daemon = Daemon::new(store.clone(), Arc::new(Real), Some(uid));
    daemon.start().await.unwrap();
    let sock = cl.dir().join("core.sock");
    let id = Identity::generate("jarvis-core").unwrap();
    let server_fp = id.fingerprint();
    let listener = jarvis_core::remote::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let tls = server_config(&id).unwrap();
    let (d1, s1) = (daemon.clone(), sock.clone());
    let uds = tokio::spawn(async move {
        d1.serve(&s1, std::future::pending::<()>()).await.unwrap();
    });
    let d2 = daemon.clone();
    let rem = tokio::spawn(async move {
        d2.serve_remote(listener, tls, std::future::pending::<()>())
            .await
            .unwrap();
    });
    for _ in 0..100 {
        if UnixStream::connect(&sock).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Env {
        _cl: cl,
        store,
        sock,
        addr,
        server_fp,
        _tasks: vec![uds, rem],
    }
}

async fn owner(sock: &std::path::Path) -> Channel {
    let p = sock.to_path_buf();
    Endpoint::try_from("http://[::]:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let p = p.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
        }))
        .await
        .unwrap()
}

async fn remote(addr: SocketAddr, device: &Identity, pin: [u8; 32]) -> Channel {
    let cfg = client_config(device, pin).unwrap();
    Endpoint::try_from("http://jarvis-core:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let cfg = cfg.clone();
            async move {
                let tcp = TcpStream::connect(addr).await?;
                let name = ServerName::try_from("jarvis-core").map_err(std::io::Error::other)?;
                let tls = TlsConnector::from(cfg).connect(name, tcp).await?;
                Ok::<_, std::io::Error>(TokioIo::new(tls))
            }
        }))
        .await
        .unwrap()
}

/// Pairs a fresh device as `principal`, with only the rights a device tool flow needs.
async fn paired(e: &Env, principal: &str) -> (Identity, Channel) {
    let mut k = ControlServiceClient::new(owner(&e.sock).await);
    let code = k
        .apply(ControlRequest {
            action: ControlAction::CreatePairing as i32,
            principal_id: principal.into(),
            reason: String::new(),
        })
        .await
        .unwrap()
        .into_inner()
        .pairing_code;
    let dev = Identity::generate(principal).unwrap();
    let ch = remote(e.addr, &dev, e.server_fp).await;
    PairingServiceClient::new(ch.clone())
        .pair(PairRequest { pairing_code: code })
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    for a in [
        "tool.device.volume.set",
        "tool.device.volume.get",
        "tool.runs.read",
        "device.claim",
        "device.report",
    ] {
        e.store
            .add_rule(principal, a, Effect::Allow, now)
            .await
            .unwrap();
    }
    (dev, ch)
}

fn args(v: &[(&str, &str)]) -> Vec<ToolArg> {
    v.iter()
        .map(|(n, x)| ToolArg {
            name: (*n).into(),
            value: (*x).into(),
        })
        .collect()
}

fn propose(p: &str, dev: &str, tool: &str, v: &[(&str, &str)]) -> ProposeRequest {
    ProposeRequest {
        principal_id: p.into(),
        tool: tool.into(),
        args: args(v),
        device_id: dev.into(),
    }
}

fn claim(dev: &str, adapters: &[&str]) -> ClaimDeviceTaskRequest {
    ClaimDeviceTaskRequest {
        device_id: dev.into(),
        wait_seconds: 0,
        adapters: adapters.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn report(
    dev: &str,
    run: &str,
    token: &str,
    status: DeviceTaskStatus,
    observed: &str,
) -> ReportDeviceTaskRequest {
    ReportDeviceTaskRequest {
        device_id: dev.into(),
        run_id: run.into(),
        capability_token: token.into(),
        status: status as i32,
        previous_value: "55".into(),
        observed_value: observed.into(),
        detail: String::new(),
    }
}

async fn state_of(e: &Env, p: &str, run: &str) -> String {
    ToolServiceClient::new(owner(&e.sock).await)
        .list_runs(ListRunsRequest {
            principal_id: p.into(),
            limit: 50,
        })
        .await
        .unwrap()
        .into_inner()
        .runs
        .into_iter()
        .find(|r| r.run_id == run)
        .map(|r| format!("{}|{}", r.state, r.detail))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_dispatches_and_the_device_claims_and_reports_once() {
    let e = boot().await;
    let (dev, ch) = paired(&e, "owner1").await;
    let id = fingerprint_hex(&dev.fingerprint());
    let o = owner(&e.sock).await;
    let mut tools = ToolServiceClient::new(o.clone());
    let mut dt = DeviceToolServiceClient::new(ch.clone());
    for a in [
        "tool.device.volume.set",
        "tool.runs.read",
        "tool.device.volume.get",
    ] {
        e.store
            .add_rule("owner1", a, Effect::Allow, OffsetDateTime::now_utc())
            .await
            .unwrap();
    }

    // Nothing to claim before the owner dispatches.
    let none = dt
        .claim(claim(&id, &["device.volume.set"]))
        .await
        .unwrap()
        .into_inner();
    assert!(!none.has_task);

    let p = tools
        .propose(propose(
            "owner1",
            &id,
            "device.volume.set",
            &[("level", "40")],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((p.state.as_str(), p.requires_approval), ("READY", false));
    // Proposed but not dispatched: still nothing to claim.
    assert!(
        !dt.claim(claim(&id, &["device.volume.set"]))
            .await
            .unwrap()
            .into_inner()
            .has_task
    );
    let x = tools
        .execute(ExecuteRequest {
            principal_id: "owner1".into(),
            run_id: p.run_id.clone(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(x.state, "RUNNING");

    // An adapter the device did not offer is not handed out.
    assert!(
        !dt.claim(claim(&id, &["device.volume.get"]))
            .await
            .unwrap()
            .into_inner()
            .has_task
    );
    let task = dt
        .claim(claim(&id, &["device.volume.set"]))
        .await
        .unwrap()
        .into_inner()
        .task
        .unwrap();
    assert_eq!(task.adapter, "device.volume.set");
    assert_eq!(task.args[0].value, "40");
    // The task is handed out once.
    assert!(
        !dt.claim(claim(&id, &["device.volume.set"]))
            .await
            .unwrap()
            .into_inner()
            .has_task
    );

    // A forged token is refused and does not settle the run.
    let forged = format!("{}0", task.capability_token);
    let r = dt
        .report(report(
            &id,
            &p.run_id,
            &forged,
            DeviceTaskStatus::Succeeded,
            "40",
        ))
        .await
        .unwrap_err();
    assert_eq!(r.code(), Code::PermissionDenied);

    let ok = dt
        .report(report(
            &id,
            &p.run_id,
            &task.capability_token,
            DeviceTaskStatus::Succeeded,
            "40",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (ok.run_state.as_str(), ok.postcondition_ok),
        ("SUCCEEDED", true)
    );
    assert!(
        state_of(&e, "owner1", &p.run_id)
            .await
            .starts_with("SUCCEEDED|previous=55")
    );

    // Replaying the same report finds nothing to settle.
    let again = dt
        .report(report(
            &id,
            &p.run_id,
            &task.capability_token,
            DeviceTaskStatus::Succeeded,
            "40",
        ))
        .await
        .unwrap_err();
    assert_eq!(again.code(), Code::NotFound);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_readback_fails_and_other_devices_and_remote_calls_are_refused() {
    let e = boot().await;
    let (dev, ch) = paired(&e, "owner2").await;
    let (dev2, ch2) = paired(&e, "owner2").await;
    let id = fingerprint_hex(&dev.fingerprint());
    let id2 = fingerprint_hex(&dev2.fingerprint());
    e.store
        .add_rule(
            "owner2",
            "tool.device.volume.set",
            Effect::Allow,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let mut tools = ToolServiceClient::new(owner(&e.sock).await);
    let mut dt = DeviceToolServiceClient::new(ch.clone());

    // The device cannot propose, execute or cancel anything itself.
    let mut remote_tools = ToolServiceClient::new(ch.clone());
    let refused = remote_tools
        .propose(propose(
            "owner2",
            &id,
            "device.volume.set",
            &[("level", "10")],
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::PermissionDenied);

    // Bad arguments, unknown tool and an unpaired device id never create a run.
    for (dev_id, tool, a) in [
        (id.as_str(), "device.volume.set", vec![("level", "101")]),
        (
            id.as_str(),
            "device.volume.set",
            vec![("level", "5"), ("x", "1")],
        ),
        (id.as_str(), "device.format.disk", vec![]),
        (
            "not-a-fingerprint",
            "device.volume.set",
            vec![("level", "5")],
        ),
        (&"0".repeat(64), "device.volume.set", vec![("level", "5")]),
    ] {
        let r = tools
            .propose(propose("owner2", dev_id, tool, &a))
            .await
            .unwrap_err();
        assert!(
            matches!(
                r.code(),
                Code::InvalidArgument | Code::PermissionDenied | Code::FailedPrecondition
            ),
            "{tool} {dev_id}: {r:?}"
        );
    }

    let p = tools
        .propose(propose(
            "owner2",
            &id,
            "device.volume.set",
            &[("level", "30")],
        ))
        .await
        .unwrap()
        .into_inner();
    tools
        .execute(ExecuteRequest {
            principal_id: "owner2".into(),
            run_id: p.run_id.clone(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Another paired device cannot claim it, nor impersonate this one.
    let mut other = DeviceToolServiceClient::new(ch2.clone());
    assert!(
        !other
            .claim(claim(&id2, &["device.volume.set"]))
            .await
            .unwrap()
            .into_inner()
            .has_task
    );
    let imp = other
        .claim(claim(&id, &["device.volume.set"]))
        .await
        .unwrap_err();
    assert_eq!(imp.code(), Code::PermissionDenied);

    let task = dt
        .claim(claim(&id, &["device.volume.set"]))
        .await
        .unwrap()
        .into_inner()
        .task
        .unwrap();
    // The other device cannot report for it either.
    let steal = other
        .report(report(
            &id2,
            &p.run_id,
            &task.capability_token,
            DeviceTaskStatus::Succeeded,
            "30",
        ))
        .await
        .unwrap_err();
    assert_eq!(steal.code(), Code::NotFound);

    // The device says it worked but reads back another value: the run fails.
    let bad = dt
        .report(report(
            &id,
            &p.run_id,
            &task.capability_token,
            DeviceTaskStatus::Succeeded,
            "99",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (bad.run_state.as_str(), bad.postcondition_ok),
        ("FAILED", false)
    );
    assert!(
        state_of(&e, "owner2", &p.run_id)
            .await
            .contains("postcondition_failed")
    );
}
