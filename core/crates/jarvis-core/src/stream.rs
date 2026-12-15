//! `EventService.Subscribe` (REQ-COM-004): authenticated, resumable, bounded, cancellable.
//!
//! Memory per subscriber is bounded by `BUFFER` queued messages plus one page: the producer awaits
//! `send` on a bounded channel, so a slow consumer slows only its own producer task (backpressure).
//! Dropping the stream (client cancellation) ends the producer. Streams end when the Core leaves READY.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use jarvis_contracts::v1::{
    DataClassification, EventEnvelope, Resync, StreamedEvent, SubscribeResponse,
    subscribe_response::Item,
};
use jarvis_store::StreamEvent;
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio_stream::Stream;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Status;
use tracing::{error, warn};

use crate::Daemon;

const BUFFER: usize = 64;
const PAGE: u32 = 100;
const POLL: Duration = Duration::from_secs(1);
const ACTION: &str = "events.subscribe";

/// The server-streaming response type.
pub type EventStream = Pin<Box<dyn Stream<Item = Result<SubscribeResponse, Status>> + Send>>;

fn ts(t: OffsetDateTime) -> prost_types::Timestamp {
    prost_types::Timestamp {
        seconds: t.unix_timestamp(),
        nanos: i32::try_from(t.nanosecond()).unwrap_or(0),
    }
}

fn convert(e: &StreamEvent) -> Option<SubscribeResponse> {
    Some(SubscribeResponse {
        item: Some(Item::Event(StreamedEvent {
            cursor: u64::try_from(e.cursor).ok()?,
            event: Some(EventEnvelope {
                event_id: e.event_id.to_string(),
                aggregate_id: e.aggregate_id.to_string(),
                sequence: u64::try_from(e.sequence).ok()?,
                timestamp: Some(ts(e.occurred_at)),
                causation_id: e.causation_id.to_string(),
                classification: DataClassification::try_from(e.classification)
                    .unwrap_or(DataClassification::Unspecified)
                    as i32,
                schema_version: u32::try_from(e.schema_version).ok()?,
                event_type: e.event_type.clone(),
                payload: e.payload.clone(),
            }),
        })),
    })
}

fn resync(floor: i64, head: i64) -> SubscribeResponse {
    SubscribeResponse {
        item: Some(Item::Resync(Resync {
            floor_cursor: u64::try_from(floor).unwrap_or(0),
            head_cursor: u64::try_from(head).unwrap_or(0),
        })),
    }
}

pub(crate) async fn subscribe(
    d: Arc<Daemon>,
    principal_id: String,
    after_cursor: u64,
    device: Option<[u8; 32]>,
) -> Result<EventStream, Status> {
    if !d.status().accepts_work() {
        return Err(Status::unavailable("the Core is not accepting work"));
    }
    if principal_id.is_empty() || principal_id.len() > 128 {
        return Err(Status::invalid_argument("principal_id is required"));
    }
    // Default deny, audited, fail closed.
    let decision = d
        .store
        .authorize(&principal_id, ACTION)
        .await
        .map_err(|e| {
            error!(error = %e, "policy store unavailable; denying stream");
            Status::unavailable("authorization could not be evaluated")
        })?;
    d.store
        .audit_decision(&principal_id, ACTION, decision, d.clock.now())
        .await
        .map_err(|e| {
            error!(error = %e, "audit unavailable; denying stream");
            Status::unavailable("the decision could not be audited")
        })?;
    if !decision.is_allowed() {
        warn!(?decision, "event stream denied");
        return Err(Status::permission_denied("the principal may not subscribe"));
    }
    let after = i64::try_from(after_cursor).map_err(|_| Status::invalid_argument("cursor"))?;
    let bounds = d
        .store
        .stream_bounds()
        .await
        .map_err(|_| Status::unavailable("stream bounds unavailable"))?;
    let (tx, rx) = mpsc::channel::<Result<SubscribeResponse, Status>>(BUFFER);
    if after < bounds.floor || after > bounds.head {
        // Expired or impossible cursor: tell the client to take a snapshot, then end.
        let _ = tx.send(Ok(resync(bounds.floor, bounds.head))).await;
        return Ok(Box::pin(ReceiverStream::new(rx)));
    }
    tokio::spawn(produce(d, after, device, tx));
    Ok(Box::pin(ReceiverStream::new(rx)))
}

async fn produce(
    d: Arc<Daemon>,
    mut last: i64,
    device: Option<[u8; 32]>,
    tx: mpsc::Sender<Result<SubscribeResponse, Status>>,
) {
    loop {
        // A revoked or unpaired device loses its stream within one poll interval (REQ-IAM-005).
        if let Some(fp) = &device
            && !matches!(d.store.device_principal(fp).await, Ok(Some(_)))
        {
            let _ = tx
                .send(Err(Status::unauthenticated("device is no longer trusted")))
                .await;
            return;
        }
        if !d.status().accepts_work() {
            let _ = tx
                .send(Err(Status::unavailable("the Core is no longer ready")))
                .await;
            return;
        }
        // Arm the wakeup before reading so a commit between read and wait is not missed.
        let wake = d.events.notified();
        tokio::pin!(wake);
        wake.as_mut().enable();
        let page = match d.store.read_events_after(last, PAGE).await {
            Ok(p) => p,
            Err(e) => {
                error!(error = %e, "stream read failed");
                let _ = tx
                    .send(Err(Status::unavailable("storage unavailable")))
                    .await;
                return;
            }
        };
        if page.is_empty() {
            tokio::select! {
                () = &mut wake => {}
                () = tokio::time::sleep(POLL) => {}
                () = tx.closed() => return,
            }
            continue;
        }
        for ev in &page {
            if ev.cursor != last + 1 {
                // A gap must never be skipped silently: force a snapshot resync.
                let head = d.store.stream_bounds().await.map_or(ev.cursor, |b| b.head);
                let _ = tx.send(Ok(resync(last, head))).await;
                return;
            }
            let Some(msg) = convert(ev) else {
                let _ = tx
                    .send(Err(Status::internal("unrepresentable event")))
                    .await;
                return;
            };
            // Awaiting here is the backpressure: a slow reader parks only this task.
            if tx.send(Ok(msg)).await.is_err() {
                return; // client cancelled
            }
            last = ev.cursor;
        }
    }
}
