use std::fmt::Write;

use kurbo::Affine;

use super::{Dict, File, Matrix, Value, checked_transform, get, resources, unit};

#[derive(Clone)]
pub(super) struct Gradient {
    transform: Affine,
    coords: Geometry,
    stops: Vec<(f64, [f64; 3])>,
}

#[derive(Clone)]
enum Geometry {
    Axial([f64; 4]),
    Radial([f64; 6]),
}

impl Gradient {
    pub(super) fn read(
        file: &File,
        resources: &Dict,
        name: &[u8],
        parent: Affine,
    ) -> Result<Self, String> {
        let pattern = file
            .resolve(resources::get_resource(file, resources, b"Pattern", name)?)?
            .dict()
            .ok_or("invalid PDF shading pattern")?;
        if get(pattern, b"PatternType").and_then(Value::integer) != Some(2)
            || get(pattern, b"ExtGState").is_some()
        {
            return Err(
                "editable PDF gradient requires a shading pattern without graphics-state overrides"
                    .into(),
            );
        }
        let matrix = if get(pattern, b"Matrix").is_some() {
            Affine::new(resources::array(
                file,
                get(pattern, b"Matrix"),
                "shading pattern matrix",
            )?)
        } else {
            Affine::IDENTITY
        };
        let transform = checked_transform(parent * matrix)?;
        let shading = file
            .resolve(get(pattern, b"Shading").ok_or("missing PDF shading")?)?
            .dict()
            .ok_or("invalid PDF shading")?;
        if get(shading, b"ColorSpace").and_then(Value::name) != Some(b"DeviceRGB")
            || get(shading, b"BBox").is_some()
            || get(shading, b"Background").is_some()
            || get(shading, b"Domain").is_some()
                && resources::array::<2>(file, get(shading, b"Domain"), "shading domain")?
                    != [0.0, 1.0]
            || !matches!(
                get(shading, b"Extend").and_then(Value::array),
                Some([Value::Bool(true), Value::Bool(true)])
            )
        {
            return Err("editable PDF shading requires extended DeviceRGB gradients over the full unit interval".into());
        }
        let coords = match get(shading, b"ShadingType").and_then(Value::integer) {
            Some(2) => Geometry::Axial(resources::array(
                file,
                get(shading, b"Coords"),
                "axial shading coordinates",
            )?),
            Some(3) => {
                let coords: [f64; 6] =
                    resources::array(file, get(shading, b"Coords"), "radial shading coordinates")?;
                let [fx, fy, inner, cx, cy, outer] = coords;
                if inner != 0.0 || outer <= 0.0 || (fx - cx).hypot(fy - cy) >= outer {
                    return Err("editable PDF radial gradients require a zero-radius focus inside the outer circle".into());
                }
                Geometry::Radial(coords)
            }
            _ => return Err("editable PDF shading supports axial and radial gradients".into()),
        };
        let stops = colors(
            file,
            get(shading, b"Function").ok_or("missing PDF shading function")?,
        )?;
        Ok(Self {
            transform,
            coords,
            stops,
        })
    }

    pub(super) fn write_svg(
        &self,
        out: &mut String,
        id: usize,
        paint: Affine,
    ) -> Result<(), String> {
        let pattern = checked_transform(paint.inverse() * self.transform)?;
        let tag = match self.coords {
            Geometry::Axial([x1, y1, x2, y2]) => {
                write!(out,"<linearGradient id=\"pdf-ramp-{id}\" x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\"").unwrap();
                "linearGradient"
            }
            Geometry::Radial([fx, fy, _, cx, cy, r]) => {
                write!(out,"<radialGradient id=\"pdf-ramp-{id}\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" fx=\"{fx}\" fy=\"{fy}\"").unwrap();
                "radialGradient"
            }
        };
        out.push_str(" gradientUnits=\"userSpaceOnUse\" gradientTransform=\"");
        Matrix(pattern.as_coeffs()).write_svg(out);
        out.push_str("\">");
        for (offset, channels) in &self.stops {
            let [r, g, b] = channels.map(|value| (value * 255.0).round() as u8);
            write!(
                out,
                "<stop offset=\"{offset}\" stop-color=\"#{r:02x}{g:02x}{b:02x}\"/>"
            )
            .unwrap();
        }
        write!(out, "</{tag}>").unwrap();
        Ok(())
    }
}

fn colors(file: &File, value: &Value) -> Result<Vec<(f64, [f64; 3])>, String> {
    let function = file
        .resolve(value)?
        .dict()
        .ok_or("invalid gradient function")?;
    if get(function, b"FunctionType").and_then(Value::integer) == Some(2) {
        let [left, right] = linear(file, function)?;
        return Ok(vec![(0.0, left), (1.0, right)]);
    }
    if get(function, b"FunctionType").and_then(Value::integer) != Some(3) {
        return Err(
            "editable PDF gradient requires an exponential or stitching shading function".into(),
        );
    }
    domain(file, function)?;
    let values = |key| -> Result<&[Value], String> {
        file.resolve(get(function, key).ok_or("incomplete PDF stitching function")?)?
            .array()
            .ok_or("invalid PDF stitching function".into())
    };
    let components = values(b"Functions")?;
    let splits = values(b"Bounds")?;
    let encoding = values(b"Encode")?;
    if components.len() < 2
        || components.len() > 63
        || splits.len() + 1 != components.len()
        || encoding.len() != 2 * components.len()
    {
        return Err("invalid PDF gradient segment count".into());
    }
    let mut offsets = vec![0.0];
    for value in splits {
        let offset = unit(super::number(
            Some(file.resolve(value)?),
            "gradient boundary",
        )?)?;
        if offset <= *offsets.last().expect("initial offset") || offset >= 1.0 {
            return Err(
                "PDF gradient segment boundaries must rise within the unit interval".into(),
            );
        }
        offsets.push(offset);
    }
    offsets.push(1.0);
    let mut stops = Vec::new();
    for (index, component) in components.iter().enumerate() {
        let row = file
            .resolve(component)?
            .dict()
            .ok_or("invalid PDF gradient segment")?;
        let mut colors = linear(file, row)?;
        let reverse = match [
            encoding[2 * index].number(),
            encoding[2 * index + 1].number(),
        ] {
            [Some(0.0), Some(1.0)] => false,
            [Some(1.0), Some(0.0)] => true,
            _ => {
                return Err(
                    "editable PDF gradient segments must span the full unit interval".into(),
                );
            }
        };
        if reverse {
            colors.swap(0, 1);
        }
        if stops.last() != Some(&(offsets[index], colors[0])) {
            stops.push((offsets[index], colors[0]));
        }
        stops.push((offsets[index + 1], colors[1]));
    }
    if stops.len() > crate::MAX_GRADIENT_STOPS {
        return Err("PDF gradient exceeds the native stop limit".into());
    }
    Ok(stops)
}

fn domain(file: &File, row: &Dict) -> Result<(), String> {
    if resources::array::<2>(file, get(row, b"Domain"), "gradient function domain")? != [0.0, 1.0] {
        return Err("editable PDF gradient function requires a unit domain".into());
    }
    if get(row, b"Range").is_some()
        && resources::array::<6>(file, get(row, b"Range"), "gradient function range")?
            != [0.0, 1.0, 0.0, 1.0, 0.0, 1.0]
    {
        return Err("editable PDF gradient function requires unclipped RGB channels".into());
    }
    Ok(())
}

fn linear(file: &File, row: &Dict) -> Result<[[f64; 3]; 2], String> {
    domain(file, row)?;
    if get(row, b"FunctionType").and_then(Value::integer) != Some(2)
        || get(row, b"N").and_then(Value::number) != Some(1.0)
    {
        return Err("editable PDF gradient segments require linear RGB interpolation".into());
    }
    let colors = [
        resources::array::<3>(file, get(row, b"C0"), "initial gradient color")?,
        resources::array::<3>(file, get(row, b"C1"), "final gradient color")?,
    ];
    for value in colors.into_iter().flatten() {
        unit(value)?;
    }
    Ok(colors)
}
