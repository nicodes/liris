use std::io::{self, Write};

pub(super) struct LimitedOutput {
    pub(super) bytes: Vec<u8>,
    limit: usize,
    format: &'static str,
}

impl LimitedOutput {
    pub(super) fn new(limit: u64, format: &'static str) -> Self {
        Self {
            bytes: Vec::new(),
            limit: limit as usize,
            format,
        }
    }
}

impl Write for LimitedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let limit = self.limit;
        let needed = self
            .bytes
            .len()
            .checked_add(bytes.len())
            .filter(|size| *size <= limit)
            .ok_or_else(|| {
                let unit = 1024 * 1024;
                let limit = if self.limit.is_multiple_of(unit) {
                    format!("{} MiB", self.limit / unit)
                } else {
                    format!("{} bytes", self.limit)
                };
                io::Error::other(format!("encoded {} exceeds {limit}", self.format))
            })?;
        if needed > self.bytes.capacity() {
            let capacity = self
                .bytes
                .capacity()
                .saturating_mul(2)
                .max(needed)
                .min(limit);
            self.bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .map_err(io::Error::other)?;
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
