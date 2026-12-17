//! Embedding-based checks of a registered dataset: calibration of what "similar" means for this data, and
//! semantic contamination (how close held-out examples are to training examples). It only measures; it never
//! changes a split, trains anything or tunes a threshold on the test split.

use jarvis_domain::dataset::{Example, Split};
use jarvis_embed::{Embedder, MODEL, Role, cosine};
use serde_json::{Value, json};

fn mean(v: &[f32]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().map(|x| f64::from(*x)).sum::<f64>() / v.len() as f64
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Nearest training example of every example in `split`, summarised.
fn leakage(examples: &[Example], vecs: &[Vec<f32>], split: Split) -> Value {
    let mut best: Vec<(f32, &str, &str)> = Vec::new();
    for (i, e) in examples
        .iter()
        .enumerate()
        .filter(|(_, e)| e.split == split)
    {
        let nearest = examples
            .iter()
            .enumerate()
            .filter(|(_, t)| t.split == Split::Train)
            .map(|(j, t)| (cosine(&vecs[i], &vecs[j]), t.id.as_str()))
            .fold((f32::MIN, ""), |a, b| if b.0 > a.0 { b } else { a });
        best.push((nearest.0, e.id.as_str(), nearest.1));
    }
    best.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
    let sims: Vec<f32> = best.iter().map(|b| b.0).collect();
    let count = |t: f32| sims.iter().filter(|s| **s >= t).count();
    json!({
        "examples": best.len(),
        "mean_nearest_train_similarity": round3(mean(&sims)),
        "max_nearest_train_similarity": best.first().map_or(0.0, |b| round3(f64::from(b.0))),
        "at_least_0_90": count(0.90),
        "at_least_0_95": count(0.95),
        "closest_pairs": best.iter().take(5)
            .map(|b| json!({"example": b.1, "train": b.2, "cosine": round3(f64::from(b.0))})).collect::<Vec<_>>(),
    })
}

/// Embeds every example (as a passage) and reports calibration and contamination.
///
/// # Errors
/// The embedding failed.
pub fn report(examples: &[Example], embedder: &Embedder) -> Result<Value, String> {
    let texts: Vec<&str> = examples.iter().map(|e| e.text.as_str()).collect();
    let vecs = embedder.embed(&texts, Role::Passage)?;
    let (mut same, mut domain, mut other) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..examples.len() {
        for j in (i + 1)..examples.len() {
            let s = cosine(&vecs[i], &vecs[j]);
            if examples[i].scenario_id == examples[j].scenario_id {
                same.push(s);
            } else if examples[i].domain == examples[j].domain {
                domain.push(s);
            } else {
                other.push(s);
            }
        }
    }
    Ok(json!({
        "model": MODEL,
        "dimensions": vecs.first().map_or(0, Vec::len),
        "calibration": {
            "mean_cosine_same_scenario": round3(mean(&same)),
            "mean_cosine_same_domain_other_scenario": round3(mean(&domain)),
            "mean_cosine_other_domain": round3(mean(&other)),
        },
        "validation_vs_train": leakage(examples, &vecs, Split::Validation),
        "test_vs_train": leakage(examples, &vecs, Split::Test),
        "note": "measurement only: no split, label or threshold was changed because of it",
    }))
}
