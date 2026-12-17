//! Local text embeddings with `intfloat/multilingual-e5-small` (MIT, 384 dimensions, Italian included) on candle.
//!
//! Runs on the CPU, never touches the network and never loads a file whose SHA-256 differs from the pinned value
//! (same rule as the Whisper model, ADR-033). The weights are not in the repository: `scripts/fetch_embedding_model.sh`
//! downloads them once. Free of charge, local-first.

use std::path::Path;

use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use sha2::{Digest, Sha256};
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

/// Model identity recorded with every result that used it.
pub const MODEL: &str = "intfloat/multilingual-e5-small";

/// File name and SHA-256 of what this crate accepts (revision `614241f6`).
pub const PINNED: [(&str, &str); 3] = [
    (
        "config.json",
        "69137736cab8b8903a07fe8afaafdda25aac55415a12a55d1bffa9f581abf959",
    ),
    (
        "tokenizer.json",
        "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
    ),
    (
        "model.safetensors",
        "1a55775f53449dac10a2bcbc312469fac40b96d53198c407081a831f81c98477",
    ),
];

/// The e5 family expects a role prefix; mixing them up lowers quality, so the caller must say which it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A search query.
    Query,
    /// A stored passage (also used for symmetric comparison such as de-duplication).
    Passage,
}

/// A loaded embedding model.
pub struct Embedder {
    model: BertModel,
    tokenizer: Tokenizer,
    device: Device,
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut acc, b| {
            use std::fmt::Write as _;
            let _ = write!(acc, "{b:02x}");
            acc
        }))
}

impl Embedder {
    /// Loads the model from `dir` after checking every pinned hash.
    ///
    /// # Errors
    /// A file is missing, differs from the pinned hash, or cannot be parsed.
    pub fn load(dir: &Path) -> Result<Self, String> {
        for (name, want) in PINNED {
            let got = sha256_file(&dir.join(name))?;
            if got != want {
                return Err(format!("{name}: SHA-256 {got} is not the pinned {want}"));
            }
        }
        let device = Device::Cpu;
        let cfg: Config = serde_json::from_slice(
            &std::fs::read(dir.join("config.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("config.json: {e}"))?;
        let mut tokenizer = Tokenizer::from_file(dir.join("tokenizer.json"))
            .map_err(|e| format!("tokenizer: {e}"))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: 512,
                ..Default::default()
            }))
            .map_err(|e| format!("tokenizer: {e}"))?;
        tokenizer.with_padding(Some(PaddingParams::default()));
        // SAFETY-free path: read the file into memory instead of memory-mapping it.
        let weights = std::fs::read(dir.join("model.safetensors")).map_err(|e| e.to_string())?;
        let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &device)
            .map_err(|e| format!("weights: {e}"))?;
        let model = BertModel::load(vb, &cfg).map_err(|e| format!("model: {e}"))?;
        Ok(Self {
            model,
            tokenizer,
            device,
        })
    }

    /// Unit-length embeddings, one per text, in the order given.
    ///
    /// # Errors
    /// Tokenization or the forward pass failed.
    pub fn embed(&self, texts: &[&str], role: Role) -> Result<Vec<Vec<f32>>, String> {
        let prefix = match role {
            Role::Query => "query: ",
            Role::Passage => "passage: ",
        };
        let mut out = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(16) {
            let inputs: Vec<String> = chunk.iter().map(|t| format!("{prefix}{t}")).collect();
            let enc = self
                .tokenizer
                .encode_batch(inputs, true)
                .map_err(|e| format!("tokenize: {e}"))?;
            let len = enc.first().map_or(0, |e| e.get_ids().len());
            let ids: Vec<u32> = enc
                .iter()
                .flat_map(|e| e.get_ids().iter().copied())
                .collect();
            let mask: Vec<u32> = enc
                .iter()
                .flat_map(|e| e.get_attention_mask().iter().copied())
                .collect();
            let shape = (enc.len(), len);
            let ids = Tensor::from_vec(ids, shape, &self.device).map_err(|e| e.to_string())?;
            let mask = Tensor::from_vec(mask, shape, &self.device).map_err(|e| e.to_string())?;
            let types = ids.zeros_like().map_err(|e| e.to_string())?;
            let hidden = self
                .model
                .forward(&ids, &types, Some(&mask))
                .map_err(|e| format!("forward: {e}"))?;
            // Mean over real tokens only, then L2-normalise.
            let m = mask
                .to_dtype(DType::F32)
                .and_then(|m| m.unsqueeze(2))
                .map_err(|e| e.to_string())?;
            let summed = hidden
                .broadcast_mul(&m)
                .and_then(|h| h.sum(1))
                .map_err(|e| e.to_string())?;
            let counts = m.sum(1).map_err(|e| e.to_string())?;
            let mean = summed.broadcast_div(&counts).map_err(|e| e.to_string())?;
            let norm = mean
                .sqr()
                .and_then(|s| s.sum_keepdim(1))
                .and_then(|s| s.sqrt())
                .map_err(|e| e.to_string())?;
            let unit = mean.broadcast_div(&norm).map_err(|e| e.to_string())?;
            out.extend(unit.to_vec2::<f32>().map_err(|e| e.to_string())?);
        }
        Ok(out)
    }
}

/// Cosine similarity of two unit vectors (their dot product). Different lengths give 0.
#[must_use]
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cosine_of_unit_vectors() {
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(cosine(&[1.0], &[1.0, 0.0]), 0.0);
    }

    #[test]
    fn a_file_with_another_hash_is_refused() {
        let dir = std::env::temp_dir().join(format!("jarvis-embed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, _) in PINNED {
            std::fs::write(dir.join(name), b"not the model").unwrap();
        }
        let err = Embedder::load(&dir).err().unwrap();
        assert!(err.contains("is not the pinned"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
