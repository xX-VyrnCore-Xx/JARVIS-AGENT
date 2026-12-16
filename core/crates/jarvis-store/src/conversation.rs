//! Conversation ledger (REQ-CNV-001, REQ-PROD-001): ordered, idempotent, encrypted at rest.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Store, StoreError};

fn reject(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

/// One conversation as a list entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationSummaryRow {
    /// Conversation.
    pub conversation_id: Uuid,
    /// Title given at creation.
    pub title: String,
    /// public | internal | sensitive.
    pub classification: String,
    /// Creation time.
    pub created_at: OffsetDateTime,
    /// Time of the latest turn, or creation time when there is none.
    pub last_activity: OffsetDateTime,
    /// Number of turns.
    pub turn_count: i64,
    /// Hidden from the default history.
    pub archived: bool,
}

/// A finalized turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredTurn {
    /// Conversation.
    pub conversation_id: Uuid,
    /// Position, starting at 1, gapless.
    pub seq: i64,
    /// Id.
    pub turn_id: Uuid,
    /// `user` or `assistant`.
    pub role: String,
    /// Text.
    pub content: String,
    /// Client idempotency key (user turns).
    pub client_turn_id: Option<String>,
    /// The user turn this answers (assistant turns).
    pub reply_to_seq: Option<i64>,
    /// `final` or `unavailable`.
    pub status: String,
    /// `deterministic`, `model` or `none`.
    pub path: String,
    /// Provider when the model path answered.
    pub provider: Option<String>,
    /// Model when the model path answered.
    pub model_id: Option<String>,
    /// Creation time.
    pub created_at: OffsetDateTime,
    /// Tool run this turn proposed or performed.
    pub run_id: Option<Uuid>,
}

/// What an assistant reply records.
#[derive(Debug, Clone)]
pub struct Reply<'a> {
    /// Text.
    pub text: &'a str,
    /// `final` or `unavailable`.
    pub status: &'a str,
    /// `deterministic`, `model` or `none`.
    pub path: &'a str,
    /// Provider.
    pub provider: Option<&'a str>,
    /// Model.
    pub model_id: Option<&'a str>,
    /// Tool run this reply proposed or performed.
    pub run_id: Option<Uuid>,
}

const COLS: &str = "conversation_id, seq, turn_id, role, content, client_turn_id, reply_to_seq, status, path, provider, model_id, created_at, run_id";

impl Store {
    fn turn_context(conversation: Uuid, seq: i64) -> Vec<u8> {
        let mut c = conversation.as_bytes().to_vec();
        c.extend_from_slice(&seq.to_be_bytes());
        c
    }

    fn seal_turn(&self, conversation: Uuid, seq: i64, text: &str) -> Result<Vec<u8>, StoreError> {
        match &self.cipher {
            None => Ok(text.as_bytes().to_vec()),
            Some(c) => c
                .seal(
                    "core.conversation.turn",
                    &Self::turn_context(conversation, seq),
                    text.as_bytes(),
                )
                .map_err(|_| StoreError::Corrupt("turn encryption")),
        }
    }

    fn open_turn(&self, conversation: Uuid, seq: i64, stored: &[u8]) -> Result<String, StoreError> {
        let bytes = match &self.cipher {
            None => stored.to_vec(),
            Some(c) => c
                .open(
                    "core.conversation.turn",
                    &Self::turn_context(conversation, seq),
                    stored,
                )
                .map(|z| z.to_vec())
                .map_err(|_| StoreError::Corrupt("turn failed authentication"))?,
        };
        String::from_utf8(bytes).map_err(|_| StoreError::Corrupt("turn is not utf-8"))
    }

    fn row_to_turn(&self, r: &tokio_postgres::Row) -> Result<StoredTurn, StoreError> {
        let (conversation_id, seq): (Uuid, i64) = (r.get(0), r.get(1));
        Ok(StoredTurn {
            conversation_id,
            seq,
            turn_id: r.get(2),
            role: r.get(3),
            content: self.open_turn(conversation_id, seq, &r.get::<_, Vec<u8>>(4))?,
            client_turn_id: r.get(5),
            reply_to_seq: r.get(6),
            status: r.get(7),
            path: r.get(8),
            provider: r.get(9),
            model_id: r.get(10),
            created_at: r.get(11),
            run_id: r.get(12),
        })
    }

    /// Creates a conversation owned by `owner`.
    pub async fn create_conversation(
        &self,
        owner: &str,
        title: &str,
        classification: &str,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let id = Uuid::new_v4();
        let c = self.pool().get().await?;
        c.execute(
            "insert into core.conversation (conversation_id, owner, title, classification, created_at) values ($1, $2, $3, $4, $5)",
            &[&id, &owner, &title, &classification, &now],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "conversation.invalid", "invalid conversation"))?;
        Ok(id)
    }

    /// The owner's conversations, most recent activity first. `before` pages by the previous page's last activity.
    pub async fn list_conversations(
        &self,
        owner: &str,
        before: Option<OffsetDateTime>,
        limit: i64,
        include_archived: bool,
    ) -> Result<Vec<ConversationSummaryRow>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select c.conversation_id, c.title, c.classification, c.created_at,
                        coalesce(t.last, c.created_at) as last_activity, coalesce(t.n, 0) as turn_count, (c.archived_at is not null) as archived
                   from core.conversation c
                   left join lateral (select max(created_at) as last, count(*) as n
                                        from core.turn where conversation_id = c.conversation_id) t on true
                  where c.owner = $1 and ($4 or c.archived_at is null) and ($2::timestamptz is null or coalesce(t.last, c.created_at) < $2)
                  order by last_activity desc, c.conversation_id
                  limit $3",
                &[&owner, &before, &limit, &include_archived],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ConversationSummaryRow {
                conversation_id: r.get(0),
                title: r.get(1),
                classification: r.get(2),
                created_at: r.get(3),
                last_activity: r.get(4),
                turn_count: r.get(5),
                archived: r.get(6),
            })
            .collect())
    }

    /// Renames the owner's conversation; false when it is not theirs. The title is the only thing that changes.
    pub async fn rename_conversation(
        &self,
        conversation: Uuid,
        owner: &str,
        title: &str,
    ) -> Result<bool, StoreError> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "conversation.title",
                "title must be 1-200 characters",
            ));
        }
        let c = self.pool().get().await?;
        Ok(c.execute(
            "update core.conversation set title = $3 where conversation_id = $1 and owner = $2",
            &[&conversation, &owner, &title],
        )
        .await?
            == 1)
    }

    /// Hides or restores the owner's conversation; false when it is not theirs. No turn is touched.
    pub async fn archive_conversation(
        &self,
        conversation: Uuid,
        owner: &str,
        archived: bool,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.execute(
            "update core.conversation set archived_at = case when $3 then $4::timestamptz else null end where conversation_id = $1 and owner = $2",
            &[&conversation, &owner, &archived, &now],
        )
        .await?
            == 1)
    }

    /// Whether `owner` owns the conversation, and its classification.
    pub async fn conversation_class(
        &self,
        conversation: Uuid,
        owner: &str,
    ) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt("select classification from core.conversation where conversation_id = $1 and owner = $2", &[&conversation, &owner])
            .await?
            .map(|r| r.get(0)))
    }

    /// Appends a user turn exactly once per `client_turn_id`. Returns the turn and whether it was
    /// newly created (`false` for a retry or a reconnect replay).
    pub async fn append_user_turn(
        &self,
        conversation: Uuid,
        client_turn_id: &str,
        text: &str,
        now: OffsetDateTime,
    ) -> Result<(StoredTurn, bool), StoreError> {
        if text.is_empty()
            || text.len() > 32_000
            || client_turn_id.is_empty()
            || client_turn_id.len() > 128
        {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "turn.invalid",
                "invalid turn",
            ));
        }
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        // Serialises appends per conversation: seq stays gapless and a racing retry sees the first insert.
        let Some(row) = tx
            .query_opt("update core.conversation set next_seq = next_seq + 1 where conversation_id = $1 returning next_seq - 1", &[&conversation])
            .await?
        else {
            return Err(reject(ErrorClass::InvalidArgument, "conversation.unknown", "unknown conversation"));
        };
        let seq: i64 = row.get(0);
        if let Some(r) = tx
            .query_opt(&format!("select {COLS} from core.turn where conversation_id = $1 and client_turn_id = $2 and role = 'user'"), &[&conversation, &client_turn_id])
            .await?
        {
            // Retry: give back the sequence number we just took by rolling the whole transaction back.
            let t = self.row_to_turn(&r)?;
            tx.rollback().await?;
            return Ok((t, false));
        }
        let (id, sealed) = (Uuid::new_v4(), self.seal_turn(conversation, seq, text)?);
        tx.execute(
            "insert into core.turn (conversation_id, seq, turn_id, role, content, client_turn_id, status, path, created_at)
             values ($1, $2, $3, 'user', $4, $5, 'final', 'none', $6)",
            &[&conversation, &seq, &id, &sealed, &client_turn_id, &now],
        )
        .await?;
        let r = tx
            .query_one(
                &format!("select {COLS} from core.turn where conversation_id = $1 and seq = $2"),
                &[&conversation, &seq],
            )
            .await?;
        let t = self.row_to_turn(&r)?;
        tx.commit().await?;
        Ok((t, true))
    }

    /// Appends the single assistant reply to `user_seq`; a second attempt returns the stored one.
    pub async fn append_reply(
        &self,
        conversation: Uuid,
        user_seq: i64,
        reply: &Reply<'_>,
        now: OffsetDateTime,
    ) -> Result<StoredTurn, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "select 1 from core.conversation where conversation_id = $1 for update",
            &[&conversation],
        )
        .await?;
        if let Some(r) = tx
            .query_opt(&format!("select {COLS} from core.turn where conversation_id = $1 and reply_to_seq = $2 and role = 'assistant'"), &[&conversation, &user_seq])
            .await?
        {
            return self.row_to_turn(&r);
        }
        let seq: i64 = tx
            .query_one("update core.conversation set next_seq = next_seq + 1 where conversation_id = $1 returning next_seq - 1", &[&conversation])
            .await?
            .get(0);
        let (id, sealed) = (
            Uuid::new_v4(),
            self.seal_turn(conversation, seq, reply.text)?,
        );
        tx.execute(
            "insert into core.turn (conversation_id, seq, turn_id, role, content, reply_to_seq, status, path, provider, model_id, created_at, run_id)
             values ($1, $2, $3, 'assistant', $4, $5, $6, $7, $8, $9, $10, $11)",
            &[&conversation, &seq, &id, &sealed, &user_seq, &reply.status, &reply.path, &reply.provider, &reply.model_id, &now, &reply.run_id],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "turn.invalid", "invalid reply"))?;
        let r = tx
            .query_one(
                &format!("select {COLS} from core.turn where conversation_id = $1 and seq = $2"),
                &[&conversation, &seq],
            )
            .await?;
        let t = self.row_to_turn(&r)?;
        tx.commit().await?;
        Ok(t)
    }

    /// The stored reply to a user turn, if any.
    pub async fn reply_to(
        &self,
        conversation: Uuid,
        user_seq: i64,
    ) -> Result<Option<StoredTurn>, StoreError> {
        let c = self.pool().get().await?;
        c.query_opt(&format!("select {COLS} from core.turn where conversation_id = $1 and reply_to_seq = $2 and role = 'assistant'"), &[&conversation, &user_seq])
            .await?
            .map(|r| self.row_to_turn(&r))
            .transpose()
    }

    /// Turns with `seq > after`, oldest first.
    pub async fn turns_after(
        &self,
        conversation: Uuid,
        after: i64,
        limit: i64,
    ) -> Result<Vec<StoredTurn>, StoreError> {
        let c = self.pool().get().await?;
        c.query(&format!("select {COLS} from core.turn where conversation_id = $1 and seq > $2 order by seq limit $3"), &[&conversation, &after, &limit.clamp(1, 500)])
            .await?
            .iter()
            .map(|r| self.row_to_turn(r))
            .collect()
    }

    /// The last `n` turns, oldest first.
    pub async fn recent_turns(
        &self,
        conversation: Uuid,
        n: i64,
    ) -> Result<Vec<StoredTurn>, StoreError> {
        let c = self.pool().get().await?;
        let mut v = c
            .query(&format!("select {COLS} from core.turn where conversation_id = $1 order by seq desc limit $2"), &[&conversation, &n.clamp(1, 100)])
            .await?
            .iter()
            .map(|r| self.row_to_turn(r))
            .collect::<Result<Vec<_>, _>>()?;
        v.reverse();
        Ok(v)
    }

    /// Records how many characters of an assistant reply were actually heard. Only assistant turns can
    /// be interrupted, the count never exceeds the reply, and a later report can only lower it (the
    /// owner cannot have heard more after the audio stopped). Returns the stored count, or `None`
    /// when the turn does not exist or is not an assistant turn.
    pub async fn record_delivery(
        &self,
        conversation: Uuid,
        seq: i64,
        delivered_chars: u32,
        now: OffsetDateTime,
    ) -> Result<Option<(u32, u32)>, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        // Concurrent reports are serialized on the conversation row: the runtime role may not lock turn rows (they are immutable).
        tx.query_opt(
            "select 1 from core.conversation where conversation_id = $1 for update",
            &[&conversation],
        )
        .await?;
        let Some(row) = tx
            .query_opt(&format!("select {COLS} from core.turn where conversation_id = $1 and seq = $2 and role = 'assistant'"), &[&conversation, &seq])
            .await?
        else {
            return Ok(None);
        };
        let total =
            u32::try_from(self.row_to_turn(&row)?.content.chars().count()).unwrap_or(u32::MAX);
        let heard = i32::try_from(delivered_chars.min(total)).unwrap_or(i32::MAX);
        tx.execute(
            "insert into core.turn_delivery (conversation_id, seq, delivered_chars, recorded_at) values ($1, $2, $3, $4) \
             on conflict (conversation_id, seq) do update set delivered_chars = least(core.turn_delivery.delivered_chars, excluded.delivered_chars), recorded_at = excluded.recorded_at",
            &[&conversation, &seq, &heard, &now],
        )
        .await?;
        let stored: i32 = tx
            .query_one("select delivered_chars from core.turn_delivery where conversation_id = $1 and seq = $2", &[&conversation, &seq])
            .await?
            .get(0);
        tx.commit().await?;
        Ok(Some((u32::try_from(stored).unwrap_or(0), total)))
    }

    /// Delivered character counts for the interrupted replies among `seqs`.
    pub async fn deliveries(
        &self,
        conversation: Uuid,
        seqs: &[i64],
    ) -> Result<std::collections::HashMap<i64, u32>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c
            .query("select seq, delivered_chars from core.turn_delivery where conversation_id = $1 and seq = any($2)", &[&conversation, &seqs])
            .await?
            .iter()
            .map(|r| (r.get::<_, i64>(0), u32::try_from(r.get::<_, i32>(1)).unwrap_or(0)))
            .collect())
    }
}
