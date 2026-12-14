use crate::raster::{MAX_RASTER_EDIT_PIXELS, brush::HealMask};

const MAX_SWEEPS: usize = 192;

#[derive(Clone, Copy, Default)]
struct Equation {
    value: [f32; 4],
    boundary: [f32; 4],
    active_neighbors: u8,
}

pub(super) fn composite(
    destination: &mut [u8],
    source: &[u8],
    strides: [usize; 2],
    offset: [i64; 2],
    mask: HealMask,
    opacity: f64,
    work: &mut u64,
) -> Result<bool, String> {
    let [dst_width, src_width] = strides;
    let dst_height = destination.len() / (4 * dst_width);
    let src_height = source.len() / (4 * src_width);
    let [dx, dy] = offset.map(|coordinate| coordinate as isize);
    let [left, top] = mask.origin;
    let pitch = mask.width + 2;
    let size = pitch * (mask.height + 2);
    charge(work, size)?;
    let mut cells = vec![Equation::default(); size];
    let mut active = Vec::new();
    let mut mean = [0.0f64; 4];
    let mut constraints = 0_u32;
    let source_at = |x, y| pixel_or_clear(source, src_width, src_height, x + dx, y + dy);
    let is_active = |x: isize, y: isize| {
        let (column, row) = (x - left, y - top);
        column >= 0
            && row >= 0
            && (column as usize) < mask.width
            && (row as usize) < mask.height
            && mask.cover[row as usize * mask.width + column as usize] > 0.0
            && source_at(x, y)[3] > 0
    };
    let mut hits_target = false;
    for row in 0..mask.height {
        for column in 0..mask.width {
            let (x, y) = (left + column as isize, top + row as isize);
            if !is_active(x, y) {
                continue;
            }
            hits_target |=
                x >= 0 && y >= 0 && (x as usize) < dst_width && (y as usize) < dst_height;
            let index = (row + 1) * pitch + column + 1;
            active.push(index);
            let cell = &mut cells[index];
            for (side, (nx, ny)) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                .into_iter()
                .enumerate()
            {
                if is_active(nx, ny) {
                    cell.active_neighbors |= 1 << side;
                } else {
                    let residual = difference(
                        pixel_or_clear(destination, dst_width, dst_height, nx, ny),
                        source_at(nx, ny),
                    );
                    for ((boundary, mean), value) in
                        cell.boundary.iter_mut().zip(&mut mean).zip(residual)
                    {
                        *boundary += value;
                        *mean += f64::from(value);
                    }
                    constraints += 1;
                }
            }
        }
    }
    if !hits_target {
        return Ok(false);
    }

    // Adding a harmonic correction retains source gradients and matches the
    // destination along the fixed boundary. Pixels outside either raster
    // supply transparent black to the equation, without becoming writable.
    let initial = mean.map(|sum| (sum / f64::from(constraints.max(1))) as f32);
    for &index in &active {
        cells[index].value = initial;
    }
    relax(&mut cells, &active, pitch, work)?;

    let mut changed = false;
    for index in active {
        let (column, row) = (index % pitch - 1, index / pitch - 1);
        let (x, y) = (left + column as isize, top + row as isize);
        if x < 0 || y < 0 || x as usize >= dst_width || y as usize >= dst_height {
            continue;
        }
        let sample = source_at(x, y);
        let pixel = &mut destination[(y as usize * dst_width + x as usize) * 4..][..4];
        let before = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let healed = std::array::from_fn::<_, 4, _>(|i| {
            (f64::from(sample[i]) + f64::from(cells[index].value[i])).clamp(0.0, 255.0)
        });
        let deposit =
            healed[3] / 255.0 * opacity * f64::from(mask.cover[row * mask.width + column]);
        let underlying = f64::from(before[3]) / 255.0 * (1.0 - deposit);
        let alpha = underlying + deposit;
        if (alpha * 255.0).round() > 0.0 {
            for (i, color) in healed[..3].iter().copied().enumerate() {
                pixel[i] =
                    ((f64::from(before[i]) * underlying + color * deposit) / alpha).round() as u8;
            }
        }
        pixel[3] = (alpha * 255.0).round() as u8;
        changed |= pixel != before;
    }
    Ok(changed)
}

fn pixel_or_clear(bytes: &[u8], width: usize, height: usize, x: isize, y: isize) -> &[u8] {
    if x < 0 || y < 0 || x as usize >= width || y as usize >= height {
        &[0; 4]
    } else {
        pixel(bytes, width, x as usize, y as usize)
    }
}

fn pixel(bytes: &[u8], width: usize, x: usize, y: usize) -> &[u8] {
    &bytes[(y * width + x) * 4..][..4]
}

fn difference(target: &[u8], source: &[u8]) -> [f32; 4] {
    std::array::from_fn(|i| f32::from(target[i]) - f32::from(source[i]))
}

fn charge(work: &mut u64, pixels: usize) -> Result<(), String> {
    let next = *work + pixels as u64;
    if next > MAX_RASTER_EDIT_PIXELS {
        return Err(format!(
            "healing exceeds the {MAX_RASTER_EDIT_PIXELS} pixel work limit"
        ));
    }
    *work = next;
    Ok(())
}

fn relax(
    cells: &mut [Equation],
    active: &[usize],
    pitch: usize,
    work: &mut u64,
) -> Result<(), String> {
    for _ in 0..MAX_SWEEPS {
        charge(work, active.len())?;
        let mut movement = 0.0_f32;
        for &index in active {
            let cell = cells[index];
            let mut sum = cell.boundary;
            for (side, neighbor) in [index - 1, index + 1, index - pitch, index + pitch]
                .into_iter()
                .enumerate()
            {
                if cell.active_neighbors & (1 << side) != 0 {
                    for (total, value) in sum.iter_mut().zip(cells[neighbor].value) {
                        *total += value;
                    }
                }
            }
            for ((new, old), sum) in cells[index].value.iter_mut().zip(cell.value).zip(sum) {
                let delta = 1.8 * (sum * 0.25 - old);
                *new = old + delta;
                movement = movement.max(delta.abs());
            }
        }
        if movement < 0.002 {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::{
        Document,
        raster::{Placement, decode_rgba, encode_image},
    };

    fn scene(
        target: impl Fn(usize, usize) -> [u8; 4],
        source: impl Fn(usize, usize) -> [u8; 4],
    ) -> Document {
        let png = |paint: &dyn Fn(usize, usize) -> [u8; 4]| {
            let mut rgba = Vec::new();
            for y in 0..64 {
                for x in 0..96 {
                    rgba.extend_from_slice(&paint(x, y));
                }
            }
            encode_image(96, 64, rgba).unwrap().png
        };
        let mut document = Document::from_png(&png(&target), "target").unwrap();
        document
            .apply_raster(Placement::new(&png(&source), "sample", 4.0, 8.0).unwrap())
            .unwrap();
        document
            .edit(&[json!({"op":"set","id":"sample","locked":true})])
            .unwrap();
        document
    }

    fn pixels(doc: &Document) -> Vec<u8> {
        let status = doc.inspect();
        let digest = status["layers"][0]["raster"]["asset"].as_str().unwrap();
        decode_rgba(doc.asset_png(digest).unwrap(), true).unwrap().2
    }

    fn color(level: u8, alpha: u8) -> [u8; 4] {
        [level, level, level, alpha]
    }

    fn dab(opacity: f64, flow: f64) -> Value {
        json!({"op":"heal","id":"target","source_layer":"@selection","source":[24,32],
            "points":[[72,32]],"size":18,"opacity":opacity,"flow":flow})
    }

    #[test]
    fn healing_repairs_flat_tones_and_holes_at_exact_brush_strength() {
        for (opacity, flow, strength) in [(1.0, 1.0, 1.0), (0.5, 1.0, 0.5), (1.0, 0.5, 0.5)] {
            for (src_alpha, dst_alpha) in [(255, 255), (96, 255), (255, 0), (96, 0)] {
                let mut doc = scene(
                    |x, y| {
                        if (70..74).contains(&x) && (30..34).contains(&y) {
                            color(30, dst_alpha)
                        } else {
                            color(160, 255)
                        }
                    },
                    |_, _| color(50, src_alpha),
                );
                let previous = pixels(&doc);
                let original = doc.inspect()["layers"][0]["raster"]["asset"].clone();
                doc.edit(&[dab(opacity, flow)]).unwrap();
                let rgba = pixels(&doc);
                let expected = if dst_alpha == 255 {
                    color((30.0_f64 + 130.0 * strength).round() as u8, 255)
                } else {
                    color(160, (255.0_f64 * strength).round() as u8)
                };
                assert_eq!(super::pixel(&rgba, 96, 72, 32), expected);
                assert_eq!(
                    super::pixel(&rgba, 96, 87, 32),
                    super::pixel(&previous, 96, 87, 32)
                );
                assert_eq!(doc.inspect()["layers"][0]["raster"]["original"], original);
                doc.edit(&[json!({"op":"adjust","id":"target","adjustment":{"kind":"reset"}})])
                    .unwrap();
                assert_eq!(pixels(&doc), previous);
            }
        }
    }

    #[test]
    fn healing_transfers_source_detail_without_flattening_destination_tone() {
        let mut doc = scene(
            |_, _| color(160, 255),
            |x, _| color(if x % 3 == 0 { 95 } else { 35 }, 255),
        );
        doc.edit(&[dab(1.0, 1.0)]).unwrap();
        let rgba = pixels(&doc);
        let stripe = super::pixel(&rgba, 96, 72, 32)[0];
        let space = super::pixel(&rgba, 96, 73, 32)[0];
        assert!((55..=65).contains(&(stripe - space)));
        assert!(stripe > 190);
        assert!((130..=150).contains(&space));

        let mut step = scene(
            |x, _| color(if x < 72 { 100 } else { 200 }, 255),
            |_, _| color(50, 255),
        );
        step.edit(&[dab(1.0, 1.0)]).unwrap();
        let rgba = pixels(&step);
        let found = (61..84)
            .map(|x| super::pixel(&rgba, 96, x, 32)[0])
            .collect::<Vec<_>>();
        let expected = [
            100, 101, 107, 114, 118, 122, 126, 131, 137, 142, 147, 153, 158, 164, 169, 174, 178,
            182, 187, 193, 199, 200, 200,
        ];
        assert!(
            found
                .iter()
                .zip(expected)
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 12),
            "{found:?}"
        );
        assert!(found.windows(2).all(|pair| pair[0] <= pair[1]), "{found:?}");
    }

    #[test]
    fn healing_solves_boundary_alpha_and_skips_out_of_source_writes() {
        for source_alpha in [128, 255] {
            let mut doc = scene(
                |x, y| {
                    if (70..74).contains(&x) && (30..34).contains(&y) {
                        [200, 70, 50, 128]
                    } else {
                        [125, 165, 95, 128]
                    }
                },
                |_, _| [50, 81, 110, source_alpha],
            );
            doc.edit(&[dab(1.0, 1.0)]).unwrap();
            assert_eq!(
                super::pixel(&pixels(&doc), 96, 72, 32),
                &[150, 133, 80, 192]
            );
        }
        let mut doc = scene(|_, _| [0; 4], |_, _| [99, 67, 103, 255]);
        let initial = doc.inspect();
        doc.edit(&[dab(1.0, 1.0)]).unwrap();
        assert_eq!(doc.inspect(), initial);

        let mut doc = scene(
            |x, y| {
                let blemish = (x as f64 + 0.5 - 72.0).hypot(y as f64 + 0.5 - 32.0) < 4.0;
                color(if blemish { 30 } else { 160 }, 255)
            },
            |_, _| color(50, 255),
        );
        let mut stroke = dab(1.0, 1.0);
        stroke["source"] = json!([0, 32]);
        let before = pixels(&doc);
        doc.edit(&[stroke]).unwrap();
        let rgba = pixels(&doc);
        assert_eq!(
            super::pixel(&before, 96, 71, 32),
            super::pixel(&rgba, 96, 71, 32)
        );
        let center = super::pixel(&rgba, 96, 72, 32)[0];
        assert!((85..=110).contains(&center), "center {center}");
    }

    #[test]
    fn healing_solves_full_dab_at_destination_edge_and_uses_straight_rgb_at_sample_edge() {
        let mut doc = scene(|_, _| color(140, 255), |_, _| color(55, 255));
        let mut stroke = dab(1.0, 1.0);
        stroke["points"] = json!([[94, 32]]);
        doc.edit(&[stroke]).unwrap();
        let rgba = pixels(&doc);
        let row = (84..96)
            .map(|x| super::pixel(&rgba, 96, x, 32)[0])
            .collect::<Vec<_>>();
        let expected = [139, 133, 126, 123, 119, 116, 113, 110, 108, 106, 105, 105];
        assert!(
            row.iter()
                .zip(expected)
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 8),
            "{row:?}"
        );

        let mut doc = scene(
            |x, y| {
                let blemish = (x as f64 + 0.5 - 72.0).hypot(y as f64 + 0.5 - 32.0) < 4.0;
                if blemish {
                    [200, 35, 100, 255]
                } else {
                    [50, 100, 180, 255]
                }
            },
            |x, _| [40, 30, 50, if x < 24 { 0 } else { 255 }],
        );
        doc.edit(&[dab(1.0, 1.0)]).unwrap();
        let row = pixels(&doc);
        let center = super::pixel(&row, 96, 72, 32);
        assert!(
            center
                .iter()
                .zip([174, 46, 114, 255])
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 12),
            "{center:?}"
        );
    }

    #[test]
    fn healing_bounds_scratch_and_charges_relaxation_against_the_batch_budget() {
        let mut doc = Document::new_photo(800.0, 800.0, "#a0a0a0", "target").unwrap();
        let original = doc.inspect();
        let error = doc
            .edit(&[json!({"op":"heal","id":"target","points":[[400,400]],
            "offset":[1,0],"size":5000})])
            .unwrap_err();
        assert!(error.contains("scratch limit"), "{error}");
        assert_eq!(doc.inspect(), original);

        let mut cells = vec![super::Equation::default(); 9];
        cells[4].boundary = [60.0; 4];
        let mut budget = super::MAX_RASTER_EDIT_PIXELS - 1;
        let error = super::relax(&mut cells, &[4], 3, &mut budget).unwrap_err();
        assert!(error.contains("pixel work limit"), "{error}");
        assert_eq!(budget, super::MAX_RASTER_EDIT_PIXELS);
    }

    #[test]
    fn no_op_and_unsupported_heal_leave_existing_assets_untouched() {
        for alpha in [0, 255] {
            let mut doc = scene(|_, _| color(160, 255), |_, _| color(50, alpha));
            let initial = doc.inspect();
            doc.edit(&[dab(1.0, 1.0)]).unwrap();
            assert_eq!(doc.inspect(), initial);
            doc.edit(&[json!({"op":"heal","id":"target","points":[[10,10]],"offset":[0,0]})])
                .unwrap();
            assert_eq!(doc.inspect(), initial);
            doc.edit(&[json!({"op":"set","id":"target","locked":true})])
                .unwrap();
            let locked = doc.inspect();
            assert!(doc.edit(&[dab(1.0, 1.0)]).is_err());
            assert_eq!(doc.inspect(), locked);
        }
        let mut doc = scene(|_, _| color(160, 255), |_, _| color(50, 255));
        let initial = doc.inspect();
        for invalid in [
            json!({"op":"heal","id":"target","points":[[4,1]],"offset":[0,0],"source":[4,1]}),
            json!({"op":"heal","id":"target","points":[[4,1]],"offset":[1,0],"color":"#ffffff"}),
            json!({"op":"heal","id":"target","points":[[4,1]],"offset":[1,0],"source_layer":null}),
        ] {
            assert!(doc.edit(&[dab(1.0, 1.0), invalid]).is_err());
            assert_eq!(doc.inspect(), initial);
        }
    }
}
