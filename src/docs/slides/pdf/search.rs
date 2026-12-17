use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write as _,
    io::{self, Write},
};

use crate::docs::slides::render::TextLine;
use crate::pdf_file::File;

#[derive(Default)]
pub(in crate::docs) struct Search {
    codes: HashMap<char, (usize, u8)>,
    fonts: Vec<Font>,
}

struct Font {
    object: usize,
    chars: Vec<char>,
}

impl Search {
    pub(in crate::docs) fn line(
        &mut self,
        file: &mut File,
        out: &mut impl Write,
        used: &mut BTreeSet<usize>,
        line: &TextLine,
        position: [f64; 2],
        size: f64,
    ) -> io::Result<()> {
        let n = line.source.chars().count();
        if n == 0 {
            return Ok(());
        }
        let [x, y] = position;
        let sx = (line.width / (n as f64 * 0.6 * size)).max(0.01);
        self.run(
            file,
            out,
            used,
            &line.source,
            format_args!("{sx:.5} 0 0 -1 {x:.4} {y:.4}"),
            size,
        )
    }

    pub(in crate::docs) fn run(
        &mut self,
        file: &mut File,
        out: &mut impl Write,
        used: &mut BTreeSet<usize>,
        text: &str,
        matrix: std::fmt::Arguments<'_>,
        size: f64,
    ) -> io::Result<()> {
        let mut actual = String::from("FEFF");
        for unit in text.encode_utf16() {
            let _ = write!(actual, "{unit:04X}");
        }
        writeln!(
            out,
            "/Span << /ActualText <{actual}> >> BDC\nBT 3 Tr {matrix} Tm"
        )?;
        let mut group = None;
        for ch in text.chars() {
            let (font, code) = *self.codes.entry(ch).or_insert_with(|| {
                if self.fonts.last().is_none_or(|font| font.chars.len() == 255) {
                    self.fonts.push(Font {
                        object: file.reserve(),
                        chars: Vec::new(),
                    });
                }
                let font = self.fonts.last_mut().expect("font allocated");
                font.chars.push(ch);
                (font.object, font.chars.len() as u8)
            });
            if group != Some(font) {
                if group.is_some() {
                    out.write_all(b"> Tj\n")?;
                }
                writeln!(out, "/F{font} {size:.4} Tf")?;
                out.write_all(b"<")?;
                used.insert(font);
                group = Some(font);
            }
            write!(out, "{code:02X}")?;
        }
        out.write_all(b"> Tj ET EMC\n")
    }

    pub(in crate::docs) fn finish(self, file: &mut File) -> io::Result<()> {
        if self.fonts.is_empty() {
            return Ok(());
        }
        let glyph = file.reserve();
        file.stream(glyph, b"600 0 d0")?;
        for font in self.fonts {
            let unicode = file.reserve();
            let mut cmap = String::from(
                "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /SlideText def\n/CMapType 2 def\n1 begincodespacerange\n<01> <FF>\nendcodespacerange\n",
            );
            for (block, chars) in font.chars.chunks(100).enumerate() {
                let _ = writeln!(cmap, "{} beginbfchar", chars.len());
                for (index, ch) in chars.iter().enumerate() {
                    let _ = write!(cmap, "<{:02X}> <", block * 100 + index + 1);
                    for u in ch.encode_utf16(&mut [0; 2]) {
                        let _ = write!(cmap, "{u:04X}");
                    }
                    cmap.push_str(">\n");
                }
                cmap.push_str("endbfchar\n");
            }
            cmap.push_str("endcmap CMapName currentdict /CMap defineresource pop end end\n");
            file.stream(unicode, cmap.as_bytes())?;
            let mut procs = String::new();
            let mut names = String::new();
            for code in 1..=font.chars.len() {
                let _ = write!(procs, "/g{code} {glyph} 0 R ");
                let _ = write!(names, "/g{code} ");
            }
            file.object(font.object, format_args!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [0 -200 600 800] /FontMatrix [.001 0 0 .001 0 0] /CharProcs <<{procs}>> /Encoding << /Type /Encoding /Differences [1 {names}] >> /FirstChar 1 /LastChar {} /Widths [{}] /Resources <<>> /ToUnicode {unicode} 0 R >>",
                font.chars.len(), "600 ".repeat(font.chars.len()),
            ))?;
        }
        Ok(())
    }
}
