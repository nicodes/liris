use super::{Keyframe, Motion};

pub(super) fn geometric(a: f64, b: f64, t: f64) -> f64 {
    let (start, end) = (a.abs(), b.abs());
    let ratio = end / start;
    let magnitude = if ratio.is_normal() {
        start * ratio.powf(t)
    } else {
        (start.ln() * (1.0 - t) + end.ln() * t).exp()
    };
    magnitude.clamp(start.min(end), start.max(end)).copysign(a)
}

pub(super) fn compensate(motion: &mut Motion, keys: &[Keyframe]) {
    let mut xs = keys.iter().filter_map(|key| key.scale_x);
    let mut ys = keys.iter().filter_map(|key| key.scale_y);
    let x = xs.next();
    let y = ys.next();
    match (xs.next(), ys.next()) {
        (Some(_), None) => {
            motion.scale_y = reciprocal_scale(y.unwrap_or(1.0), x.unwrap(), motion.scale_x);
        }
        (None, Some(_)) => {
            motion.scale_x = reciprocal_scale(x.unwrap_or(1.0), y.unwrap(), motion.scale_y);
        }
        _ => {}
    }
}

fn reciprocal_scale(baseline: f64, initial: f64, driver: f64) -> f64 {
    if driver == 0.0 || baseline == 0.0 {
        return baseline;
    }
    let ratio = initial / driver;
    let direct = baseline * ratio;
    if initial == 0.0 || (ratio.is_normal() && direct != 0.0 && direct.is_finite()) {
        return direct;
    }
    // A quotient or intermediate product can overflow or underflow even
    // when the final compensating value is representable.
    let exponent = baseline.abs().ln() + initial.abs().ln() - driver.abs().ln();
    let magnitude = exponent.exp().min(f64::MAX);
    let negative =
        baseline.is_sign_negative() ^ initial.is_sign_negative() ^ driver.is_sign_negative();
    if negative { -magnitude } else { magnitude }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::Document;

    fn scene() -> Document {
        let mut doc = Document::new(48, 40).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":11}),
            json!({"op":"create","id":"mark","kind":"rectangle","x":9,"y":7,"width":6,"height":4,"fill":"#27a070"}),
            json!({"op":"select","id":"mark"}),
        ]).unwrap();
        doc
    }

    fn scales(document: &Document, frame: u32) -> [f64; 2] {
        let pose = document.sample_frame(frame).unwrap();
        let motion = &pose["layers"][0]["motion"];
        [
            motion["scale_x"].as_f64().unwrap(),
            motion["scale_y"].as_f64().unwrap(),
        ]
    }

    #[test]
    fn one_scale_track_preserves_signed_area_without_new_keys() {
        let mut doc = scene();
        assert_eq!(doc.inspect()["layers"][0]["keep_area"], false);
        assert!(
            serde_json::to_value(&doc).unwrap()["layers"][0]
                .get("keep_area")
                .is_none()
        );
        doc.edit(&[
            json!({"op":"set_key","id":"mark","frame":2,"scale_x":1}),
            json!({"op":"set_key","id":"mark","frame":6,"scale_x":4}),
            json!({"op":"set_key","id":"mark","frame":4,"scale_y":-2}),
        ])
        .unwrap();
        assert_eq!(scales(&doc, 4), [2.5, -2.0]);
        let keys = doc.inspect()["layers"][0]["keyframes"].clone();
        doc.edit(&[json!({"op":"set_keep_area","id":"@selection","enabled":true})])
            .unwrap();
        assert_eq!(scales(&doc, 0), [1.0, -2.0]);
        assert_eq!(scales(&doc, 4), [2.0, -1.0]);
        assert_eq!(scales(&doc, 10), [4.0, -0.5]);
        assert_eq!(doc.inspect()["layers"][0]["keyframes"], keys);
        let mut reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect()["layers"][0]["keep_area"], true);
        assert_eq!(scales(&reopened, 4), scales(&doc, 4));
        reopened
            .edit(&[json!({"op":"set_key","id":"mark","frame":8,"scale_y":-2})])
            .unwrap();
        assert_eq!(scales(&reopened, 4), [2.0, -2.0]);
        reopened
            .edit(&[json!({"op":"set_keep_area","id":"mark","enabled":false})])
            .unwrap();
        assert_eq!(scales(&reopened, 4), [2.5, -2.0]);
        assert!(
            serde_json::to_value(&reopened).unwrap()["layers"][0]
                .get("keep_area")
                .is_none()
        );
    }

    #[test]
    fn signed_and_zero_crossing_scales_preserve_exact_linear_collapse() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_keep_area","id":"mark","enabled":true}),
            json!({"op":"set_key","id":"mark","frame":1,"scale_y":1}),
            json!({"op":"set_key","id":"mark","frame":7,"scale_y":-2}),
        ])
        .unwrap();
        assert_eq!(scales(&doc, 3), [1.0, 0.0]);
        assert_eq!(doc.sample_frame(3).unwrap()["layers"][0]["visible"], false);
        assert_eq!(scales(&doc, 7), [-0.5, -2.0]);
        doc.edit(&[json!({"op":"set_key","id":"mark","frame":1,"scale_y":0})])
            .unwrap();
        assert_eq!(scales(&doc, 1), [1.0, 0.0]);
        assert_eq!(scales(&doc, 7), [0.0, -2.0]);
        doc.edit(&[
            json!({"op":"set_key","id":"mark","frame":1,"scale_y":-8}),
            json!({"op":"set_key","id":"mark","frame":7,"scale_y":-2}),
        ])
        .unwrap();
        assert_eq!(scales(&doc, 4), [2.0, -4.0]);
    }

    #[test]
    fn independent_scale_tracks_use_easing_and_hold_and_validate_batches() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_keep_area","id":"mark","enabled":true}),
            json!({"op":"set_key","id":"mark","frame":0,"scale_x":1,"scale_y":-1,"easing":{"scale_x":[0.3333333333333333,0,0.6666666666666666,0.3333333333333333],"scale_y":"hold"}}),
            json!({"op":"set_key","id":"mark","frame":8,"scale_x":16,"scale_y":-9}),
        ]).unwrap();
        assert!((scales(&doc, 4)[0] - 2.0).abs() < 1e-12);
        assert_eq!(scales(&doc, 4)[1], -1.0);
        assert_eq!(scales(&doc, 8), [16.0, -9.0]);
        let first = doc.inspect();
        let invalid = json!({"op":"set_keep_area","id":"mark","enabled":null});
        assert!(
            doc.edit(&[
                json!({"op":"set_keep_area","id":"mark","enabled":false}),
                invalid
            ])
            .is_err()
        );
        assert_eq!(doc.inspect(), first);
        doc.edit(&[json!({"op":"set","id":"mark","locked":true})])
            .unwrap();
        assert!(
            doc.edit(&[json!({"op":"set_keep_area","id":"@selection","enabled":false})])
                .is_err()
        );
    }

    #[test]
    fn paired_scale_arithmetic_remains_finite_across_float_limits() {
        let smallest = f64::from_bits(1);
        assert!((geometric(smallest, f64::MAX, 0.5) - 2.980_232_238_769_531e-8).abs() < 1e-19);
        assert_eq!(geometric(-4.0, -16.0, 0.5), -8.0);
        assert_eq!(reciprocal_scale(-1.0, f64::MAX, smallest), -f64::MAX);
        assert_eq!(reciprocal_scale(0.0, f64::MAX, smallest), 0.0);
        assert!((reciprocal_scale(1e-300, 1e300, 1e-300) / 1e300 - 1.0).abs() < 1e-12);
        assert!((reciprocal_scale(1e300, 1e-300, 1e300) / 1e-300 - 1.0).abs() < 1e-12);
    }

    #[test]
    fn keep_area_motion_reaches_apng_and_editable_lottie() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_keep_area","id":"mark","enabled":true}),
            json!({"op":"set_timeline","fps":12,"frames":5}),
            json!({"op":"set_key","id":"mark","frame":0,"scale_x":1}),
            json!({"op":"set_key","id":"mark","frame":4,"scale_x":4}),
        ])
        .unwrap();
        let bytes = doc.render_apng(Default::default(), 0).unwrap();
        let mut png = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; png.output_buffer_size().unwrap()];
        for frame in 0..5 {
            png.next_frame(&mut pixels).unwrap();
            let bytes = doc
                .at_frame(frame)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap();
            let mut expected = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut expected_pixels = vec![0; expected.output_buffer_size().unwrap()];
            expected.next_frame(&mut expected_pixels).unwrap();
            assert_eq!(pixels, expected_pixels);
        }
        let bytes = doc
            .render_lottie(Default::default(), crate::LottieMode::Vector)
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let midpoint = value["layers"][0]["ks"]["s"]["k"]
            .as_array()
            .unwrap()
            .iter()
            .find(|key| key["t"] == 2)
            .unwrap();
        assert_eq!(midpoint["s"], json!([200.0, 50.0, 100.0]));
    }
}
