//! M04 acceptance: an authorized file workflow with diff, approval and postcondition, through the
//! real `jarvis-core` binary, real gRPC and real PostgreSQL (REQ-TOOL-001..003, REQ-TOOL-005,
//! REQ-EXE-001, REQ-EXE-003, REQ-EXE-006). Negative paths are first-class.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ApproveRequest, ExecuteRequest, ProposeRequest, ReadyRequest, ToolArg,
    health_service_client::HealthServiceClient, tool_service_client::ToolServiceClient,
};
use jarvis_domain::Effect;
use jarvis_domain::tool::sha256_hex;
use jarvis_store::{NewRun, PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::net::UnixStream;
use tonic::Code;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

fn spawn_core(cl: &Cluster, sock: &Path, keys: &Path, ws: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3"])
        .arg("--key-file")
        .arg(keys)
        .arg("--workspace-root")
        .arg(ws)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

async fn connect(sock: &Path) -> Channel {
    let start = Instant::now();
    loop {
        let p = sock.to_path_buf();
        let attempt = Endpoint::try_from("http://[::]:50051")
            .unwrap()
            .connect_with_connector(service_fn(move |_| {
                let p = p.clone();
                async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
            }))
            .await;
        if let Ok(ch) = attempt
            && HealthServiceClient::new(ch.clone())
                .ready(ReadyRequest {})
                .await
                .is_ok_and(|r| r.into_inner().ready)
        {
            return ch;
        }
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "Core did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn args(v: &[(&str, &str)]) -> Vec<ToolArg> {
    v.iter()
        .map(|(n, x)| ToolArg {
            name: (*n).into(),
            value: (*x).into(),
        })
        .collect()
}

fn propose(p: &str, tool: &str, v: &[(&str, &str)]) -> ProposeRequest {
    ProposeRequest {
        principal_id: p.into(),
        tool: tool.into(),
        args: args(v),
        device_id: String::new(),
    }
}

fn exec(p: &str, run: &str, id: &str, nonce: &str) -> ExecuteRequest {
    ExecuteRequest {
        principal_id: p.into(),
        run_id: run.into(),
        approval_id: id.into(),
        nonce: nonce.into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn authorized_file_workflow_with_diff_approval_and_postcondition() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let outside = cl.dir().join("outside");
    std::fs::create_dir_all(ws.join("notes")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "outside").unwrap();
    std::os::unix::fs::symlink(&outside, ws.join("link")).unwrap();
    std::fs::write(ws.join("notes/todo.txt"), "milk\neggs\n").unwrap();
    // A directory for the read-only walkers, holding a link that leaves the workspace.
    std::fs::create_dir_all(ws.join("scan/inner")).unwrap();
    std::fs::write(ws.join("scan/inner/a.txt"), "Eggs are here\n").unwrap();
    std::os::unix::fs::symlink(&outside, ws.join("scan/linkout")).unwrap();
    std::fs::write(
        ws.join("creds.env"),
        "user=bob\npassword = hunter2\nnote=ok\n",
    )
    .unwrap();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );

    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    for p in ["owner", "other"] {
        store
            .register_principal(p, PrincipalKind::OwnerDevice, t)
            .await
            .unwrap();
    }
    for a in [
        "tool.fs.list",
        "tool.fs.read",
        "tool.fs.stat",
        "tool.time.now",
        "tool.calc.eval",
        "tool.fs.tree",
        "tool.fs.search",
        "tool.fs.write",
        "tool.approve",
        "tool.cancel",
        "tool.runs.read",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }

    // Crash reconciliation: runs left in RUNNING are settled by observation before serving.
    let applied = std::fs::write(ws.join("applied.txt"), "approved content\n");
    applied.unwrap();
    let mk = |target: &str, content: &str| NewRun {
        principal: "owner",
        tool: "fs.write",
        target: Box::leak(target.to_owned().into_boxed_str()),
        params_digest: [7; 32],
        risk: "medium",
        expect_sha256: Some(Box::leak(sha256_hex(content.as_bytes()).into_boxed_str())),
        state: "READY",
    };
    let done = store
        .create_tool_run(&mk("applied.txt", "approved content\n"), t)
        .await
        .unwrap();
    let lost = store
        .create_tool_run(&mk("never.txt", "never written\n"), t)
        .await
        .unwrap();
    for r in [done, lost] {
        store
            .transition_tool_run(r, "READY", "RUNNING", None, None, t)
            .await
            .unwrap();
    }

    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let mut tools = ToolServiceClient::new(connect(&sock).await);
    assert_eq!(
        store.get_tool_run(done).await.unwrap().unwrap().state,
        "SUCCEEDED",
        "effect observed after the crash"
    );
    assert_eq!(
        store.get_tool_run(lost).await.unwrap().unwrap().state,
        "FAILED",
        "effect never happened"
    );

    // Read tools: no approval, redacted output, listing.
    let p = tools
        .propose(propose("owner", "fs.list", &[("path", "notes")]))
        .await
        .unwrap()
        .into_inner();
    assert!(!p.requires_approval && p.state == "READY" && p.risk == "low");
    let l = tools
        .execute(exec("owner", &p.run_id, "", ""))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (l.state.as_str(), l.output.as_str()),
        ("SUCCEEDED", "todo.txt")
    );
    let p = tools
        .propose(propose("owner", "fs.read", &[("path", "creds.env")]))
        .await
        .unwrap()
        .into_inner();
    let r = tools
        .execute(exec("owner", &p.run_id, "", ""))
        .await
        .unwrap()
        .into_inner();
    assert!(
        r.output_redacted && r.output.contains("user=bob") && !r.output.contains("hunter2"),
        "{}",
        r.output
    );

    // Read-only helpers: stat, tree and search run without approval, stay inside the workspace and follow no links.
    let read_tool = |tool: &str, v: Vec<(&str, &str)>| {
        let (tool, v) = (
            tool.to_owned(),
            v.into_iter()
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .collect::<Vec<_>>(),
        );
        let mut tools = tools.clone();
        async move {
            let refs: Vec<(&str, &str)> = v.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            let p = tools
                .propose(propose("owner", &tool, &refs))
                .await
                .unwrap_or_else(|e| panic!("{tool} {refs:?}: {e}"))
                .into_inner();
            assert!(!p.requires_approval && p.risk == "low", "{tool}");
            tools
                .execute(exec("owner", &p.run_id, "", ""))
                .await
                .unwrap()
                .into_inner()
        }
    };
    let st = read_tool("fs.stat", vec![("path", "notes/todo.txt")]).await;
    assert!(
        st.state == "SUCCEEDED"
            && st.output.contains("type: file")
            && st.output.contains("size: 10")
            && st.output.contains("sha256: "),
        "{}",
        st.output
    );
    let tr = read_tool("fs.tree", vec![("path", "scan")]).await;
    assert!(
        tr.output.contains("inner/a.txt")
            && !tr.output.contains("secret.txt")
            && !tr.output.contains("linkout"),
        "links are never followed: {}",
        tr.output
    );
    let se = read_tool("fs.search", vec![("path", "scan"), ("query", "EGGS")]).await;
    assert!(
        se.output.contains("inner/a.txt:1: Eggs are here") && !se.output.contains("outside"),
        "{}",
        se.output
    );
    let none = read_tool("fs.search", vec![("path", "scan"), ("query", "outside")]).await;
    assert!(
        none.state == "SUCCEEDED" && none.output.is_empty(),
        "the linked directory is not searched: {}",
        none.output
    );
    // Pathless tools: the clock and arithmetic need no path, no approval, and say what they computed.
    let clock = read_tool("time.now", vec![]).await;
    assert!(
        clock.output.contains(':') && clock.output.contains("UTC"),
        "{}",
        clock.output
    );
    let calc = read_tool("calc.eval", vec![("expression", "12*(3+4)/2")]).await;
    assert!(calc.output.ends_with("= 42"), "{}", calc.output);
    let mut t2 = tools.clone();
    assert!(
        t2.propose(propose(
            "owner",
            "calc.eval",
            &[("path", "x"), ("expression", "1+1")]
        ))
        .await
        .is_err(),
        "a pathless tool refuses a path"
    );
    let bad = read_tool("calc.eval", vec![("expression", "1/0+")]).await;
    assert!(
        bad.output.is_empty(),
        "no output for an expression that cannot be evaluated"
    );

    // The workspace root itself is addressable by the read tools (as "."), never by a write.
    let root_tree = read_tool("fs.tree", vec![("path", ".")]).await;
    assert!(
        root_tree.output.contains("notes/todo.txt") && !root_tree.output.contains("secret.txt"),
        "{}",
        root_tree.output
    );
    assert!(
        tools
            .propose(propose(
                "owner",
                "fs.write",
                &[("path", "."), ("content", "x"), ("expected", "absent")]
            ))
            .await
            .is_err(),
        "a write to the root is refused"
    );
    let esc = tools
        .propose(propose(
            "owner",
            "fs.search",
            &[("path", "../outside"), ("query", "outside")],
        ))
        .await;
    assert!(esc.is_err(), "a path leaving the workspace is refused");

    // A huge file cannot exhaust the Core: the read is bounded and flagged as partial.
    std::fs::write(ws.join("big.bin"), vec![b'a'; 6 * 1024 * 1024]).unwrap();
    let p = tools
        .propose(propose("owner", "fs.read", &[("path", "big.bin")]))
        .await
        .unwrap()
        .into_inner();
    let big = tools
        .execute(exec("owner", &p.run_id, "", ""))
        .await
        .unwrap()
        .into_inner();
    assert!(
        big.output_truncated && big.output.len() <= 64 * 1024,
        "{}",
        big.output.len()
    );
    let w = tools
        .propose(propose(
            "owner",
            "fs.write",
            &[
                ("path", "big.bin"),
                ("content", "x"),
                ("expected", "absent"),
            ],
        ))
        .await;
    assert!(
        w.is_err(),
        "a file over the size limit is not diffed or replaced"
    );

    // Authorization and confinement are enforced before anything runs.
    assert_eq!(
        tools
            .propose(propose("other", "fs.read", &[("path", "notes/todo.txt")]))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    for bad in [
        "../outside/secret.txt",
        "/etc/passwd",
        "link/secret.txt",
        "notes/../../outside/secret.txt",
    ] {
        let e = tools
            .propose(propose("owner", "fs.read", &[("path", bad)]))
            .await;
        let code = e.unwrap_err().code();
        assert!(
            matches!(
                code,
                Code::InvalidArgument | Code::PermissionDenied | Code::NotFound
            ),
            "{bad}: {code:?}"
        );
    }
    assert_eq!(
        tools
            .propose(propose(
                "owner",
                "fs.read",
                &[("path", "notes/todo.txt"), ("mode", "x")]
            ))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        tools
            .propose(propose("owner", "rm.rf", &[("path", "x")]))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );

    // The write workflow: diff -> no approval = refused -> approval -> apply -> postcondition.
    let old_hash = sha256_hex(b"milk\neggs\n");
    let write = [
        ("path", "notes/todo.txt"),
        ("content", "milk\nbread\neggs\n"),
        ("expected", old_hash.as_str()),
    ];
    let p = tools
        .propose(propose("owner", "fs.write", &write))
        .await
        .unwrap()
        .into_inner();
    assert!(p.requires_approval && p.state == "WAITING_APPROVAL");
    assert_eq!(
        p.diff, " milk\n+bread\n eggs\n",
        "dry-run shows exactly the change"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes/todo.txt")).unwrap(),
        "milk\neggs\n",
        "propose changes nothing"
    );
    assert_eq!(
        tools
            .execute(exec("owner", &p.run_id, "", ""))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes/todo.txt")).unwrap(),
        "milk\neggs\n"
    );
    let a = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    // A guessed nonce, or another run's approval, never works.
    assert_eq!(
        tools
            .execute(exec("owner", &p.run_id, &a.approval_id, "wrong"))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    let p2 = tools
        .propose(propose(
            "owner",
            "fs.write",
            &[
                ("path", "notes/new.txt"),
                ("content", "hello\n"),
                ("expected", "absent"),
            ],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        tools
            .execute(exec("owner", &p2.run_id, &a.approval_id, &a.nonce))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied,
        "approval is bound to its own arguments"
    );
    let ok = tools
        .execute(exec("owner", &p.run_id, &a.approval_id, &a.nonce))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(ok.state, "SUCCEEDED");
    assert!(ok.postcondition_checked && ok.postcondition_ok);
    assert_eq!(
        std::fs::read_to_string(ws.join("notes/todo.txt")).unwrap(),
        "milk\nbread\neggs\n"
    );
    assert_eq!(ok.result_sha256, sha256_hex(b"milk\nbread\neggs\n"));
    assert!(
        std::fs::read_dir(ws.join("notes")).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".jarvis-tmp")),
        "no temp file left"
    );
    // Replay of the same approval executes nothing.
    let replay = tools
        .execute(exec("owner", &p.run_id, &a.approval_id, &a.nonce))
        .await
        .unwrap_err()
        .code();
    assert!(
        matches!(replay, Code::NotFound | Code::FailedPrecondition),
        "{replay:?}"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes/todo.txt")).unwrap(),
        "milk\nbread\neggs\n",
        "replay executes nothing"
    );

    // A file that changed between proposal and execution is not overwritten (stale precondition).
    let cur = sha256_hex(b"milk\nbread\neggs\n");
    let p3 = tools
        .propose(propose(
            "owner",
            "fs.write",
            &[
                ("path", "notes/todo.txt"),
                ("content", "replaced\n"),
                ("expected", cur.as_str()),
            ],
        ))
        .await
        .unwrap()
        .into_inner();
    let a3 = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p3.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    std::fs::write(ws.join("notes/todo.txt"), "edited by someone else\n").unwrap();
    let stale = tools
        .execute(exec("owner", &p3.run_id, &a3.approval_id, &a3.nonce))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(stale.state, "FAILED");
    assert!(
        stale.detail.starts_with("precondition_failed"),
        "{}",
        stale.detail
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes/todo.txt")).unwrap(),
        "edited by someone else\n"
    );
    // A proposal against a stale view is refused up front.
    assert_eq!(
        tools
            .propose(propose(
                "owner",
                "fs.write",
                &[
                    ("path", "notes/todo.txt"),
                    ("content", "x\n"),
                    ("expected", cur.as_str())
                ]
            ))
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );

    // A policy revision change after approval invalidates the approval (REQ-EXS-003).
    let cur2 = sha256_hex(b"edited by someone else\n");
    let p4 = tools
        .propose(propose(
            "owner",
            "fs.write",
            &[
                ("path", "notes/todo.txt"),
                ("content", "later\n"),
                ("expected", cur2.as_str()),
            ],
        ))
        .await
        .unwrap()
        .into_inner();
    let a4 = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p4.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    store
        .add_rule(
            "owner",
            "tool.unrelated",
            Effect::Allow,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    assert_eq!(
        tools
            .execute(exec("owner", &p4.run_id, &a4.approval_id, &a4.nonce))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes/todo.txt")).unwrap(),
        "edited by someone else\n"
    );

    // A cancelled run cannot be executed; the pending proposal p2 can be cancelled.
    tools
        .cancel(jarvis_contracts::v1::CancelRunRequest {
            principal_id: "owner".into(),
            run_id: p2.run_id.clone(),
        })
        .await
        .unwrap();
    assert!(!ws.join("notes/new.txt").exists());

    // The history is durable and the audit chain stays intact.
    let runs = tools
        .list_runs(jarvis_contracts::v1::ListRunsRequest {
            principal_id: "owner".into(),
            limit: 50,
        })
        .await
        .unwrap()
        .into_inner()
        .runs;
    assert!(
        runs.iter()
            .any(|r| r.state == "SUCCEEDED" && r.tool == "fs.write")
            && runs.iter().any(|r| r.state == "CANCELLED")
    );
    assert!(store.verify_audit(None).await.is_ok());
    core.kill().unwrap();
    core.wait().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_are_created_moved_and_trashed_inside_the_workspace_only_after_approval() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let outside = cl.dir().join("outside");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, ws.join("link")).unwrap();
    std::fs::write(ws.join("old.txt"), "ciao").unwrap();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    for a in [
        "tool.fs.mkdir",
        "tool.fs.move",
        "tool.fs.delete",
        "tool.approve",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let mut tools = ToolServiceClient::new(connect(&sock).await);

    // Everything outside, absolute or through a link is refused at the proposal.
    for (tool, args) in [
        ("fs.mkdir", vec![("path", "../fuori")]),
        ("fs.mkdir", vec![("path", "/tmp/x")]),
        ("fs.mkdir", vec![("path", "link/dentro")]),
        ("fs.delete", vec![("path", "link")]),
        ("fs.delete", vec![("path", ".")]),
        ("fs.move", vec![("path", "old.txt"), ("to", "../fuori.txt")]),
        ("fs.move", vec![("path", "old.txt"), ("to", ".cestino/x")]),
        ("fs.delete", vec![("path", ".cestino")]),
    ] {
        assert!(
            tools.propose(propose("owner", tool, &args)).await.is_err(),
            "{tool} {args:?}"
        );
    }
    assert!(!outside.join("fuori").exists() && !outside.join("dentro").exists());

    let run = |tool: &'static str, args: Vec<(&'static str, &'static str)>| {
        let mut tools = tools.clone();
        async move {
            let p = tools
                .propose(propose("owner", tool, &args))
                .await
                .unwrap()
                .into_inner();
            assert!(p.requires_approval, "{p:?}");
            // Nothing happens before the approval.
            let ap = tools
                .approve(ApproveRequest {
                    principal_id: "owner".into(),
                    run_id: p.run_id.clone(),
                })
                .await
                .unwrap()
                .into_inner();
            let r = tools
                .execute(exec("owner", &p.run_id, &ap.approval_id, &ap.nonce))
                .await
                .unwrap()
                .into_inner();
            (p, r)
        }
    };
    let (p, r) = run("fs.mkdir", vec![("path", "progetti/demo/src")]).await;
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    assert!(p.diff.contains("progetti/demo/src") && ws.join("progetti/demo/src").is_dir());

    let (_, r) = run(
        "fs.move",
        vec![("path", "old.txt"), ("to", "progetti/demo/src/new.txt")],
    )
    .await;
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    assert!(!ws.join("old.txt").exists() && ws.join("progetti/demo/src/new.txt").is_file());

    let (p, r) = run("fs.delete", vec![("path", "progetti/demo")]).await;
    assert_eq!(
        (r.state.as_str(), p.risk.as_str()),
        ("SUCCEEDED", "high"),
        "{r:?}"
    );
    assert!(p.diff.contains("cestino") && !ws.join("progetti/demo").exists());
    let kept: Vec<_> = std::fs::read_dir(ws.join(".cestino")).unwrap().collect();
    assert_eq!(
        kept.len(),
        1,
        "removed for good would be a loss: it is in the trash"
    );
    let kept = kept[0].as_ref().unwrap().path();
    assert_eq!(
        std::fs::read_to_string(kept.join("src/new.txt")).unwrap(),
        "ciao"
    );
    let _ = core.kill();
    let _ = core.wait();
}
