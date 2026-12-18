//! Memory retrieval: BM25 alone against BM25 fused with the local embedding, on a small labelled set
//! (`eval/datasets/memory_retrieval.json`). The set is authored by the assistant, small and not independent: the numbers
//! compare the two rankers on it, they are not a benchmark of record, and any gate chosen from a sweep is tuned on it.

use jarvis_domain::memory::{Doc, SemanticGate, rank, rank_hybrid};
use jarvis_embed::{Embedder, MODEL, Role, cosine};
use serde_json::{Value, json};

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

struct Tally {
    n: usize,
    hit1: usize,
    hit3: usize,
    rr: f64,
}

impl Tally {
    const fn new() -> Self {
        Self {
            n: 0,
            hit1: 0,
            hit3: 0,
            rr: 0.0,
        }
    }

    fn add(&mut self, ranked: &[String], relevant: &str) {
        self.n += 1;
        if let Some(p) = ranked.iter().position(|id| id == relevant) {
            self.hit1 += usize::from(p == 0);
            self.hit3 += usize::from(p < 3);
            self.rr += 1.0 / (p as f64 + 1.0);
        }
    }

    fn json(&self) -> Value {
        let n = self.n.max(1) as f64;
        json!({"queries": self.n, "recall_at_1": round3(self.hit1 as f64 / n),
               "recall_at_3": round3(self.hit3 as f64 / n), "mrr": round3(self.rr / n)})
    }
}

fn evaluate(
    data: &Value,
    docs: &[Doc],
    doc_vecs: &[Vec<f32>],
    query_vecs: &[Vec<f32>],
    gate: Option<SemanticGate>,
) -> Value {
    let queries = data["queries"].as_array().map_or(&[][..], Vec::as_slice);
    let (mut para, mut lexical, mut all) = (Tally::new(), Tally::new(), Tally::new());
    let (mut none_total, mut none_returned) = (0usize, 0usize);
    for (q, qv) in queries.iter().zip(query_vecs) {
        let text = q["text"].as_str().unwrap_or("");
        let ranked: Vec<_> = match gate {
            None => rank(text, docs, 120),
            Some(g) => {
                let cos: Vec<f32> = doc_vecs.iter().map(|d| cosine(qv, d)).collect();
                rank_hybrid(text, docs, &cos, g, 120)
            }
        };
        let ids: Vec<String> = ranked.iter().map(|s| s.id.clone()).collect();
        match q["relevant"].as_str() {
            Some(rel) => {
                all.add(&ids, rel);
                if q["kind"] == "paraphrase" {
                    para.add(&ids, rel)
                } else {
                    lexical.add(&ids, rel)
                }
            }
            None => {
                none_total += 1;
                none_returned += usize::from(!ids.is_empty());
            }
        }
    }
    json!({
        "all_answerable": all.json(), "lexical_queries": lexical.json(), "paraphrase_queries": para.json(),
        "unanswerable": {"queries": none_total, "returned_something": none_returned,
            "false_positive_rate": round3(none_returned as f64 / none_total.max(1) as f64)},
    })
}

/// Embeds the set once, then evaluates BM25 alone, the chosen gate, and a small grid of gates.
///
/// # Errors
/// The data is malformed or the embedding failed.
pub fn report(data: &Value, embedder: &Embedder, gate: SemanticGate) -> Result<Value, String> {
    let mems = data["memories"].as_array().ok_or("memories missing")?;
    let docs: Vec<Doc> = mems
        .iter()
        .map(|m| Doc {
            id: m["id"].as_str().unwrap_or("").to_owned(),
            content: m["content"].as_str().unwrap_or("").to_owned(),
            age_days: 0.0,
            confirmed: true,
            confidence: None,
        })
        .collect();
    let texts: Vec<&str> = docs.iter().map(|d| d.content.as_str()).collect();
    let doc_vecs = embedder.embed(&texts, Role::Passage)?;
    let qtexts: Vec<&str> = data["queries"]
        .as_array()
        .ok_or("queries missing")?
        .iter()
        .map(|q| q["text"].as_str().unwrap_or(""))
        .collect();
    let query_vecs = embedder.embed(&qtexts, Role::Query)?;
    let grid: Vec<Value> = [(0.0f32, 1.0f32), (0.80, 0.05), (0.82, 0.03), (0.84, 0.03), (0.86, 0.03), (0.86, 0.02)]
        .iter()
        .map(|&(floor, margin)| {
            json!({"floor": floor, "margin": margin,
                   "result": evaluate(data, &docs, &doc_vecs, &query_vecs, Some(SemanticGate { floor, margin }))})
        })
        .collect();
    Ok(json!({
        "model": MODEL,
        "note": "authored by the assistant; small; not independent; gate values below were chosen on this same set",
        "memories": docs.len(),
        "bm25_only": evaluate(data, &docs, &doc_vecs, &query_vecs, None),
        "hybrid": {"floor": gate.floor, "margin": gate.margin,
                   "result": evaluate(data, &docs, &doc_vecs, &query_vecs, Some(gate))},
        "gate_grid": grid,
    }))
}
