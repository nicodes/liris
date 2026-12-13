use serde::{Deserialize, Serialize};

/// Path text checked against the supported subset of SVG path syntax.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub(super) struct PathData(String);

impl PathData {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for PathData {
    type Error = String;

    fn try_from(data: String) -> Result<Self, Self::Error> {
        let mut path = Parser {
            input: data.as_bytes(),
            position: 0,
        };
        path.skip_whitespace();
        if path.peek() != Some(b'M') {
            return Err("path must start with M".into());
        }
        let mut has_segment = false;
        while let Some(command) = path.take() {
            let count = match command {
                b'M' | b'L' => 2,
                b'Q' => 4,
                b'C' => 6,
                b'Z' => 0,
                _ => return Err(path.error("expected an explicit M, L, Q, C or Z command")),
            };
            for index in 0..count {
                path.skip_whitespace();
                if index > 0 && path.peek() == Some(b',') {
                    path.take();
                    path.skip_whitespace();
                }
                path.number()?;
            }
            has_segment |= matches!(command, b'L' | b'Q' | b'C');
            path.skip_whitespace();
        }
        if !has_segment {
            return Err("path must contain an L, Q or C drawing segment".into());
        }
        Ok(Self(data))
    }
}

struct Parser<'a> {
    input: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.get(self.position).copied()
    }

    fn take(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.position += 1;
        Some(byte)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.take();
        }
    }

    fn skip_sign(&mut self) {
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.take();
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.position;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.take();
        }
        self.position - start
    }

    fn number(&mut self) -> Result<(), String> {
        let start = self.position;
        self.skip_sign();
        let whole_digits = self.digits();
        let decimal_digits = if self.peek() == Some(b'.') {
            self.take();
            self.digits()
        } else {
            0
        };
        if whole_digits + decimal_digits == 0 {
            return Err(self.error("expected a coordinate"));
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.take();
            self.skip_sign();
            if self.digits() == 0 {
                return Err(self.error("expected exponent digits"));
            }
        }
        let token = std::str::from_utf8(&self.input[start..self.position])
            .expect("the number scanner consumes ASCII bytes");
        if !token.parse::<f64>().is_ok_and(f64::is_finite) {
            return Err(self.error("expected a finite coordinate"));
        }
        Ok(())
    }

    fn error(&self, message: &str) -> String {
        format!("invalid path at byte {}: {message}", self.position)
    }
}
