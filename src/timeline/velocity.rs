use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Document, KeyProperty, MAX_PROGRESS_POINTS, PROGRESS_LIMITS, ProgressCurve, Shape,
    TimelineClock, TimingCurve, interpolate_position, position_fits,
};

pub const MAX_POSITION_SPEED: f64 = 1_000_000.0;
pub const MIN_VELOCITY_INFLUENCE: f64 = 0.1;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Axis {
    X,
    Y,
}

impl Axis {
    fn property(self) -> KeyProperty {
        match self {
            Self::X => KeyProperty::X,
            Self::Y => KeyProperty::Y,
        }
    }
}

/// A signed velocity at either end of an adjacent position-key segment.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct EndVelocity {
    speed: f64,
    influence: f64,
}

impl EndVelocity {
    fn validate(self) -> Result<(), String> {
        if !(-MAX_POSITION_SPEED..=MAX_POSITION_SPEED).contains(&self.speed) {
            return Err(format!(
                "Position speed must be finite and at most {MAX_POSITION_SPEED} px/s in magnitude."
            ));
        }
        if !(MIN_VELOCITY_INFLUENCE..=100.0).contains(&self.influence) {
            return Err(format!(
                "Velocity influence must be between {MIN_VELOCITY_INFLUENCE} and 100 percent."
            ));
        }
        Ok(())
    }
}

/// An easing query for one axis on a top-level timeline layer.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PositionVelocity {
    id: String,
    property: Axis,
    from: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<u32>,
    outgoing: EndVelocity,
    incoming: EndVelocity,
}

/// Read-only result with the change required to save the previewed curve.
#[derive(Clone, Debug, Serialize)]
pub struct PositionVelocityPlan {
    id: String,
    property: Axis,
    from: u32,
    to: u32,
    clock: TimelineClock,
    duration_seconds: f64,
    positions: [f64; 2],
    outgoing: EndVelocity,
    incoming: EndVelocity,
    previous_curve: TimingCurve,
    curve: TimingCurve,
    samples: Vec<PositionSample>,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct PositionSample {
    frame: u32,
    previous: f64,
    proposed: f64,
}

impl PositionVelocityPlan {
    /// Supplies a native batch operation for the revision used to compute this plan.
    pub fn change(&self) -> Value {
        json!({
            "op":"set_key","id":self.id,"frame":self.from,
            "easing":{(self.property.property().name()):self.curve},
        })
    }
}

type Point = [f64; 2];
type Segment = [Point; 4];

fn split([a, b, c, d]: Segment) -> [Segment; 2] {
    fn midpoint([x0, y0]: Point, [x1, y1]: Point) -> Point {
        [x0.midpoint(x1), y0.midpoint(y1)]
    }
    let (ab, bc, cd) = (midpoint(a, b), midpoint(b, c), midpoint(c, d));
    let (abc, bcd) = (midpoint(ab, bc), midpoint(bc, cd));
    let abcd = midpoint(abc, bcd);
    [[a, ab, abc, abcd], [abcd, bcd, cd, d]]
}

fn build_curve([a, b, c, d]: Segment) -> Result<TimingCurve, String> {
    // An ordinary unit cubic permits crossed handles while remaining monotone in time.
    if [b[1], c[1]]
        .into_iter()
        .all(|value| (0.0..=1.0).contains(&value))
    {
        return Ok(TimingCurve::Cubic([b[0], b[1], c[0], c[1]]));
    }
    if ![b[1], c[1]].into_iter().all(f64::is_finite) {
        return Err("Velocity produces nonfinite easing controls.".into());
    }
    let mut segments = vec![[a, b, c, d]];
    let mut i = 0;
    while i < segments.len() {
        let [a, b, c, d] = segments[i];
        if a[0] < d[0]
            && a[0] <= b[0]
            && b[0] <= c[0]
            && c[0] <= d[0]
            && [a, b, c, d]
                .into_iter()
                .all(|point| PROGRESS_LIMITS.contains(&point[1]))
        {
            i += 1;
            continue;
        }
        // A subdivision retains the exact underlying cubic. Reject if a knot itself
        // leaves the supported range or the bounded representation cannot describe it.
        if !PROGRESS_LIMITS.contains(&a[1])
            || !PROGRESS_LIMITS.contains(&d[1])
            || segments.len() > MAX_PROGRESS_POINTS
        {
            return Err("This velocity exceeds the bounded position curve. Reduce speed or influence and preview again.".into());
        }
        segments.splice(i..=i, split([a, b, c, d]));
    }
    let points = segments.iter().skip(1).map(|segment| segment[0]).collect();
    let handles = segments
        .iter()
        .map(|segment| [segment[1], segment[2]])
        .collect();
    let curve = ProgressCurve {
        points,
        handles: Some(handles),
    };
    curve.validate()?;
    Ok(TimingCurve::Points(curve))
}

impl Document {
    /// Previews a position-key velocity edit using the saved composition clock.
    pub fn preview_position_velocity(
        &self,
        request: &PositionVelocity,
    ) -> Result<PositionVelocityPlan, String> {
        request.outgoing.validate()?;
        request.incoming.validate()?;
        let timeline = self.require_timeline()?;
        timeline.require_frame(request.from)?;
        if let Some(to) = request.to {
            timeline.require_frame(to)?;
            if to <= request.from {
                return Err("The destination frame must be later than the start frame.".into());
            }
        }
        let id = self.resolve_selection(&request.id)?;
        self.require_root_layer(id, "edit position velocity on")?;
        let layer = &self.layers[self.unlocked_index(id)?];
        if layer.guide || layer.instance.is_some() || layer.adjustment.is_some() {
            return Err("Position velocity requires a top-level picture layer.".into());
        }
        if self.motion_controlled_layer(id)
            || self.has_motion_depth(id)
            || self.expressions.contains_key(id)
        {
            return Err("Position velocity is unavailable on a controller child or a layer with depth or expressions.".into());
        }
        let property = request.property.property();
        let index = layer
            .keyframes
            .binary_search_by_key(&request.from, |key| key.frame)
            .map_err(|_| "The start frame has no key on that position axis.")?;
        let from_key = &layer.keyframes[index];
        let start = property
            .get(from_key)
            .ok_or("The start frame has no key on that position axis.")?;
        let (to, end) = layer.keyframes[index + 1..]
            .iter()
            .find_map(|key| property.get(key).map(|value| (key.frame, value)))
            .ok_or("The selected axis has no following key.")?;
        if request.to.is_some_and(|requested| requested != to) {
            return Err(format!(
                "The next key on this axis is at frame {to}. Review the adjacent key pair."
            ));
        }
        if layer.keyframes.iter().any(|key| {
            key.motion_path
                .as_ref()
                .is_some_and(|path| key.frame <= to && request.from <= key.frame + path.duration())
        }) {
            return Err(
                "A motion path overlaps this position segment; edit its path easing instead."
                    .into(),
            );
        }
        let displacement = end - start;
        if displacement == 0.0 || !displacement.is_finite() {
            return Err(
                "Position velocity needs distinct endpoints with a finite displacement.".into(),
            );
        }
        let clock = self.timeline_clock().expect("timeline is present");
        let duration = to - request.from;
        let seconds =
            f64::from(duration) * f64::from(clock.denominator) / f64::from(clock.numerator);
        let outgoing = request.outgoing.influence / 100.0;
        let incoming = request.incoming.influence / 100.0;
        let curve = build_curve([
            [0.0, 0.0],
            [
                outgoing,
                request.outgoing.speed * outgoing * seconds / displacement,
            ],
            [
                1.0 - incoming,
                1.0 - request.incoming.speed * incoming * seconds / displacement,
            ],
            [1.0, 1.0],
        ])?;
        let raster = matches!(layer.kind, Shape::Raster);
        let extent = match request.property {
            Axis::X => layer.width,
            Axis::Y => layer.height,
        };
        if let TimingCurve::Points(curve) = &curve {
            for progress in curve.progress_values() {
                if !position_fits(interpolate_position(start, end, progress), extent, raster) {
                    return Err("The proposed velocity exceeds the layer coordinate range.".into());
                }
            }
        }
        let previous_curve = property
            .easing(from_key)
            .cloned()
            .unwrap_or(TimingCurve::Preset(super::EasingPreset::Linear));
        let mut samples = Vec::new();
        for quarter in 0..=4 {
            let frame = request.from + (duration * quarter) / 4;
            if samples
                .last()
                .is_some_and(|sample: &PositionSample| sample.frame == frame)
            {
                continue;
            }
            let progress = f64::from(frame - request.from) / f64::from(duration);
            let proposed = if frame == request.from || frame == to {
                if frame == to { end } else { start }
            } else {
                interpolate_position(start, end, curve.eased(progress).unwrap_or(progress))
            };
            let original = layer.animation_sample(frame);
            let previous = match request.property {
                Axis::X => original.x,
                Axis::Y => original.y,
            };
            samples.push(PositionSample {
                frame,
                previous,
                proposed,
            });
        }
        Ok(PositionVelocityPlan {
            id: id.to_owned(),
            property: request.property,
            from: request.from,
            to,
            clock,
            duration_seconds: seconds,
            positions: [start, end],
            outgoing: request.outgoing,
            incoming: request.incoming,
            previous_curve,
            curve,
            samples,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::new(96, 54).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":16}),
            json!({"op":"create","kind":"rectangle","id":"marker","x":16,"y":20,"width":16,"height":12,"fill":"#e86438"}),
            json!({"op":"set_key","id":"marker","frame":2,"x":16,"y":40,"opacity":0.2,"easing":{"x":"hold","y":"ease-in","opacity":"hold"}}),
            json!({"op":"set_key","id":"marker","frame":6,"opacity":0.8}),
            json!({"op":"set_key","id":"marker","frame":10,"x":52,"y":4}),
        ]).unwrap();
        doc
    }

    fn request(axis: Axis, outgoing: f64, incoming: f64) -> PositionVelocity {
        PositionVelocity {
            id: "marker".into(),
            property: axis,
            from: 2,
            to: Some(10),
            outgoing: EndVelocity {
                speed: outgoing,
                influence: 61.0,
            },
            incoming: EndVelocity {
                speed: incoming,
                influence: 42.0,
            },
        }
    }

    #[test]
    fn velocity_matches_sampled_overshoot_in_both_directions_and_replaces_only_one_curve() {
        let peer = [
            16.0,
            36.4967812905972,
            58.33755639559195,
            66.24278262293372,
            52.0,
        ];
        let mut doc = fixture();
        let old = doc.inspect();
        let x = doc
            .preview_position_velocity(&request(Axis::X, 115.0, -112.0))
            .unwrap();
        assert_eq!(
            x.previous_curve,
            TimingCurve::Preset(super::super::EasingPreset::Hold)
        );
        assert!(matches!(&x.curve,TimingCurve::Points(curve) if curve.handles.is_some()));
        assert_eq!(doc.inspect(), old);
        doc.edit(&[x.change()]).unwrap();
        let inspected = doc.inspect();
        let keys = &inspected["layers"][0]["keyframes"];
        assert_eq!(keys[0]["easing"]["y"], "ease-in");
        assert_eq!(keys[0]["easing"]["opacity"], "hold");
        for (sample, want) in x.samples.iter().zip(peer) {
            assert!((sample.proposed - want).abs() < 1e-8);
            let estimate = doc.sample_frame(sample.frame).unwrap()["layers"][0]["x"]
                .as_f64()
                .unwrap();
            assert!((estimate - want).abs() < 1e-8);
        }
        let mut reverse = request(Axis::Y, -115.0, 112.0);
        reverse.to = None;
        let y = doc.preview_position_velocity(&reverse).unwrap();
        assert_eq!(y.to, 10);
        doc.edit(&[y.change()]).unwrap();
        for (sample, want) in y.samples.iter().zip(peer) {
            let expected = 56.0 - want;
            assert!((sample.proposed - expected).abs() < 1e-8);
            let estimate = doc.sample_frame(sample.frame).unwrap()["layers"][0]["y"]
                .as_f64()
                .unwrap();
            assert!((estimate - expected).abs() < 1e-8);
        }
    }

    #[test]
    fn velocity_refuses_ambiguous_or_unrepresentable_inputs_and_uses_rational_time() {
        let mut doc = fixture();
        doc.edit(&[json!({"op":"set_timeline","fps":"24000/1001","frames":16})])
            .unwrap();
        let old = doc.inspect();
        let short = doc
            .preview_position_velocity(&request(Axis::X, 0.0, 0.0))
            .unwrap();
        assert_eq!(
            short.clock,
            TimelineClock {
                numerator: 24000,
                denominator: 1001
            }
        );
        assert!((short.duration_seconds - 8.0 * 1001.0 / 24000.0).abs() < 1e-15);
        assert!(matches!(short.curve, TimingCurve::Cubic(_)));
        for invalid in [
            PositionVelocity {
                to: Some(2),
                ..request(Axis::X, 0.0, 0.0)
            },
            PositionVelocity {
                to: Some(6),
                ..request(Axis::X, 0.0, 0.0)
            },
            PositionVelocity {
                from: 6,
                ..request(Axis::X, 0.0, 0.0)
            },
            PositionVelocity {
                outgoing: EndVelocity {
                    speed: 10.0,
                    influence: 0.0,
                },
                ..request(Axis::X, 0.0, 0.0)
            },
            request(Axis::X, f64::NAN, 0.0),
            request(Axis::X, MAX_POSITION_SPEED, MAX_POSITION_SPEED),
        ] {
            assert!(doc.preview_position_velocity(&invalid).is_err());
            assert_eq!(doc.inspect(), old);
        }
        assert!(
            serde_json::from_value::<PositionVelocity>(
                json!({"id":"marker","property":"opacity","from":2,
            "outgoing":{"speed":1,"influence":33},"incoming":{"speed":1,"influence":33}})
            )
            .is_err()
        );
        doc.edit(&[json!({"op":"set_key","id":"marker","frame":10,"x":16})])
            .unwrap();
        assert!(
            doc.preview_position_velocity(&request(Axis::X, 0.0, 0.0))
                .is_err()
        );
    }
}
