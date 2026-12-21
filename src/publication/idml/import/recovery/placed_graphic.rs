//! Recover only provable rectangular graphic placements. IDML affine values
//! map item-local points into the containing group's or spread's coordinates.

use super::{IdmlAssetPlacement, Layout, MAX_DEPTH, PT_PER_MM, Rect, Xml, flag, graphic, id};
use crate::publication::idml::import::{list, local_geometry};
use crate::{ImportedImageCrop, groups::Matrix};

const TRANSFORM_EPSILON: f64 = 0.000_001;
const TRIM_EPSILON: f64 = 0.000_1;

fn components(node: Xml<'_, '_>) -> Option<[f64; 6]> {
    list(node.attribute("ItemTransform").unwrap_or("1 0 0 1 0 0")).ok()
}

fn rigid_transform(node: Xml<'_, '_>) -> Option<Matrix> {
    let [a, b, c, d, x, y] = components(node)?;
    if (a.hypot(b) - 1.0).abs() > TRANSFORM_EPSILON
        || (d - a).abs() > TRANSFORM_EPSILON
        || (c + b).abs() > TRANSFORM_EPSILON
    {
        return None;
    }
    Some(Matrix([a, b, c, d, x, y]))
}

fn image_turns(node: Xml<'_, '_>) -> Option<u8> {
    let [a, b, c, d, _, _] = components(node)?;
    let width = a.hypot(b);
    let height = c.hypot(d);
    if width <= TRANSFORM_EPSILON || height <= TRANSFORM_EPSILON {
        return None;
    }
    let basis = [a / width, b / width, c / height, d / height];
    [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, -1.0, 0.0],
        [-1.0, 0.0, 0.0, -1.0],
        [0.0, -1.0, 1.0, 0.0],
    ]
    .iter()
    .position(|expected| {
        basis
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (actual - expected).abs() <= TRANSFORM_EPSILON)
    })
    .map(|turns| turns as u8)
}

/// Map actual IDML graphic bounds through the supported frame-relative image
/// transform. No bounds are inferred from a link name, PPI or replacement file.
fn image_crop(node: Xml<'_, '_>, shape: Rect) -> Option<ImportedImageCrop> {
    if !node.has_tag_name("Image")
        || image_turns(node).is_none()
        || node
            .children()
            .filter(|child| child.has_tag_name("ClippingPathSettings"))
            .any(|settings| {
                !matches!(
                    settings.attribute("ClippingType"),
                    Some("None" | "$ID/None")
                )
            })
    {
        return None;
    }
    let mut boxes = node
        .children()
        .filter(|child| child.has_tag_name("Properties"))
        .flat_map(|properties| {
            properties
                .children()
                .filter(|child| child.has_tag_name("GraphicBounds"))
        });
    let bounds = boxes.next()?;
    if boxes.next().is_some() {
        return None;
    }
    let edge = |name| {
        crate::publication::idml::import::number(bounds, name, f64::NAN)
            .ok()
            .filter(|value| value.is_finite())
    };
    let (left, top, right, bottom) = (edge("Left")?, edge("Top")?, edge("Right")?, edge("Bottom")?);
    if right - left <= TRANSFORM_EPSILON || bottom - top <= TRANSFORM_EPSILON {
        return None;
    }
    let [a, b, c, d, x, y] = components(node)?;
    let matrix = if image_turns(node)?.is_multiple_of(2) {
        if (b * (right - left)).abs() > TRIM_EPSILON || (c * (bottom - top)).abs() > TRIM_EPSILON {
            return None;
        }
        Matrix([a, 0.0, 0.0, d, x, y])
    } else {
        if (a * (right - left)).abs() > TRIM_EPSILON || (d * (bottom - top)).abs() > TRIM_EPSILON {
            return None;
        }
        Matrix([0.0, b, c, 0.0, x, y])
    };
    let [first_x, first_y] = point(matrix, left, top);
    let [last_x, last_y] = point(matrix, right, bottom);
    let origin_x = first_x.min(last_x);
    let origin_y = first_y.min(last_y);
    let width = (last_x - first_x).abs();
    let height = (last_y - first_y).abs();
    if width <= TRANSFORM_EPSILON
        || height <= TRANSFORM_EPSILON
        || shape.x < origin_x - TRIM_EPSILON
        || shape.y < origin_y - TRIM_EPSILON
        || shape.x + shape.w > origin_x + width + TRIM_EPSILON
        || shape.y + shape.h > origin_y + height + TRIM_EPSILON
    {
        return None;
    }
    let crop = ImportedImageCrop {
        source_aspect: (right - left) / (bottom - top),
        normalized_rect: [
            ((shape.x - origin_x) / width).clamp(0.0, 1.0),
            ((shape.y - origin_y) / height).clamp(0.0, 1.0),
            ((shape.x + shape.w - origin_x) / width).clamp(0.0, 1.0),
            ((shape.y + shape.h - origin_y) / height).clamp(0.0, 1.0),
        ],
    };
    crop.valid().then_some(crop)
}

fn active(node: Xml<'_, '_>) -> Option<()> {
    (flag(node, "Visible", true).ok()? && !flag(node, "Nonprinting", false).ok()?).then_some(())
}

fn point(matrix: Matrix, x: f64, y: f64) -> [f64; 2] {
    let [a, b, c, d, dx, dy] = matrix.0;
    [a * x + c * y + dx, b * x + d * y + dy]
}

fn owner<'a>(
    slots: &'a [(String, Rect)],
    corners: &[[f64; 2]; 4],
    legacy_center: Option<[f64; 2]>,
) -> Option<(&'a str, Rect)> {
    let contains = |bounds: Rect, [x, y]: [f64; 2], tolerance: f64| {
        x >= bounds.x - tolerance
            && x < bounds.x + bounds.w + tolerance
            && y >= bounds.y - tolerance
            && y < bounds.y + bounds.h + tolerance
    };
    let mut matching = slots.iter().filter(|(_, bounds)| {
        if let Some(center) = legacy_center {
            contains(*bounds, center, 0.0)
        } else {
            corners
                .iter()
                .all(|&corner| contains(*bounds, corner, TRIM_EPSILON))
        }
    });
    let (id, bounds) = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    // A second page overlapping any substantial part of this frame is also
    // ambiguous when its center could be associated with both page trims.
    let center = [
        (corners[0][0] + corners[2][0]) / 2.0,
        (corners[0][1] + corners[2][1]) / 2.0,
    ];
    if slots
        .iter()
        .any(|(other, rect)| other != id && contains(*rect, center, 0.0))
    {
        return None;
    }
    Some((id, *bounds))
}

pub(super) fn placement(
    root: Xml<'_, '_>,
    link: Xml<'_, '_>,
    slots: &[(String, Rect)],
    model: &Layout,
) -> Option<IdmlAssetPlacement> {
    let content = link
        .parent()
        .filter(|node| matches!(node.tag_name().name(), "Image" | "PDF"))?;
    let frame = content
        .parent()
        .filter(|node| node.has_tag_name("Rectangle"))?;
    active(frame)?;
    active(content)?;
    if frame
        .descendants()
        .filter(|child| child.has_tag_name("Link"))
        .count()
        != 1
        || frame.children().filter(|child| graphic(*child)).count() != 1
        || [
            "TopLeftCornerOption",
            "TopRightCornerOption",
            "BottomLeftCornerOption",
            "BottomRightCornerOption",
        ]
        .into_iter()
        .any(|key| {
            frame
                .attribute(key)
                .is_some_and(|value| !matches!(value, "None" | "$ID/None"))
        })
    {
        return None;
    }
    let identity = id(frame).ok()?;
    if identity.len() > 512
        || identity.chars().any(char::is_control)
        || root
            .descendants()
            .filter(|node| node.is_element() && node.attribute("Self") == Some(identity.as_str()))
            .take(2)
            .count()
            != 1
    {
        return None;
    }

    // Validate the anchors before transforming them. A bounding box alone
    // cannot establish a rectangle or distinguish a skewed path.
    let shape = local_geometry(frame, false).ok()?;
    let mut matrix = rigid_transform(frame)?;
    let mut parent = frame.parent()?;
    let direct = parent == root;
    for _ in 0..MAX_DEPTH {
        if parent == root {
            break;
        }
        if !parent.has_tag_name("Group") {
            return None;
        }
        active(parent)?;
        matrix = rigid_transform(parent)?.compose(matrix).ok()?;
        parent = parent.parent()?;
    }
    if parent != root || !root.has_tag_name("Spread") {
        return None;
    }
    let rotation = matrix.0[1].atan2(matrix.0[0]).to_degrees();
    let rotated = rotation.abs() > TRANSFORM_EPSILON;
    let turns = match image_turns(content) {
        Some(turns) => turns,
        None if direct && !rotated => 0,
        None => return None,
    };
    if (rotated || !direct || turns != 0) && !content.has_tag_name("Image") {
        return None;
    }
    let corners = [
        point(matrix, shape.x, shape.y),
        point(matrix, shape.x + shape.w, shape.y),
        point(matrix, shape.x + shape.w, shape.y + shape.h),
        point(matrix, shape.x, shape.y + shape.h),
    ];
    // Keep the source anchor from the composed transforms. Verify that
    // drawing the normalized rotation from that anchor reproduces all corners
    // within an absolute tolerance, even for large authored coordinates.
    let [x, y] = corners[0];
    let (sin, cos) = rotation.to_radians().sin_cos();
    let rigid = Matrix([cos, sin, -sin, cos, x, y]);
    if [
        (0.0, 0.0),
        (shape.w, 0.0),
        (shape.w, shape.h),
        (0.0, shape.h),
    ]
    .into_iter()
    .zip(corners)
    .any(|((x, y), actual)| {
        let expected = point(rigid, x, y);
        (actual[0] - expected[0]).hypot(actual[1] - expected[1]) > TRIM_EPSILON
    }) {
        return None;
    }
    let legacy_center = (direct && !rotated && turns == 0).then_some([
        (corners[0][0] + corners[2][0]) / 2.0,
        (corners[0][1] + corners[2][1]) / 2.0,
    ]);
    let (page, bounds) = owner(slots, &corners, legacy_center)?;
    if frame
        .ancestors()
        .take_while(|node| *node != root)
        .any(|node| {
            node.attribute("ParentPage")
                .is_some_and(|parent| parent != page)
        })
    {
        return None;
    }
    let ordinal = model
        .pages
        .iter()
        .position(|candidate| candidate.id == page)?
        + 1;
    Some(IdmlAssetPlacement {
        page: ordinal,
        frame: identity,
        clip_x_mm: (x - bounds.x) / PT_PER_MM,
        clip_y_mm: (y - bounds.y) / PT_PER_MM,
        clip_width_mm: shape.w / PT_PER_MM,
        clip_height_mm: shape.h / PT_PER_MM,
        rotation_degrees: rotated.then_some(rotation),
        image_quarter_turns: (turns != 0).then_some(turns),
        image_crop: image_crop(content, shape).filter(|_| owner(slots, &corners, None).is_some()),
    })
}
