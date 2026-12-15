use std::io::{self, Write};

use crate::bounded_output::LimitedOutput;

pub(crate) struct File {
    out: LimitedOutput,
    offsets: Vec<usize>,
}

impl File {
    pub(crate) fn new(max_bytes: u64, label: &'static str) -> io::Result<Self> {
        let mut out = LimitedOutput::new(max_bytes, label);
        out.write_all(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(Self {
            out,
            offsets: vec![0],
        })
    }

    pub(crate) fn reserve(&mut self) -> usize {
        let id = self.offsets.len();
        self.offsets.push(0);
        id
    }

    pub(crate) fn object(&mut self, id: usize, contents: impl std::fmt::Display) -> io::Result<()> {
        self.begin(id)?;
        writeln!(self.out, "{contents}\nendobj")
    }

    pub(crate) fn raw_object(&mut self, id: usize, contents: &[u8]) -> io::Result<()> {
        self.begin(id)?;
        self.out.write_all(contents)?;
        self.out.write_all(b"\nendobj\n")
    }

    fn begin(&mut self, id: usize) -> io::Result<()> {
        self.offsets[id] = self.out.bytes.len();
        writeln!(self.out, "{id} 0 obj")
    }

    pub(crate) fn stream(&mut self, id: usize, contents: &[u8]) -> io::Result<()> {
        self.begin(id)?;
        writeln!(self.out, "<< /Length {} >>\nstream", contents.len())?;
        self.out.write_all(contents)?;
        self.out.write_all(b"\nendstream\nendobj\n")
    }

    pub(crate) fn finish(mut self, root: usize) -> io::Result<Vec<u8>> {
        let xref = self.out.bytes.len();
        writeln!(
            self.out,
            "xref\n0 {}\n0000000000 65535 f ",
            self.offsets.len()
        )?;
        for &offset in &self.offsets[1..] {
            if offset == 0 {
                return Err(io::Error::other("unwritten PDF object"));
            }
            writeln!(self.out, "{offset:010} 00000 n ")?;
        }
        writeln!(
            self.out,
            "trailer\n<< /Size {} /Root {root} 0 R >>\nstartxref\n{xref}\n%%EOF",
            self.offsets.len()
        )?;
        Ok(self.out.bytes)
    }
}
