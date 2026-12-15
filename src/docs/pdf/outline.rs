use std::collections::BTreeMap;

use kurbo::{Affine, BezPath};
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};

const FACE: &[u8] = include_bytes!("../slides/fonts/DejaVuSans.ttf");

pub(super) struct Outlines {
    font: FontRef<'static>,
    units: f64,
    glyphs: BTreeMap<char, Glyph>,
}

struct Glyph {
    path: BezPath,
    advance: f64,
}

impl Outlines {
    pub(super) fn new() -> Result<Self, String> {
        let font = FontRef::new(FACE).map_err(|_| "cannot open the bundled PDF rendering font")?;
        let units = f64::from(
            font.metrics(Size::unscaled(), LocationRef::default())
                .units_per_em,
        );
        Ok(Self {
            font,
            units,
            glyphs: BTreeMap::new(),
        })
    }

    pub(super) fn path(
        &mut self,
        ch: char,
        transform: Affine,
        size: f64,
        width: f64,
    ) -> Result<String, String> {
        if ch.is_whitespace() {
            return Ok(String::new());
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = self.glyphs.entry(ch) {
            let id = self
                .font
                .charmap()
                .map(ch)
                .ok_or("PDF text has no bundled glyph outline")?;
            let mut pen = Pen(BezPath::new());
            self.font
                .outline_glyphs()
                .get(id)
                .ok_or("PDF text glyph has no outline")?
                .draw(
                    DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                    &mut pen,
                )
                .map_err(|_| "could not draw a PDF glyph outline")?;
            let advance = self
                .font
                .glyph_metrics(Size::unscaled(), LocationRef::default())
                .advance_width(id)
                .map(f64::from)
                .filter(|value| *value > 0.0)
                .ok_or("PDF text glyph has no supported advance")?;
            if pen.0.elements().is_empty() {
                return Err("PDF text glyph has an empty outline".into());
            }
            entry.insert(Glyph {
                path: pen.0,
                advance,
            });
        }
        let glyph = &self.glyphs[&ch];
        let matrix =
            transform * Affine::scale_non_uniform(width / glyph.advance, size / self.units);
        Ok((matrix * &glyph.path).to_svg())
    }
}

struct Pen(BezPath);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), f64::from(y)));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0
            .quad_to((f64::from(a), f64::from(b)), (f64::from(x), f64::from(y)));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.curve_to(
            (f64::from(a), f64::from(b)),
            (f64::from(c), f64::from(d)),
            (f64::from(x), f64::from(y)),
        );
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}
