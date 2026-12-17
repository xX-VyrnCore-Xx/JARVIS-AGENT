//! Runs the real model. Needs the weights (`scripts/fetch_embedding_model.sh`) and `JARVIS_EMBED_DIR`; without them
//! the test says so and returns, so CI without the 470 MB download is not red but also does not claim a pass for it.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use jarvis_embed::{Embedder, Role, cosine};

fn model() -> Option<Embedder> {
    let Some(dir) = std::env::var_os("JARVIS_EMBED_DIR").map(PathBuf::from) else {
        eprintln!("JARVIS_EMBED_DIR not set: real-model test NOT run");
        return None;
    };
    Some(Embedder::load(&dir).unwrap())
}

#[test]
fn italian_paraphrases_are_closer_than_unrelated_sentences() {
    let Some(m) = model() else { return };
    let v = m
        .embed(
            &[
                "Imposta un timer di cinque minuti",
                "Metti un conto alla rovescia di 5 minuti",
                "Qual è la capitale della Francia?",
            ],
            Role::Passage,
        )
        .unwrap();
    assert_eq!(v[0].len(), 384);
    assert!((cosine(&v[0], &v[0]) - 1.0).abs() < 1e-3, "not unit length");
    let near = cosine(&v[0], &v[1]);
    let far = cosine(&v[0], &v[2]);
    assert!(near > far + 0.05, "paraphrase {near} vs unrelated {far}");
}

#[test]
fn batching_does_not_change_the_vectors() {
    let Some(m) = model() else { return };
    let a = m.embed(&["Apri il file delle note"], Role::Query).unwrap();
    let b = m
        .embed(
            &[
                "Apri il file delle note",
                "Una frase molto più lunga per forzare il padding nel batch",
            ],
            Role::Query,
        )
        .unwrap();
    assert!(
        cosine(&a[0], &b[0]) > 0.999,
        "padding changed the embedding"
    );
}
