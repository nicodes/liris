const RADIUS: i32 = 5;
const PATCH: usize = ((RADIUS * 2 + 1) * (RADIUS * 2 + 1)) as usize;
const AMBIGUITY_GAP: f64 = 0.02;
const MIN_CONTRAST: f64 = 7.0;

pub(super) struct Image {
    width: i32,
    height: i32,
    signal: Vec<f64>,
}

impl Image {
    pub(super) fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        let signal = rgba
            .chunks_exact(4)
            .map(|pixel| {
                let luminance = (u32::from(pixel[0]) * 54
                    + u32::from(pixel[1]) * 183
                    + u32::from(pixel[2]) * 19)
                    >> 8;
                f64::from(luminance) + f64::from(pixel[3]) * 0.5
            })
            .collect();
        Self {
            width: width as i32,
            height: height as i32,
            signal,
        }
    }

    fn patch(&self, x: i32, y: i32) -> impl Iterator<Item = f64> + '_ {
        (y - RADIUS..=y + RADIUS).flat_map(move |row| {
            let i = (row * self.width + x - RADIUS) as usize;
            self.signal[i..i + (RADIUS * 2 + 1) as usize]
                .iter()
                .copied()
        })
    }

    fn fits(&self, x: i32, y: i32) -> bool {
        x >= RADIUS && x < self.width - RADIUS && y >= RADIUS && y < self.height - RADIUS
    }
}

pub(super) struct Template {
    values: Vec<f64>,
    norm: f64,
}

pub(super) enum Match {
    Found { pixel: [u32; 2], score: f64 },
    Ambiguous(f64),
    Lost(Option<f64>),
}

impl Template {
    pub(super) fn new(image: &Image, [x, y]: [u32; 2]) -> Result<Self, String> {
        let (x, y) = (x as i32, y as i32);
        if !image.fits(x, y) {
            return Err("Mark a feature at least five pixels inside the rendered artboard".into());
        }
        let mut values = image.patch(x, y).collect::<Vec<_>>();
        let mean = values.iter().sum::<f64>() / PATCH as f64;
        for value in &mut values {
            *value -= mean;
        }
        let norm = values.iter().map(|value| value * value).sum::<f64>().sqrt();
        if norm < MIN_CONTRAST * (PATCH as f64).sqrt() {
            return Err("Choose a textured or high-contrast feature at the anchor frame".into());
        }
        Ok(Self { values, norm })
    }

    pub(super) fn find(
        &self,
        image: &Image,
        [x, y]: [u32; 2],
        radius: u32,
        threshold: f64,
    ) -> Match {
        let (x, y, radius) = (x as i32, y as i32, radius as i32);
        let mut candidates = Vec::new();
        for v in (y - radius).max(RADIUS)..=(y + radius).min(image.height - RADIUS - 1) {
            for u in (x - radius).max(RADIUS)..=(x + radius).min(image.width - RADIUS - 1) {
                let [sum, squares, product] = image.patch(u, v).zip(&self.values).fold(
                    [0.0; 3],
                    |[sum, squares, product], (value, reference)| {
                        [
                            sum + value,
                            squares + value * value,
                            product + value * reference,
                        ]
                    },
                );
                let norm = (squares - sum * sum / PATCH as f64).max(0.0).sqrt();
                if norm >= MIN_CONTRAST * (PATCH as f64).sqrt() {
                    let score = (product / (norm * self.norm)).clamp(0.0, 1.0);
                    candidates.push((u, v, score));
                }
            }
        }
        let Some(&(u, v, score)) = candidates.iter().max_by(|a, b| a.2.total_cmp(&b.2)) else {
            return Match::Lost(None);
        };
        if score < threshold {
            return Match::Lost(Some(score));
        }
        if candidates.iter().any(|&(a, b, other)| {
            (a.abs_diff(u) > 2 || b.abs_diff(v) > 2) && score - other < AMBIGUITY_GAP
        }) {
            return Match::Ambiguous(score);
        }
        Match::Found {
            pixel: [u as u32, v as u32],
            score,
        }
    }
}
