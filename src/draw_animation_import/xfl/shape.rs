use std::collections::BTreeMap;
use std::fmt::Write;

use kurbo::{Affine, BezPath, Point};
use roxmltree::Node;

use super::{child, number, required, tag};

const MAX_EDGES: usize = 2000;

#[derive(Clone, Debug)]
pub(super) struct Art {
    pub(super) path: BezPath,
    pub(super) paint: String,
    pub(super) alpha: f64,
    pub(super) stroke: Option<f64>,
    pub(super) cap: &'static str,
    pub(super) join: &'static str,
}

impl Art {
    pub(super) fn svg(&self, matrix: Affine) -> String {
        let path = matrix * self.path.clone();
        let mut output = String::new();
        if let Some(width) = self.stroke {
            write!(output,"<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\" opacity=\"{}\"/>",
                path.to_svg(),self.paint,self.cap,self.join,self.alpha).unwrap();
        } else {
            write!(
                output,
                "<path d=\"{}\" fill=\"{}\" fill-rule=\"evenodd\" opacity=\"{}\"/>",
                path.to_svg(),
                self.paint,
                self.alpha
            )
            .unwrap();
        }
        output
    }

    pub(super) fn transformed(&self, matrix: Affine) -> Result<Art, String> {
        let mut art = self.clone();
        if self.stroke.is_some() && matrix != Affine::IDENTITY {
            // Keep the native stroke transform rather than changing its width.
            return Err("XFL stroke geometry requires the original affine transform".into());
        }
        art.path = matrix * art.path;
        Ok(art)
    }
}

#[derive(Clone, Debug)]
struct Style {
    color: String,
    alpha: f64,
    width: Option<f64>,
    cap: &'static str,
    join: &'static str,
}

pub(super) fn paint(node: Node<'_, '_>) -> Result<(String, f64), String> {
    let color = required(node, "color")?;
    if !crate::valid_hex_paint(color) || color.len() != 7 {
        return Err(format!("unsupported XFL solid color {color:?}"));
    }
    let alpha = number(node, "alpha", 1.0)?;
    if !(0.0..=1.0).contains(&alpha) {
        return Err("XFL paint alpha must be within 0..1".into());
    }
    Ok((color.to_ascii_lowercase(), alpha))
}

fn styles(node: Node<'_, '_>, section: &str) -> Result<BTreeMap<u32, Style>, String> {
    let mut result = BTreeMap::new();
    let Some(container) = child(node, section) else {
        return Ok(result);
    };
    for row in container.children().filter(Node::is_element) {
        let index = super::integer(row, "index", 0)?;
        if index == 0 || index > 1024 || result.contains_key(&index) {
            return Err("invalid or repeated XFL paint style index".into());
        }
        let stroke = section == "strokes";
        if tag(row) != if stroke { "StrokeStyle" } else { "FillStyle" } {
            return Err("unsupported XFL paint style entry".into());
        }
        let style = one_child(row)?;
        let (solid, width, cap, join) = if stroke {
            if tag(style) != "SolidStroke"
                || style
                    .attribute("scaleMode")
                    .is_some_and(|mode| mode != "normal")
            {
                return Err(
                    "XFL editable strokes require a solid stroke with normal scaling".into(),
                );
            }
            let cap = match style.attribute("caps") {
                None | Some("round") => "round",
                Some("none") => "butt",
                Some("square") => "square",
                _ => return Err("unsupported XFL stroke cap".into()),
            };
            let join = match style.attribute("joints") {
                None | Some("round") => "round",
                Some("miter") => "miter",
                Some("bevel") => "bevel",
                _ => return Err("unsupported XFL stroke join".into()),
            };
            let width = number(style, "weight", 1.0)?;
            if !(0.01..=255.0).contains(&width) {
                return Err("XFL stroke width is outside its supported range".into());
            }
            (
                one_child(child(style, "fill").ok_or("XFL stroke lacks a fill")?)?,
                Some(width),
                cap,
                join,
            )
        } else {
            (style, None, "round", "round")
        };
        if tag(solid) != "SolidColor" {
            return Err("XFL editable fills require solid colors".into());
        }
        let (color, alpha) = paint(solid)?;
        result.insert(
            index,
            Style {
                color,
                alpha,
                width,
                cap,
                join,
            },
        );
    }
    Ok(result)
}

fn one_child<'a, 'b>(node: Node<'a, 'b>) -> Result<Node<'a, 'b>, String> {
    let mut children = node.children().filter(Node::is_element);
    let one = children.next().ok_or("XFL style has no paint")?;
    if children.next().is_some() {
        return Err("XFL style has multiple paint elements".into());
    }
    Ok(one)
}

pub(super) fn read(node: Node<'_, '_>) -> Result<Vec<Art>, String> {
    let fills = styles(node, "fills")?;
    let strokes = styles(node, "strokes")?;
    let Some(edges) = child(node, "edges") else {
        return Ok(Vec::new());
    };
    let mut boundaries: BTreeMap<(bool, u32), Vec<Segment>> = BTreeMap::new();
    let mut count = 0usize;
    for edge in edges.children().filter(Node::is_element) {
        if tag(edge) != "Edge" {
            return Err("unsupported XFL edge record".into());
        }
        let Some(data) = edge.attribute("edges") else {
            return Err("XFL edge record lacks supported edge geometry".into());
        };
        let forward = super::integer(edge, "fillStyle1", 0)?;
        let reversed = super::integer(edge, "fillStyle0", 0)?;
        let stroke = super::integer(edge, "strokeStyle", 0)?;
        let segments = parse_edges(data)?;
        count += segments.len();
        if count > MAX_EDGES {
            return Err("XFL shape exceeds the edge budget".into());
        }
        for (is_stroke, id, reverse) in [
            (false, forward, false),
            (false, reversed, true),
            (true, stroke, false),
        ] {
            if id == 0 || !is_stroke && forward == reversed {
                continue;
            }
            let entry = boundaries.entry((is_stroke, id)).or_default();
            if reverse {
                entry.extend(segments.iter().rev().copied().map(Segment::reverse));
            } else {
                entry.extend(segments.iter().copied());
            }
        }
    }
    let mut art = Vec::new();
    for ((stroke, id), edges) in boundaries {
        let style = if stroke {
            strokes.get(&id)
        } else {
            fills.get(&id)
        }
        .ok_or("XFL edge references an undefined paint style")?;
        let path = stitch(edges, !stroke)?;
        if !path.elements().is_empty() {
            art.push(Art {
                path,
                paint: style.color.clone(),
                alpha: style.alpha,
                stroke: style.width,
                cap: style.cap,
                join: style.join,
            });
        }
    }
    Ok(art)
}

#[derive(Clone, Copy)]
struct Segment {
    start: Point,
    end: Point,
    curve: Curve,
}

#[derive(Clone, Copy)]
enum Curve {
    Line,
    Quad(Point),
    Cubic(Point, Point),
}

impl Segment {
    fn reverse(self) -> Self {
        Self {
            start: self.end,
            end: self.start,
            curve: match self.curve {
                Curve::Cubic(a, b) => Curve::Cubic(b, a),
                other => other,
            },
        }
    }
    fn write(self, path: &mut BezPath) {
        match self.curve {
            Curve::Line => path.line_to(self.end),
            Curve::Quad(control) => path.quad_to(control, self.end),
            Curve::Cubic(a, b) => path.curve_to(a, b, self.end),
        }
    }
}

fn stitch(mut segments: Vec<Segment>, closed: bool) -> Result<BezPath, String> {
    let mut path = BezPath::new();
    while !segments.is_empty() {
        let first = segments.remove(0);
        path.move_to(first.start);
        first.write(&mut path);
        let mut at = first.end;
        while at != first.start {
            let Some(index) = segments.iter().position(|segment| segment.start == at) else {
                break;
            };
            let segment = segments.remove(index);
            segment.write(&mut path);
            at = segment.end;
        }
        if at == first.start {
            path.close_path();
        } else if closed {
            return Err("XFL filled edges do not form closed contours".into());
        }
    }
    Ok(path)
}

fn parse_edges(input: &str) -> Result<Vec<Segment>, String> {
    let mut parser = Edges(input.as_bytes(), 0);
    let mut position = None;
    let mut result = Vec::new();
    while let Some(command) = parser.next() {
        if result.len() >= MAX_EDGES {
            return Err("XFL edge chain exceeds its limit".into());
        }
        if matches!(command, b'S' | b's') {
            parser.coordinate()?;
            continue;
        }
        if command == b'!' {
            position = Some(parser.point()?);
            continue;
        }
        let start = position.ok_or("XFL path must start with a move")?;
        let curve = match command {
            b'|' => Curve::Line,
            b'[' => Curve::Quad(parser.point()?),
            b']' => Curve::Cubic(parser.point()?, parser.point()?),
            _ => {
                return Err(format!(
                    "unsupported XFL edge command {:?}",
                    char::from(command)
                ));
            }
        };
        let end = parser.point()?;
        result.push(Segment { start, end, curve });
        position = Some(end);
    }
    Ok(result)
}

struct Edges<'a>(&'a [u8], usize);
impl Edges<'_> {
    fn spaces(&mut self) {
        while self
            .0
            .get(self.1)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b',')
        {
            self.1 += 1;
        }
    }
    fn next(&mut self) -> Option<u8> {
        self.spaces();
        let byte = self.0.get(self.1).copied()?;
        self.1 += 1;
        Some(byte)
    }
    fn point(&mut self) -> Result<Point, String> {
        Ok(Point::new(
            self.coordinate()? / 20.0,
            self.coordinate()? / 20.0,
        ))
    }
    fn coordinate(&mut self) -> Result<f64, String> {
        self.spaces();
        let start = self.1;
        let hex = self.0.get(start) == Some(&b'#');
        if hex
            || self
                .0
                .get(start)
                .is_some_and(|byte| matches!(byte, b'-' | b'+'))
        {
            self.1 += 1;
        }
        while self.0.get(self.1).is_some_and(|byte| {
            *byte == b'.'
                || if hex {
                    byte.is_ascii_hexdigit()
                } else {
                    byte.is_ascii_digit()
                }
        }) {
            self.1 += 1;
        }
        let raw = std::str::from_utf8(&self.0[start..self.1])
            .map_err(|_| "invalid XFL edge coordinate")?;
        let parsed = if let Some(raw) = raw.strip_prefix('#') {
            let (whole, decimal) = raw.split_once('.').unwrap_or((raw, ""));
            if whole.is_empty() || whole.len() > 8 || decimal.len() > 2 {
                return Err("unsupported hexadecimal XFL edge coordinate".into());
            }
            let bits = u32::from_str_radix(whole, 16)
                .map_err(|_| "invalid hexadecimal XFL edge coordinate")?;
            let integer = if whole.len() == 6 && bits & 0x80_0000 != 0 {
                (bits | 0xff00_0000) as i32
            } else {
                bits as i32
            };
            let fraction = if decimal.is_empty() {
                0.0
            } else {
                f64::from(u8::from_str_radix(decimal, 16).map_err(|_| "invalid XFL edge fraction")?)
                    / 16_f64.powi(decimal.len() as i32)
            };
            f64::from(integer) + fraction
        } else {
            raw.parse::<f64>()
                .map_err(|_| "missing numerical XFL edge coordinate")?
        };
        if parsed.abs() > 20e6 || !parsed.is_finite() {
            return Err("XFL edge coordinate exceeds the stage range".into());
        }
        Ok(parsed)
    }
}
