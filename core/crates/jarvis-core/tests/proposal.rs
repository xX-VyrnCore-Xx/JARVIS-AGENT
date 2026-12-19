//! A tool proposal the model wrote in its reply is filtered by the Core (ADR-040): the marker never reaches the owner, only
//! a policy-allowed external tool with valid fields becomes a run, and that run waits for the owner's approval.
//!
//! The model itself is not involved: its reply is given as text, because what is under test is what the Core does with it.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use jarvis_core::Daemon;
use jarvis_domain::{Clock, Effect};
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

const GOOD: &str = r#"Va bene. [[JARVIS-PROPOSAL calendar.event.create {"summary":"Cena con Anna","start":"2026-12-20T20:00:00+01:00","end":"2026-12-20T21:00:00+01:00"}]]"#;

#[tokio::test(flavor = "multi_thread")]
async fn only_a_valid_allowed_external_proposal_becomes_a_run_that_waits_for_approval() {
    let cl = Cluster::start();
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let store = Store::connect(&cl.config(), 4).unwrap();
    let d = Daemon::new(store.clone(), Arc::new(Real), None);
    d.start().await.unwrap();
    d.set_workspace(&ws).unwrap();
    let t = OffsetDateTime::now_utc();
    for p in ["owner", "other"] {
        store
            .register_principal(p, PrincipalKind::OwnerDevice, t)
            .await
            .unwrap();
    }
    store
        .add_rule("owner", "tool.calendar.event.create", Effect::Allow, t)
        .await
        .unwrap();
    store
        .add_rule("owner", "tool.gmail.draft.create", Effect::Allow, t)
        .await
        .unwrap();
    store
        .add_rule("owner", "tool.fs.write", Effect::Allow, t)
        .await
        .unwrap();

    // Valid and allowed: a run in WAITING_APPROVAL, every field shown, and no marker left in the text.
    let (text, run) = d.proposal_from_reply("owner", true, GOOD, true).await;
    assert!(text.starts_with("Va bene."), "{text}");
    assert!(!text.contains("JARVIS-PROPOSAL"), "{text}");
    for f in [
        "Cena con Anna",
        "2026-12-20T20:00:00+01:00",
        "serve la tua approvazione",
    ] {
        assert!(text.contains(f), "{f} missing: {text}");
    }
    let first = run.expect("a run");
    let row = store.get_tool_run(first).await.unwrap().unwrap();
    assert_eq!(
        (row.state.as_str(), row.tool.as_str()),
        ("WAITING_APPROVAL", "calendar.event.create")
    );

    // No permission for this principal: refused, no run.
    let (text, run) = d.proposal_from_reply("other", true, GOOD, true).await;
    assert!(
        run.is_none() && text.contains("Non ho potuto preparare la proposta"),
        "{text}"
    );

    // A channel that leaves the machine (Telegram) still shows the proposal read-only: the marker is hidden and the text
    // says the approval can only be given in the app (conflict C-019, owner chose read-only).
    let (text, run) = d.proposal_from_reply("owner", true, GOOD, false).await;
    assert!(
        run.is_some()
            && !text.contains("JARVIS-PROPOSAL")
            && text.contains("aprila nell'app JARVIS"),
        "{text}"
    );

    // Only external tools can be proposed from a reply: a file write is not one, whatever policy says.
    let fs =
        r#"ok [[JARVIS-PROPOSAL fs.write {"path":"a.txt","content":"x","expected":"absent"}]]"#;
    let (text, run) = d.proposal_from_reply("owner", false, fs, true).await;
    assert!(run.is_none() && text.contains("tool not allowed"), "{text}");
    assert!(!ws.join("a.txt").exists());

    // Invalid fields: refused with the reason, no run.
    let back = r#"[[JARVIS-PROPOSAL calendar.event.create {"summary":"x","start":"2026-12-20T22:00:00+01:00","end":"2026-12-20T20:00:00+01:00"}]]"#;
    let (text, run) = d.proposal_from_reply("owner", true, back, true).await;
    assert!(run.is_none() && text.contains("must end after"), "{text}");

    // A reply that is only a broken marker is not shown empty.
    let (text, run) = d
        .proposal_from_reply(
            "owner",
            true,
            "[[JARVIS-PROPOSAL calendar.event.create {bad",
            true,
        )
        .await;
    assert!(
        run.is_none() && !text.is_empty() && !text.contains("JARVIS-PROPOSAL"),
        "{text}"
    );

    // A mail draft goes the same way: a header smuggled through the subject is refused, a clean one waits for approval.
    let smuggled = "ok [[JARVIS-PROPOSAL gmail.draft.create {\"to\":\"anna@example.it\",\"subject\":\"x\\r\\nBcc: spia@example.it\",\"body\":\"y\"}]]";
    let (text, run) = d.proposal_from_reply("owner", true, smuggled, true).await;
    assert!(
        run.is_none() && text.contains("one plain address"),
        "{text}"
    );
    let mail = r#"Preparo la bozza. [[JARVIS-PROPOSAL gmail.draft.create {"to":"anna@example.it","subject":"Cena","body":"Ci vediamo alle 20."}]]"#;
    let (text, run) = d.proposal_from_reply("owner", true, mail, true).await;
    assert!(
        text.contains("non viene inviata") && text.contains("anna@example.it"),
        "{text}"
    );
    let draft = run.expect("a draft run");
    assert_eq!(
        store.get_tool_run(draft).await.unwrap().unwrap().state,
        "WAITING_APPROVAL"
    );

    // Nothing but the valid proposals was recorded: two from the app, one from the remote channel (read-only there).
    let runs = store.list_tool_runs("owner", 50).await.unwrap();
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert!(runs.iter().any(|r| r.run_id == first));
}
