//! Local embedding for memory search (ADR-037): the model runs in this process on the CPU, with no network. Vectors of
//! stored memories are cached in memory by (id, updated_at), so an edit invalidates its own entry and nothing is written
//! to disk. Candidates were already filtered by policy before they reach this code (REQ-RET-002).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use jarvis_embed::{Embedder, Role, cosine};

/// Cache bound: when exceeded the cache is cleared (it is rebuilt lazily).
const CACHE_CAP: usize = 8_000;

/// A loaded model plus the vector cache.
pub(crate) struct MemoryEmbedder {
    model: Embedder,
    cache: Mutex<HashMap<(String, i64), Vec<f32>>>,
}

impl MemoryEmbedder {
    pub(crate) fn load(dir: &Path) -> Result<Self, String> {
        Ok(Self {
            model: Embedder::load(dir)?,
            cache: Mutex::default(),
        })
    }

    /// Cosine of the query against each `(id, updated_at, content)`; blocking CPU work, call from `spawn_blocking`.
    pub(crate) fn cosines(
        &self,
        query: &str,
        docs: &[(String, i64, String)],
    ) -> Result<Vec<f32>, String> {
        let q = self
            .model
            .embed(&[query], Role::Query)?
            .pop()
            .ok_or("no query vector")?;
        let mut cache = self.cache.lock().map_err(|_| "cache poisoned")?;
        if cache.len() > CACHE_CAP {
            cache.clear();
        }
        let missing: Vec<usize> = (0..docs.len())
            .filter(|i| !cache.contains_key(&(docs[*i].0.clone(), docs[*i].1)))
            .collect();
        if !missing.is_empty() {
            let texts: Vec<&str> = missing.iter().map(|i| docs[*i].2.as_str()).collect();
            let vecs = self.model.embed(&texts, Role::Passage)?;
            for (i, v) in missing.iter().zip(vecs) {
                cache.insert((docs[*i].0.clone(), docs[*i].1), v);
            }
        }
        Ok(docs
            .iter()
            .map(|d| {
                cache
                    .get(&(d.0.clone(), d.1))
                    .map_or(f32::NAN, |v| cosine(&q, v))
            })
            .collect())
    }
}
