//! Typed, frame-local viewport of a native placed raster.

use super::{BAD, NativeResult, Profile, rectangle};
use crate::raster::{
    NativeImageClip, NativeImageGeometry, NativeImagePathPoint, NativeImageViewport,
};

const IMAGE_TRANSFORM: u32 = 0x151;
const IMAGE_BOUNDS: u32 = 0x1633;
const IMAGE_PATH: u32 = 0x162b;
const IMAGE_DIMENSIONS: u32 = 0x1708;
const EPSILON: f64 = 0.000_001;

pub(super) fn inspect(
    profile: Profile,
    graphic: &[u8],
    frame: &[u8],
) -> Option<NativeImageGeometry> {
    match component(profile, graphic, IMAGE_PATH) {
        Ok(None | Some([0, 0, 0, 0])) => geometry(profile, graphic, frame)
            .ok()
            .map(|(viewport, _)| NativeImageGeometry::Verified { viewport }),
        Ok(Some(path)) if profile == Profile::Legacy => {
            let clipping = geometry(profile, graphic, frame).and_then(|(viewport, bounds)| {
                decode_clip(profile, path, bounds)
                    .map(|clip| NativeImageGeometry::VerifiedClipping { viewport, clip })
            });
            Some(clipping.unwrap_or(NativeImageGeometry::UnsupportedClipping))
        }
        _ => Some(NativeImageGeometry::UnsupportedClipping),
    }
}

fn geometry(
    profile: Profile,
    graphic: &[u8],
    frame: &[u8],
) -> NativeResult<(NativeImageViewport, [f64; 4])> {
    let matrix = component(profile, graphic, IMAGE_TRANSFORM)?.ok_or(BAD)?;
    let bounds = component(profile, graphic, IMAGE_BOUNDS)?.ok_or(BAD)?;
    let dimensions = component(profile, graphic, IMAGE_DIMENSIONS)?.ok_or(BAD)?;
    if matrix.len() != 48 || bounds.len() != 32 {
        return Err(BAD);
    }
    let float = |bytes: &[u8], index: usize| profile.float(bytes, index * 8);
    let [a, b, c, d, x, y] = [
        float(matrix, 0)?,
        float(matrix, 1)?,
        float(matrix, 2)?,
        float(matrix, 3)?,
        float(matrix, 4)?,
        float(matrix, 5)?,
    ];
    let [left, top, right, bottom] = [
        float(bounds, 0)?,
        float(bounds, 1)?,
        float(bounds, 2)?,
        float(bounds, 3)?,
    ];
    if a <= EPSILON
        || d <= EPSILON
        || b.abs() > EPSILON
        || c.abs() > EPSILON
        || right <= left
        || bottom <= top
        || b.abs() * (right - left) > EPSILON
        || c.abs() * (bottom - top) > EPSILON
    {
        return Err(BAD);
    }
    component(profile, frame, IMAGE_PATH)?.ok_or(BAD)?;
    let rect = rectangle(profile, frame)?;
    let width = (right - left) * a;
    let height = (bottom - top) * d;
    let x0 = x + left * a;
    let y0 = y + top * d;
    fn fraction(n: f64) -> f64 {
        if n.abs() < EPSILON {
            0.0
        } else if (n - 1.0).abs() < EPSILON {
            1.0
        } else {
            n
        }
    }
    let viewport = NativeImageViewport {
        source: super::raster::dimensions(profile, dimensions)?,
        rect: [
            (rect.x - x0) / width,
            (rect.y - y0) / height,
            (rect.x + rect.w - x0) / width,
            (rect.y + rect.h - y0) / height,
        ]
        .map(fraction),
    };
    viewport
        .valid()
        .then_some((viewport, [left, top, right, bottom]))
        .ok_or(BAD)
}

fn decode_clip(
    profile: Profile,
    bytes: &[u8],
    [left, top, right, bottom]: [f64; 4],
) -> NativeResult<NativeImageClip> {
    let count = profile.u32(bytes, 0)? as usize;
    if !(1..=NativeImageClip::MAX_CONTOURS).contains(&count) {
        return Err(BAD);
    }
    let mut offset = 4;
    let mut remaining = NativeImageClip::MAX_POINTS;
    let mut contours = Vec::with_capacity(count);
    let point = |offset| -> NativeResult<[f64; 2]> {
        Ok([
            (profile.float(bytes, offset)? - left) / (right - left),
            (profile.float(bytes, offset + 8)? - top) / (bottom - top),
        ])
    };
    for _ in 0..count {
        let points = profile.u32(bytes, offset)? as usize;
        offset += 4;
        if !(3..=remaining).contains(&points) {
            return Err(BAD);
        }
        remaining -= points;
        let mut contour = Vec::with_capacity(points);
        for _ in 0..points {
            let kind = profile.u32(bytes, offset)?;
            offset += 4;
            let node = match kind {
                // The coordinates are incoming handle, anchor, outgoing handle.
                1 => {
                    let node = NativeImagePathPoint {
                        anchor: point(offset + 16)?,
                        handles: Some([point(offset)?, point(offset + 32)?]),
                    };
                    offset += 48;
                    node
                }
                2 => {
                    let node = NativeImagePathPoint {
                        anchor: point(offset)?,
                        handles: None,
                    };
                    offset += 16;
                    node
                }
                _ => return Err(BAD),
            };
            contour.push(node);
        }
        if bytes.get(offset..offset + 2) != Some(&[0, 0]) {
            return Err(BAD);
        }
        offset += 2;
        contours.push(contour);
    }
    let clip = NativeImageClip { contours };
    (offset == bytes.len() && clip.valid())
        .then_some(clip)
        .ok_or(BAD)
}

fn component(profile: Profile, mut object: &[u8], key: u32) -> NativeResult<Option<&[u8]>> {
    let mut found = None;
    // Like the native component reader, stop at the opaque sub-header
    // tail. Real saved documents can carry nonzero bytes in that tail.
    while object.len() >= 8 {
        let tag = profile.u32(object, 0)?;
        let size = profile.u32(object, 4)? as usize;
        let end = size.checked_add(8).ok_or(BAD)?;
        let payload = object.get(8..end).ok_or(BAD)?;
        if tag == key && found.replace(payload).is_some() {
            return Err(BAD);
        }
        object = &object[end..];
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_native_tails_do_not_hide_or_invent_a_component() {
        let mut bytes = Vec::new();
        tag(&mut bytes, Profile::Cs6, IMAGE_PATH, &[0; 4]);
        bytes.extend([0xa0, 0x08]);
        assert_eq!(
            component(Profile::Cs6, &bytes, IMAGE_PATH).unwrap(),
            Some(&[0; 4][..])
        );
        assert_eq!(component(Profile::Cs6, &bytes, IMAGE_BOUNDS).unwrap(), None);

        bytes.truncate(12);
        put_u32(&mut bytes, Profile::Cs6, IMAGE_PATH);
        put_u32(&mut bytes, Profile::Cs6, 4);
        assert!(component(Profile::Cs6, &bytes, IMAGE_PATH).is_err());
    }

    fn put_u32(bytes: &mut Vec<u8>, profile: Profile, n: u32) {
        bytes.extend(match profile {
            Profile::Cs6 => n.to_le_bytes(),
            Profile::Legacy => n.to_be_bytes(),
        });
    }

    fn put_f64(bytes: &mut Vec<u8>, profile: Profile, n: f64) {
        bytes.extend(match profile {
            Profile::Cs6 => n.to_le_bytes(),
            Profile::Legacy => n.to_be_bytes(),
        });
    }

    fn tag(bytes: &mut Vec<u8>, profile: Profile, key: u32, payload: &[u8]) {
        put_u32(bytes, profile, key);
        put_u32(bytes, profile, payload.len() as u32);
        bytes.extend_from_slice(payload);
    }

    fn frame(profile: Profile) -> Vec<u8> {
        let mut path = Vec::new();
        put_u32(&mut path, profile, 1);
        put_u32(&mut path, profile, 4);
        for (x, y) in [(24., 30.), (24., 90.), (96., 90.), (96., 30.)] {
            put_u32(&mut path, profile, 2);
            put_f64(&mut path, profile, x);
            put_f64(&mut path, profile, y);
        }
        path.extend([0; 2]);
        let mut object = Vec::new();
        tag(&mut object, profile, IMAGE_PATH, &path);
        object
    }

    fn graphic(profile: Profile, matrix: [f64; 6]) -> Vec<u8> {
        let mut object = Vec::new();
        let mut transform = Vec::new();
        for number in matrix {
            put_f64(&mut transform, profile, number);
        }
        tag(&mut object, profile, IMAGE_TRANSFORM, &transform);
        let mut bounds = Vec::new();
        for number in [0.0, 0.0, 160.0, 80.0] {
            put_f64(&mut bounds, profile, number);
        }
        tag(&mut object, profile, IMAGE_BOUNDS, &bounds);
        let mut dimensions = Vec::new();
        put_u32(&mut dimensions, profile, 2);
        for (field, size) in [(0x64, 320), (0x65, 160)] {
            put_u32(&mut dimensions, profile, field);
            put_u32(&mut dimensions, profile, 4);
            dimensions.push(0);
            put_u32(&mut dimensions, profile, size);
        }
        dimensions.extend([0; 4]);
        tag(&mut object, profile, IMAGE_DIMENSIONS, &dimensions);
        object
    }

    #[test]
    fn recovers_frame_local_crop_and_padding_in_both_saved_profiles() {
        for profile in [Profile::Cs6, Profile::Legacy] {
            let image = graphic(profile, [0.5, 0.0, 0.0, 0.5, 16.0, 30.0]);
            assert_eq!(
                inspect(profile, &image, &frame(profile)),
                Some(NativeImageGeometry::Verified {
                    viewport: NativeImageViewport {
                        source: [320, 160],
                        rect: [0.1, 0.0, 1.0, 1.5],
                    }
                })
            );
        }
    }

    #[test]
    fn rejects_native_image_paths_bad_transforms_and_duplicate_geometry() {
        let profile = Profile::Legacy;
        let frame = frame(profile);
        for matrix in [
            [0.0, 0.0, 0.0, 0.5, 16.0, 30.0],
            [0.5, 0.25, 0.0, 0.5, 16.0, 30.0],
            [f64::NAN, 0.0, 0.0, 0.5, 16.0, 30.0],
            [0.5, 0.0, 0.0, 0.5, 1600.0, 30.0],
        ] {
            assert!(inspect(profile, &graphic(profile, matrix), &frame).is_none());
        }
        let mut image = graphic(profile, [0.5, 0.0, 0.0, 0.5, 16.0, 30.0]);
        tag(&mut image, profile, IMAGE_PATH, &[0, 0, 0, 1]);
        assert_eq!(
            inspect(profile, &image, &frame),
            Some(NativeImageGeometry::UnsupportedClipping)
        );
        let mut duplicate = graphic(profile, [0.5, 0.0, 0.0, 0.5, 16.0, 30.0]);
        tag(&mut duplicate, profile, IMAGE_BOUNDS, &[0; 32]);
        assert!(inspect(profile, &duplicate, &frame).is_none());
    }

    #[test]
    fn native_crop_recovers_closed_legacy_curves_and_refuses_unknown_records() {
        let profile = Profile::Legacy;
        let mut path = Vec::new();
        put_u32(&mut path, profile, 2);
        put_u32(&mut path, profile, 4);
        put_u32(&mut path, profile, 1);
        for n in [0.0, 40.0, 0.0, 0.0, 80.0, 0.0] {
            put_f64(&mut path, profile, n);
        }
        for (x, y) in [(160., 0.), (160., 80.), (0., 80.)] {
            put_u32(&mut path, profile, 2);
            put_f64(&mut path, profile, x);
            put_f64(&mut path, profile, y);
        }
        path.extend([0; 2]);
        put_u32(&mut path, profile, 4);
        for (x, y) in [(40., 20.), (120., 20.), (120., 60.), (40., 60.)] {
            put_u32(&mut path, profile, 2);
            put_f64(&mut path, profile, x);
            put_f64(&mut path, profile, y);
        }
        path.extend([0; 2]);
        let inspect_path = |path: &[u8]| {
            let mut image = graphic(profile, [0.45, 0., 0., 0.75, 24., 30.]);
            tag(&mut image, profile, IMAGE_PATH, path);
            inspect(profile, &image, &frame(profile))
        };
        let Some(NativeImageGeometry::VerifiedClipping { viewport, clip }) = inspect_path(&path)
        else {
            panic!("Expected the verified contours");
        };
        assert_eq!(viewport.rect, [0., 0., 1., 1.]);
        assert_eq!(clip.contours.len(), 2);
        assert_eq!(clip.contours[0][0].anchor, [0., 0.]);
        assert_eq!(clip.contours[0][0].handles, Some([[0., 0.5], [0.5, 0.]]));
        assert_eq!(clip.contours[1][2].anchor, [0.75, 0.75]);
        assert_eq!(clip.contours[1][2].handles, None);
        let mut unknown_kind = path.clone();
        unknown_kind[11] = 3;
        let mut unknown_flags = path.clone();
        *unknown_flags.last_mut().unwrap() = 1;
        let mut excessive_count = path.clone();
        excessive_count[7] = 100;
        for invalid in [
            &path[..path.len() - 1],
            &unknown_kind,
            &unknown_flags,
            &excessive_count,
        ] {
            assert_eq!(
                inspect_path(invalid),
                Some(NativeImageGeometry::UnsupportedClipping)
            );
        }
    }
}
