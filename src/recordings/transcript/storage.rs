use std::io::{Read, Write};

use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, bufread::ZlibDecoder, write::ZlibEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::MAX_TRANSCRIPT_BYTES;

pub(crate) const MAX_POOL_INFLATED: usize = 64 * 1024 * 1024;
pub(crate) const MAX_POOL_RECORDS: usize = 512;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredTranscript {
    pub(crate) digest: String,
    pub(crate) plain_bytes: usize,
    zlib: String,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl StoredTranscript {
    pub(super) fn encode(raw: &[u8]) -> Result<Self, String> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(raw).map_err(|error| error.to_string())?;
        let compressed = encoder.finish().map_err(|error| error.to_string())?;
        Ok(Self {
            digest: digest(raw),
            plain_bytes: raw.len(),
            zlib: STANDARD.encode(compressed),
        })
    }

    pub(super) fn decode(&self) -> Result<Vec<u8>, String> {
        if !(1..=MAX_TRANSCRIPT_BYTES).contains(&self.plain_bytes)
            || self.zlib.len() > (MAX_TRANSCRIPT_BYTES + 64 * 1024).div_ceil(3) * 4
            || self.digest.len() != 64
            || !self
                .digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("Invalid pooled transcript metadata".into());
        }
        let compressed = STANDARD
            .decode(&self.zlib)
            .map_err(|_| "Invalid transcript compression encoding")?;
        let mut decoder = ZlibDecoder::new(compressed.as_slice());
        let mut raw = Vec::with_capacity(self.plain_bytes);
        (&mut decoder)
            .take(self.plain_bytes as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(|_| "Invalid compressed transcript")?;
        if raw.len() != self.plain_bytes
            || decoder.total_in() != compressed.len() as u64
            || digest(&raw) != self.digest
        {
            return Err("Pooled transcript length or digest does not match".into());
        }
        Ok(raw)
    }
}
