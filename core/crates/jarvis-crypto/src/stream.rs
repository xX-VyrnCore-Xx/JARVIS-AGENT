//! Chunked authenticated encryption for large files such as backups (REQ-PRV-004).
//!
//! Layout: `JVST` | version(1) | repeated { sealed_len u32 BE | sealed chunk }. Each chunk is sealed
//! with context `index u64 BE | final u8`, so reordering, dropping, duplicating or appending chunks
//! and truncating the stream are all detected: the last chunk (possibly empty) carries `final = 1`
//! and nothing may follow it.

use std::io::{Read, Write};

use crate::Cipher;
use crate::keyring::CryptoError;

const MAGIC: &[u8; 4] = b"JVST";
const VERSION: u8 = 1;
/// Plaintext bytes per chunk.
pub const CHUNK: usize = 1 << 20;

fn ctx(index: u64, last: bool) -> [u8; 9] {
    let mut c = [0u8; 9];
    c[..8].copy_from_slice(&index.to_be_bytes());
    c[8] = u8::from(last);
    c
}

fn io(e: &std::io::Error) -> CryptoError {
    let _ = e;
    CryptoError::Format("stream i/o")
}

fn fill<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<usize, CryptoError> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io(&e)),
        }
    }
    Ok(n)
}

/// Encrypts `input` to `output`; returns the number of plaintext bytes.
pub fn seal_stream<R: Read, W: Write>(
    cipher: &Cipher,
    purpose: &str,
    mut input: R,
    mut output: W,
) -> Result<u64, CryptoError> {
    output
        .write_all(MAGIC)
        .and_then(|()| output.write_all(&[VERSION]))
        .map_err(|e| io(&e))?;
    let mut total = 0u64;
    let mut index = 0u64;
    let mut cur = vec![0u8; CHUNK];
    let mut next = vec![0u8; CHUNK];
    let mut cur_len = fill(&mut input, &mut cur)?;
    loop {
        // Look ahead one chunk to know whether `cur` is the final one.
        let next_len = if cur_len == CHUNK {
            fill(&mut input, &mut next)?
        } else {
            0
        };
        let last = next_len == 0;
        let sealed = cipher.seal(purpose, &ctx(index, last), &cur[..cur_len])?;
        let len =
            u32::try_from(sealed.len()).map_err(|_| CryptoError::Format("chunk too large"))?;
        output
            .write_all(&len.to_be_bytes())
            .and_then(|()| output.write_all(&sealed))
            .map_err(|e| io(&e))?;
        total += cur_len as u64;
        if last {
            output.flush().map_err(|e| io(&e))?;
            return Ok(total);
        }
        std::mem::swap(&mut cur, &mut next);
        cur_len = next_len;
        index += 1;
    }
}

/// Decrypts a stream produced by [`seal_stream`], writing plaintext to `output` only after each
/// chunk authenticated. Returns the plaintext length. Any tampering or truncation is an error.
pub fn open_stream<R: Read, W: Write>(
    cipher: &Cipher,
    purpose: &str,
    mut input: R,
    mut output: W,
) -> Result<u64, CryptoError> {
    let mut head = [0u8; 5];
    if fill(&mut input, &mut head)? != 5 || &head[..4] != MAGIC || head[4] != VERSION {
        return Err(CryptoError::Format("not a JARVIS encrypted stream"));
    }
    let mut total = 0u64;
    let mut index = 0u64;
    let mut prefix = [0u8; 4];
    if fill(&mut input, &mut prefix)? != 4 {
        return Err(CryptoError::Format("truncated stream"));
    }
    loop {
        let len = u32::from_be_bytes(prefix) as usize;
        if len > CHUNK + 1024 {
            return Err(CryptoError::Format("oversized chunk"));
        }
        let mut sealed = vec![0u8; len];
        if fill(&mut input, &mut sealed)? != len {
            return Err(CryptoError::Format("truncated stream"));
        }
        // Whether another chunk follows decides which context this chunk must authenticate under.
        let got = fill(&mut input, &mut prefix)?;
        let more = match got {
            0 => false,
            4 => true,
            _ => return Err(CryptoError::Format("truncated stream")),
        };
        let pt = cipher.open(purpose, &ctx(index, !more), &sealed)?;
        output.write_all(&pt).map_err(|e| io(&e))?;
        total += pt.len() as u64;
        if !more {
            output.flush().map_err(|e| io(&e))?;
            return Ok(total);
        }
        index += 1;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Keyring;

    fn cipher() -> Cipher {
        Cipher::new(Keyring::generate(1).unwrap())
    }

    fn roundtrip(n: usize) {
        let c = cipher();
        let data: Vec<u8> = (0..n).map(|i| u8::try_from(i % 251).unwrap()).collect();
        let mut sealed = Vec::new();
        assert_eq!(
            seal_stream(&c, "t", &data[..], &mut sealed).unwrap(),
            n as u64
        );
        let mut out = Vec::new();
        assert_eq!(
            open_stream(&c, "t", &sealed[..], &mut out).unwrap(),
            n as u64
        );
        assert_eq!(out, data);
    }

    #[test]
    fn roundtrips_around_chunk_boundaries() {
        for n in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 17] {
            roundtrip(n);
        }
    }

    #[test]
    fn truncation_reordering_tampering_and_wrong_purpose_are_detected() {
        let c = cipher();
        let data = vec![7u8; 2 * CHUNK + 5];
        let mut sealed = Vec::new();
        seal_stream(&c, "t", &data[..], &mut sealed).unwrap();
        let open = |b: &[u8], p: &str| open_stream(&c, p, b, std::io::sink());
        assert!(open(&sealed, "t").is_ok());
        assert!(open(&sealed, "other").is_err());
        // Cut at a chunk boundary: the previous chunk was not marked final.
        let first = 5 + 4 + u32::from_be_bytes(sealed[5..9].try_into().unwrap()) as usize;
        assert!(open(&sealed[..first], "t").is_err());
        assert!(open(&sealed[..sealed.len() - 1], "t").is_err());
        // Flip one byte in the middle.
        let mut bad = sealed.clone();
        let mid = bad.len() / 2;
        bad[mid] ^= 1;
        assert!(open(&bad, "t").is_err());
        // Swap the first two chunks.
        let l1 = u32::from_be_bytes(sealed[5..9].try_into().unwrap()) as usize;
        let second =
            first + 4 + u32::from_be_bytes(sealed[first..first + 4].try_into().unwrap()) as usize;
        let mut swapped = sealed[..5].to_vec();
        swapped.extend_from_slice(&sealed[first..second]);
        swapped.extend_from_slice(&sealed[5..5 + 4 + l1]);
        swapped.extend_from_slice(&sealed[second..]);
        assert!(open(&swapped, "t").is_err());
        assert!(open(b"garbage", "t").is_err());
        assert!(open(b"", "t").is_err());
    }
}
