type Matrix = [[f64; 3]; 3];
type Color = [f64; 3];

const XYZ_TO_SRGB: Matrix = [
    [3.240_454_2, -1.537_138_5, -0.498_531_4],
    [-0.969_266, 1.876_010_8, 0.041_556],
    [0.055_643_4, -0.204_025_9, 1.057_225_2],
];
const D65: Color = [0.950_47, 1.0, 1.088_83];
const BRADFORD: Matrix = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

pub(super) fn camera_to_srgb(matrix: [f64; 9], neutral: Color) -> Result<Matrix, String> {
    if matrix
        .iter()
        .any(|value| !value.is_finite() || value.abs() > 32.0)
        || neutral
            .iter()
            .any(|value| !value.is_finite() || !(1e-6..=16.0).contains(value))
    {
        return Err("Unsupported DNG camera matrix or as-shot neutral".into());
    }
    let camera = inverse([
        [matrix[0], matrix[1], matrix[2]],
        [matrix[3], matrix[4], matrix[5]],
        [matrix[6], matrix[7], matrix[8]],
    ])?;
    let white = apply(camera, neutral);
    if white
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return Err("Invalid DNG as-shot white point".into());
    }
    let source = apply(BRADFORD, white.map(|value| value / white[1]));
    let destination = apply(BRADFORD, D65);
    let gains = std::array::from_fn::<_, 3, _>(|i| destination[i] / source[i]);
    if gains
        .iter()
        .any(|gain| !gain.is_finite() || !(0.05..=20.0).contains(gain))
    {
        return Err("Unsupported DNG as-shot white adaptation".into());
    }
    let diagonal = [
        [gains[0], 0.0, 0.0],
        [0.0, gains[1], 0.0],
        [0.0, 0.0, gains[2]],
    ];
    Ok(multiply(
        XYZ_TO_SRGB,
        multiply(
            inverse(BRADFORD)?,
            multiply(diagonal, multiply(BRADFORD, camera)),
        ),
    ))
}

pub(super) fn apply(matrix: Matrix, vector: Color) -> Color {
    matrix.map(|row| row[0] * vector[0] + row[1] * vector[1] + row[2] * vector[2])
}

fn multiply(a: Matrix, b: Matrix) -> Matrix {
    a.map(|row| std::array::from_fn(|i| row[0] * b[0][i] + row[1] * b[1][i] + row[2] * b[2][i]))
}

fn inverse(matrix: Matrix) -> Result<Matrix, String> {
    let [[a, b, c], [d, e, f], [g, h, i]] = matrix;
    let adjugate = [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ];
    let determinant = a * adjugate[0][0] + b * adjugate[1][0] + c * adjugate[2][0];
    if !determinant.is_finite() || determinant.abs() < 1e-8 {
        return Err("Singular or ill-conditioned DNG color matrix".into());
    }
    let result = adjugate.map(|row| row.map(|value| value / determinant));
    if result
        .iter()
        .flatten()
        .any(|value| !value.is_finite() || value.abs() > 4096.0)
    {
        return Err("Singular or ill-conditioned DNG color matrix".into());
    }
    Ok(result)
}

pub(super) fn controls(exposure: f64, temperature: u32, tint: f64) -> Result<Color, String> {
    if !(-5.0..=5.0).contains(&exposure)
        || !(2000..=50000).contains(&temperature)
        || !(-150.0..=150.0).contains(&tint)
    {
        return Err(
            "Expected exposure -5..5 EV, temperature 2000..50000 K and tint -150..150".into(),
        );
    }
    let exposure = exposure.exp2();
    if temperature == 6500 && tint == 0.0 {
        return Ok([exposure; 3]);
    }
    let reference = daylight_rgb(6500.0);
    let illuminant = illuminant_rgb(f64::from(temperature));
    let mut gains = std::array::from_fn::<_, 3, _>(|i| reference[i] / illuminant[i]);
    gains[1] *= (-0.005 * tint).exp();
    let minimum = gains[0].min(gains[1]).min(gains[2]);
    Ok(gains.map(|gain| (gain / minimum).min(16.0) * exposure))
}

fn daylight_rgb(temperature: f64) -> Color {
    let reciprocal = 1000.0 / temperature;
    let x = if temperature <= 7000.0 {
        ((-4.607 * reciprocal + 2.9678) * reciprocal + 0.09911) * reciprocal + 0.244063
    } else {
        ((-2.0064 * reciprocal + 1.9018) * reciprocal + 0.24748) * reciprocal + 0.23704
    };
    let y = -3.0 * x * x + 2.87 * x - 0.275;
    apply(XYZ_TO_SRGB, [x / y, 1.0, (1.0 - x - y) / y])
}

fn illuminant_rgb(temperature: f64) -> Color {
    let (edge, inside): (f64, f64) = if temperature < 4000.0 {
        (4000.0, 4100.0)
    } else if temperature > 25_000.0 {
        (25_000.0, 24_900.0)
    } else {
        return daylight_rgb(temperature);
    };
    // Extend the nearest daylight balance in reciprocal temperature.
    // Interpolating log RGB components also continues each log RGB ratio.
    let position = (temperature.recip() - edge.recip()) / (inside.recip() - edge.recip());
    let edge = daylight_rgb(edge).map(f64::ln);
    let inside = daylight_rgb(inside).map(f64::ln);
    std::array::from_fn(|i| (edge[i] + position * (inside[i] - edge[i])).exp())
}

pub(super) fn srgb_encode(value: f64) -> u8 {
    (srgb_unit(value) * 255.0).round() as u8
}

pub(super) fn srgb_unit(value: f64) -> f64 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn srgb_decode(value: u8) -> f64 {
    let value = f64::from(value) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}
