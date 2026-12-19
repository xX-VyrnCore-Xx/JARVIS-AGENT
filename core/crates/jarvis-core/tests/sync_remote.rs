//! Two real Cores (own PostgreSQL, own data key, own certificate) exchange memory over mutually authenticated TLS (ADR-049).
//! Only a device paired as the dedicated sync principal may call the service.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ControlAction, ControlRequest, PairRequest, SyncBundle,
    control_service_client::ControlServiceClient, pairing_service_client::PairingServiceClient,
    sync_service_client::SyncServiceClient,
};
use jarvis_core::Daemon;
use jarvis_core::sync_svc::{Peer, exchange_once};
use jarvis_core::tls::{Identity, client_config, server_config};
use jarvis_crypto::{Cipher, Keyring};
use jarvis_domain::{Clock, Effect};
use jarvis_store::{NewMemory, PrincipalKind, Store};
use jarvis_testkit::Cluster;
use rustls::pki_types::ServerName;
use time::OffsetDateTime;
use tokio::net::{TcpStream, UnixStream};
use tokio_rustls::TlsConnector;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

struct Core {
    _cl: Cluster,
    store: Store,
    daemon: Arc<Daemon>,
    sock: std::path::PathBuf,
    addr: SocketAddr,
    fingerprint: [u8; 32],
    _tasks: Vec<tokio::task::JoinHandle<()>>,
}

async fn boot(owner: &str) -> Core {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8)
        .unwrap()
        .with_cipher(Arc::new(Cipher::new(Keyring::generate(1).unwrap())));
    let daemon = Daemon::new(store.clone(), Arc::new(Real), None);
    daemon.start().await.unwrap();
    store
        .register_principal(owner, PrincipalKind::OwnerDevice, OffsetDateTime::now_utc())
        .await
        .unwrap();
    daemon.set_sync_owner(owner).unwrap();
    let sock = cl.dir().join("core.sock");
    let id = Identity::generate("jarvis-core").unwrap();
    let fingerprint = id.fingerprint();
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
    Core {
        _cl: cl,
        store,
        daemon,
        sock,
        addr,
        fingerprint,
        _tasks: vec![uds, rem],
    }
}

async fn owner_channel(sock: &Path) -> Channel {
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

async fn remote(core: &Core, device: &Identity) -> Channel {
    let cfg = client_config(device, core.fingerprint).unwrap();
    let addr = core.addr;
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

async fn pair_as(core: &Core, principal: &str, device: &Identity) {
    let code = ControlServiceClient::new(owner_channel(&core.sock).await)
        .apply(ControlRequest {
            action: ControlAction::CreatePairing as i32,
            principal_id: principal.into(),
            reason: String::new(),
        })
        .await
        .unwrap()
        .into_inner()
        .pairing_code;
    let got = PairingServiceClient::new(remote(core, device).await)
        .pair(PairRequest { pairing_code: code })
        .await
        .unwrap()
        .into_inner()
        .principal_id;
    assert_eq!(got, principal);
}

fn memory<'a>(owner: &'a str, content: &'a str) -> NewMemory<'a> {
    NewMemory {
        principal: owner,
        mtype: "user",
        scope: "global",
        classification: "internal",
        content,
        source_kind: "owner_stated",
        source_ref: "chat:turn-1",
        confirmed: true,
        confidence: None,
        retention_days: None,
        valid_until: None,
    }
}

async fn contents(core: &Core, owner: &str) -> Vec<String> {
    let mut v: Vec<String> = core
        .store
        .export_memories(owner)
        .await
        .unwrap()
        .into_iter()
        .map(|(m, _)| m.content)
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn two_cores_exchange_over_mtls_and_only_the_sync_principal_may_call() {
    let mac = boot("owner-mac").await;
    let win = boot("owner-win").await;
    let now = OffsetDateTime::now_utc();
    mac.store
        .remember(&memory("owner-mac", "prefers green tea"), now)
        .await
        .unwrap();
    win.store
        .remember(&memory("owner-win", "works at night"), now)
        .await
        .unwrap();

    // The Windows Core is paired with the Mac Core as the dedicated sync principal, which may do nothing else.
    let device = Arc::new(Identity::generate("windows-core").unwrap());
    pair_as(&mac, "sync-peer", &device).await;
    mac.store
        .add_rule("sync-peer", "sync.exchange", Effect::Allow, now)
        .await
        .unwrap();

    let peer = Peer {
        addr: mac.addr,
        fingerprint: mac.fingerprint,
        identity: device.clone(),
        principal: "sync-peer".into(),
    };
    exchange_once(&win.daemon, &peer).await.unwrap();
    let both = vec!["prefers green tea".to_owned(), "works at night".to_owned()];
    assert_eq!(contents(&win, "owner-win").await, both);
    assert_eq!(contents(&mac, "owner-mac").await, both);

    // Idempotent and still working a second time.
    exchange_once(&win.daemon, &peer).await.unwrap();
    assert_eq!(contents(&mac, "owner-mac").await, both);

    // Deleting on the Windows side deletes on the Mac side at the next exchange.
    let night = win.store.export_memories("owner-win").await.unwrap();
    let night = night
        .iter()
        .find(|(m, _)| m.content == "works at night")
        .unwrap()
        .0
        .memory_id;
    win.store
        .forget_memory("owner-win", night, OffsetDateTime::now_utc())
        .await
        .unwrap();
    exchange_once(&win.daemon, &peer).await.unwrap();
    assert_eq!(
        contents(&mac, "owner-mac").await,
        vec!["prefers green tea".to_owned()]
    );

    // A device paired as the owner (a phone) is not the sync principal and cannot write memory through this door.
    let phone = Identity::generate("phone").unwrap();
    pair_as(&mac, "owner-mac", &phone).await;
    let denied = SyncServiceClient::new(remote(&mac, &phone).await)
        .exchange(SyncBundle {
            principal_id: "owner-mac".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(denied.code(), tonic::Code::PermissionDenied);
    // The sync device cannot claim another principal either.
    let lie = SyncServiceClient::new(remote(&mac, &device).await)
        .exchange(SyncBundle {
            principal_id: "owner-mac".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(lie.code(), tonic::Code::PermissionDenied);
    // An unpaired certificate gets nothing at all.
    let stranger = Identity::generate("stranger").unwrap();
    let nobody = SyncServiceClient::new(remote(&mac, &stranger).await)
        .exchange(SyncBundle {
            principal_id: "sync-peer".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(nobody.code(), tonic::Code::Unauthenticated);
    assert_eq!(
        contents(&mac, "owner-mac").await,
        vec!["prefers green tea".to_owned()]
    );
}
