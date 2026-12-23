use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod endpoints;
mod outline;
mod simplify;
mod subdivide;
pub use endpoints::{MAX_ENDPOINT_COMMANDS, PathEndpointEdit};
pub use outline::{MAX_OUTLINE_OUTPUT_COMMANDS, MAX_OUTLINE_SOURCE_COMMANDS, StrokeOutline};
pub use simplify::{MAX_SIMPLIFY_PATH_COMMANDS, PathSimplification, SimplifyPathOptions};
pub use subdivide::{
    MAX_SUBDIVISION_OUTPUT_COMMANDS, MAX_SUBDIVISION_SOURCE_COMMANDS, PathAnchorInsertion,
    PathAnchorPlan,
};

/// Path text checked against the supported subset of SVG path syntax.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub(super) struct PathData(String);

impl PathData {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
    /// Accepts only the stored form: one explicit absolute command per segment.
    pub(super) fn strict(data: String) -> Result<Self, String> {
        parse(&data)?;
        Ok(Self(data))
    }

    /// Coordinate pairs in one command. The anchor is the last pair.
    pub(super) fn pairs(&self, segment: usize) -> Option<usize> {
        let segments = self.segments();
        segments
            .get(segment)
            .map(|segment| segment.coordinates.len() / 2)
    }

    pub(super) fn points(&self) -> Value {
        let mut points = Vec::new();
        for (segment, command) in self.segments().into_iter().enumerate() {
            let pairs = command.coordinates.chunks_exact(2);
            let count = pairs.len();
            for (point, pair) in pairs.enumerate() {
                points.push(json!({
                    "segment": segment,
                    "point": point,
                    "command": char::from(command.command),
                    "role": if point + 1 == count { "anchor" } else { "control" },
                    "x": pair[0].value,
                    "y": pair[1].value,
                }));
            }
        }
        Value::Array(points)
    }

    pub(super) fn move_point(
        &mut self,
        segment: usize,
        point: usize,
        x: f64,
        y: f64,
    ) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("path point coordinates must be finite".into());
        }
        let commands = self.segments();
        let command = commands
            .get(segment)
            .ok_or_else(|| format!("path segment {segment} is out of bounds"))?;
        let pair = command
            .coordinates
            .chunks_exact(2)
            .nth(point)
            .ok_or_else(|| format!("path point {point} is out of bounds for segment {segment}"))?;
        if pair[0].value == x && pair[1].value == y {
            return Ok(());
        }

        let start = pair[0].span.start;
        let end = pair[1].span.end;
        let mut replacement = String::new();
        // Compact SVG coordinates can omit the delimiter before a sign or decimal point.
        if point > 0 && command.coordinates[point * 2 - 1].span.end == start {
            replacement.push(' ');
        }
        let delimiter = &self.0[pair[0].span.end..pair[1].span.start];
        let delimiter = if delimiter.is_empty() { " " } else { delimiter };
        replacement.push_str(&format!("{x}{delimiter}{y}"));
        if command
            .coordinates
            .get(point * 2 + 2)
            .is_some_and(|next| next.span.start == end)
        {
            replacement.push(' ');
        }
        self.0.replace_range(start..end, &replacement);
        Ok(())
    }

    pub(super) fn segments(&self) -> Vec<Segment> {
        parse(&self.0).expect("path data is validated at construction and on edits")
    }

    pub(super) fn bounded_segments(&self, maximum: usize) -> Result<Vec<Segment>, String> {
        parse_with_limit(&self.0, maximum)
    }
}

impl TryFrom<String> for PathData {
    type Error = String;

    fn try_from(data: String) -> Result<Self, Self::Error> {
        match parse(&data) {
            Ok(_) => Ok(Self(data)),
            // Every other SVG path command is rewritten to the stored form.
            Err(error) => crate::svg_import::path::normalize(&data).map_err(|other| {
                let stored = |byte: u8| b"MLQCZeE".contains(&byte) || !byte.is_ascii_alphabetic();
                if data.bytes().all(stored) {
                    error
                } else {
                    other
                }
            }),
        }
    }
}

pub(super) struct Segment {
    span: Range<usize>,
    pub(super) command: u8,
    pub(super) coordinates: Vec<Coordinate>,
}

pub(super) struct Coordinate {
    pub(super) value: f64,
    span: Range<usize>,
}

fn parse(data: &str) -> Result<Vec<Segment>, String> {
    parse_with_limit(data, usize::MAX)
}

fn parse_with_limit(data: &str, maximum: usize) -> Result<Vec<Segment>, String> {
    let mut path = Parser {
        input: data.as_bytes(),
        position: 0,
    };
    path.skip_whitespace();
    if path.peek() != Some(b'M') {
        return Err("path must start with M".into());
    }
    let mut has_segment = false;
    let mut segments = Vec::new();
    while let Some(command) = path.take() {
        let start = path.position - 1;
        if segments.len() == maximum {
            return Err(format!(
                "path exceeds the {maximum}-command simplification limit"
            ));
        }
        let count = match command {
            b'M' | b'L' => 2,
            b'Q' => 4,
            b'C' => 6,
            b'Z' => 0,
            _ => return Err(path.error("expected an explicit M, L, Q, C or Z command")),
        };
        let mut coordinates = Vec::with_capacity(count);
        for index in 0..count {
            path.skip_whitespace();
            if index > 0 && path.peek() == Some(b',') {
                path.take();
                path.skip_whitespace();
            }
            coordinates.push(path.number()?);
        }
        segments.push(Segment {
            span: start..path.position,
            command,
            coordinates,
        });
        has_segment |= matches!(command, b'L' | b'Q' | b'C');
        path.skip_whitespace();
    }
    if !has_segment {
        return Err("path must contain an L, Q or C drawing segment".into());
    }
    Ok(segments)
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

    fn number(&mut self) -> Result<Coordinate, String> {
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
        let Ok(value) = token.parse::<f64>() else {
            return Err(self.error("expected a finite coordinate"));
        };
        if !value.is_finite() {
            return Err(self.error("expected a finite coordinate"));
        }
        Ok(Coordinate {
            value,
            span: start..self.position,
        })
    }

    fn error(&self, message: &str) -> String {
        format!("invalid path at byte {}: {message}", self.position)
    }
}
