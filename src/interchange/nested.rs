use super::decode::near;

pub(crate) const MAX_DEPTH: usize = 8;
const MAX_VISITS: usize = 32_768;

#[derive(Default)]
pub(crate) struct Budget {
    visits: usize,
    pub(crate) nests: usize,
}

impl Budget {
    pub(crate) fn visit(&mut self, depth: usize) -> Result<(), String> {
        self.visits += 1;
        if depth > MAX_DEPTH || self.visits > MAX_VISITS {
            return Err("nested interchange exceeds the depth or expansion limit".into());
        }
        Ok(())
    }
}

/// A slice of a child clock projected onto its parent clock.
#[derive(Clone, Copy)]
pub(crate) struct Window {
    pub(crate) at: f64,
    pub(crate) start: f64,
    pub(crate) length: f64,
}

impl Window {
    pub(crate) fn intersect(self, at: f64, length: f64) -> Option<(f64, f64, f64)> {
        let first = self.start.max(at);
        let last = (self.start + self.length).min(at + length);
        (last > first && !near(first, last)).then(|| {
            (
                self.at + (first - self.start),
                (first - at).max(0.0),
                last - first,
            )
        })
    }

    pub(crate) fn check(self, duration: f64, format: &str) -> Result<(), String> {
        let end = self.start + self.length;
        if end > duration && !near(end, duration) {
            return Err(format!("{format} nest trim exceeds its child timeline"));
        }
        Ok(())
    }
}
