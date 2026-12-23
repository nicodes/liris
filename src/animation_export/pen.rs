//! Labels on a sheet of pictures.

pub(crate) const PAPER: [u8; 4] = [24, 24, 27, 255];
pub(crate) const MUTED: [u8; 4] = [161, 161, 170, 255];
pub(crate) const INK: [u8; 4] = [255, 255, 255, 255];
const DOT: u32 = 2;

/// Writes labels with a small built-in dot font. It needs no font file.
pub(crate) struct Pen<'a> {
    sheet: &'a mut [u8],
    width: u32,
    /// Nothing is written from this column on.
    pub(crate) right: u32,
    pub(crate) color: [u8; 4],
    x: u32,
    y: u32,
}

impl<'a> Pen<'a> {
    pub(crate) fn at(sheet: &'a mut [u8], width: u32, x: u32, y: u32) -> Self {
        Self {
            sheet,
            width,
            right: width,
            color: INK,
            x,
            y,
        }
    }

    pub(crate) fn write(&mut self, text: &str) {
        for character in text.chars() {
            let rows = glyph(character);
            for (row, bits) in (0..).zip(rows) {
                for column in 0..5 {
                    if bits & (16 >> column) != 0 {
                        self.dot(self.x + column * DOT, self.y + row * DOT);
                    }
                }
            }
            self.x += 6 * DOT;
        }
    }

    fn dot(&mut self, x: u32, y: u32) {
        for (x, y) in (0..DOT).flat_map(|row| (0..DOT).map(move |column| (x + column, y + row))) {
            if x < self.right {
                let start = ((y * self.width + x) * 4) as usize;
                self.sheet[start..start + 4].copy_from_slice(&self.color);
            }
        }
    }
}

/// Seven rows of five dots. The highest of the five bits is on the left.
fn glyph(character: char) -> [u8; 7] {
    match character {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        's' => [0, 0, 15, 16, 14, 1, 30],
        _ => [0; 7],
    }
}
