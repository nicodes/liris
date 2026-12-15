use svgtypes::{TransformListParser, TransformListToken as Token};

use super::{Layer, Matrix, Shape};

#[derive(Clone, Copy)]
pub(super) struct Transform {
    pub(super) matrix: Matrix,
    // Preserve an explicit matrix, including one that happens to reduce to
    // translation or scale, so native SVG exports restore editable matrices.
    preserve: bool,
}

impl Transform {
    pub(super) const IDENTITY: Self = Self {
        matrix: Matrix::IDENTITY,
        preserve: false,
    };

    pub(super) fn new(values: [f64; 6], preserve: bool) -> Result<Self, String> {
        let matrix = Matrix(values);
        matrix.validate()?;
        Ok(Self { matrix, preserve })
    }

    pub(super) fn compose(self, inner: Self) -> Result<Self, String> {
        Ok(Self {
            matrix: self.matrix.compose(inner.matrix)?,
            preserve: self.preserve || inner.preserve,
        })
    }

    pub(super) fn preserve_matrix(&mut self) {
        self.preserve = true;
    }

    pub(super) fn apply_to_layer(self, layer: &mut Layer) -> Result<(), String> {
        let [sx, b, c, sy, x, y] = self.matrix.0;
        let is_path = matches!(layer.kind, Shape::Path);
        if self.matrix == Matrix::IDENTITY {
            return Ok(());
        }
        // A path keeps its original view size, so baking its local scale into
        // width and height preserves the transform used for a uniform stroke.
        if !self.preserve
            && b == 0.0
            && c == 0.0
            && sx > 0.0
            && sy > 0.0
            && (is_path || layer.stroke_style.scaling != super::StrokeScaling::Uniform)
            && (is_path
                || layer.stroke == "none"
                || layer.stroke_style.scaling == super::StrokeScaling::Fixed
                || sx == sy)
        {
            layer.x = x + sx * layer.x;
            layer.y = y + sy * layer.y;
            layer.width *= sx;
            layer.height *= sy;
            if !is_path
                && layer.stroke != "none"
                && layer.stroke_style.scaling == super::StrokeScaling::Transform
            {
                layer.stroke_width *= sx;
                layer.stroke_style.scale(sx)?;
            }
        } else {
            layer.transform = Some(self.matrix);
        }
        layer.validate()
    }
}

pub(super) fn parse_transform(input: &str) -> Result<Transform, String> {
    // The token parser tolerates a trailing comma. It is only a list
    // separator, so require another numeric value or function after it.
    let mut after_comma = false;
    for byte in input.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        if after_comma && matches!(byte, b',' | b')') {
            return Err("invalid comma in SVG transform".into());
        }
        after_comma = byte == b',';
    }
    if after_comma {
        return Err("trailing comma in SVG transform".into());
    }
    let mut transform = Transform::IDENTITY;
    for token in TransformListParser::from(input) {
        let token = token.map_err(|error| format!("invalid SVG transform: {error}"))?;
        let local = match token {
            Token::Translate { tx, ty } => Transform::new([1.0, 0.0, 0.0, 1.0, tx, ty], false)?,
            Token::Scale { sx, sy } => Transform::new([sx, 0.0, 0.0, sy, 0.0, 0.0], false)?,
            Token::Matrix { a, b, c, d, e, f } => Transform::new([a, b, c, d, e, f], true)?,
            Token::Rotate { angle } => {
                let (sin, cos) = match angle.rem_euclid(360.0) {
                    0.0 => (0.0, 1.0),
                    90.0 => (1.0, 0.0),
                    180.0 => (0.0, -1.0),
                    270.0 => (-1.0, 0.0),
                    angle => angle.to_radians().sin_cos(),
                };
                Transform::new([cos, sin, -sin, cos, 0.0, 0.0], true)?
            }
            Token::SkewX { angle } => {
                Transform::new([1.0, 0.0, skew(angle)?, 1.0, 0.0, 0.0], true)?
            }
            Token::SkewY { angle } => {
                Transform::new([1.0, skew(angle)?, 0.0, 1.0, 0.0, 0.0], true)?
            }
        };
        transform = transform.compose(local)?;
    }
    Ok(transform)
}

fn skew(angle: f64) -> Result<f64, String> {
    let angle = angle % 180.0;
    if angle.abs() == 90.0 {
        return Err("SVG skew at a right angle is undefined".into());
    }
    Ok(angle.to_radians().tan())
}

// Native paths write their optional outer affine matrix before the local
// translation and scale used by the editable path viewport.
pub(super) fn split_path_transform(input: &str) -> Result<(Transform, Transform), String> {
    let full = parse_transform(input)?;
    if input.trim_start().starts_with("matrix") {
        let mut tokens = TransformListParser::from(input);
        if let Some(Ok(Token::Matrix { a, b, c, d, e, f })) = tokens.next()
            && let Some(Ok(Token::Translate { tx, ty })) = tokens.next()
            && let Some(Ok(Token::Scale { sx, sy })) = tokens.next()
            && tokens.next().is_none()
            && sx > 0.0
            && sy > 0.0
        {
            return Ok((
                Transform::new([a, b, c, d, e, f], true)?,
                Transform::new([sx, 0.0, 0.0, sy, tx, ty], false)?,
            ));
        }
    }
    Ok((full, Transform::IDENTITY))
}
