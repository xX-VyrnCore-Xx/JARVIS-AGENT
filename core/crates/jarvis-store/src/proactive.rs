//! What the proactive engine has already announced (migration 0032): keys and times only.

use crate::{Store, StoreError};

impl Store {
    /// Every mark, as `(key, unix seconds)`.
    pub async fn proactive_marks(&self) -> Result<Vec<(String, i64)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query("select key, at from core.proactive_mark", &[])
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect())
    }

    /// Records (or refreshes) that `key` was announced at `at`.
    pub async fn proactive_mark(&self, key: &str, at: i64) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "insert into core.proactive_mark (key, at) values ($1, $2)
             on conflict (key) do update set at = excluded.at",
            &[&key.chars().take(300).collect::<String>(), &at],
        )
        .await?;
        Ok(())
    }

    /// Forgets marks older than `before` (unix seconds); returns how many.
    pub async fn proactive_prune(&self, before: i64) -> Result<u64, StoreError> {
        let c = self.pool().get().await?;
        Ok(
            c.execute("delete from core.proactive_mark where at < $1", &[&before])
                .await?,
        )
    }
}
