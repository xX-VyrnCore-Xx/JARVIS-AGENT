//! Cursor-based event reads backing authenticated event streams (REQ-COM-004).

use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Store, StoreError};

/// An event with its global stream cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEvent {
    /// Gapless, commit-ordered position; resume with this value.
    pub cursor: i64,
    /// Unique event id.
    pub event_id: Uuid,
    /// Aggregate id.
    pub aggregate_id: Uuid,
    /// Per-aggregate sequence.
    pub sequence: i64,
    /// Occurrence time.
    pub occurred_at: OffsetDateTime,
    /// Causing command id.
    pub causation_id: Uuid,
    /// Data classification (1..=4).
    pub classification: i32,
    /// Payload schema version.
    pub schema_version: i32,
    /// Event type.
    pub event_type: String,
    /// Opaque payload.
    pub payload: Vec<u8>,
}

/// The range a client may resume from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamBounds {
    /// Events with cursor <= floor are no longer streamable (retention); resume requires a snapshot.
    pub floor: i64,
    /// Highest committed cursor.
    pub head: i64,
}

impl Store {
    /// Current resumable range.
    pub async fn stream_bounds(&self) -> Result<StreamBounds, StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one(
                "select floor, head from core.stream_head where singleton",
                &[],
            )
            .await?;
        Ok(StreamBounds {
            floor: r.get(0),
            head: r.get(1),
        })
    }

    /// Raises the retention floor. Events stay stored (the log is not truncated); older cursors can
    /// no longer be resumed and clients must resynchronize from a snapshot.
    pub async fn set_stream_floor(&self, floor: i64) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "update core.stream_head set floor = greatest(floor, least($1, head)) where singleton",
            &[&floor],
        )
        .await?;
        Ok(())
    }

    /// Reads up to `limit` events with cursor strictly greater than `after`, in cursor order.
    pub async fn read_events_after(
        &self,
        after: i64,
        limit: u32,
    ) -> Result<Vec<StreamEvent>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select global_seq, event_id, aggregate_id, sequence, occurred_at, causation_id,
                        classification, schema_version, event_type, payload
                 from core.event where global_seq > $1 order by global_seq limit $2",
                &[&after, &i64::from(limit)],
            )
            .await?;
        rows.iter()
            .map(|r| {
                let (event_id, aggregate_id, sequence): (Uuid, Uuid, i64) =
                    (r.get(1), r.get(2), r.get(3));
                Ok(StreamEvent {
                    cursor: r.get(0),
                    event_id,
                    aggregate_id,
                    sequence,
                    occurred_at: r.get(4),
                    causation_id: r.get(5),
                    classification: r.get(6),
                    schema_version: r.get(7),
                    event_type: r.get(8),
                    payload: self.open_payload(&event_id, &aggregate_id, sequence, r.get(9))?,
                })
            })
            .collect()
    }
}
