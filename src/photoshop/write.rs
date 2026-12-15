use super::{
    BLEND_MODES, Bounds, MAGIC, MAX_LAYERS, PHOTOSHOP_MAX_BYTES, PhotoshopFormat, Size, charge,
    check_cancelled, packbits,
};
use crate::{Document, Layer, Matrix, Shape, png_render::PngPlan, raster::decode_rgba};

pub(super) fn document(
    document: &Document,
    format: PhotoshopFormat,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<u8>, String> {
    check_cancelled(cancelled)?;
    document.validate()?;
    let boards = document.artboards();
    if boards.len() != 1
        || boards[0].x != 0.0
        || boards[0].y != 0.0
        || boards[0].width != document.width
        || boards[0].height != document.height
        || document.width.fract() != 0.0
        || document.height.fract() != 0.0
    {
        return Err(
            "Photoshop export requires one origin-zero canvas with whole-pixel dimensions".into(),
        );
    }
    let size = Size::new(document.width as u32, document.height as u32)?;
    if !document.groups.is_empty() {
        return Err("Photoshop export cannot preserve groups".into());
    }
    if !(1..=MAX_LAYERS).contains(&document.layers.len()) {
        return Err(format!(
            "Photoshop export requires 1 to {MAX_LAYERS} raster layers"
        ));
    }
    let mut pixels = 0;
    let mut records = Vec::new();
    // Negative layer count marks the fourth merged channel as transparency.
    records.extend((-(document.layers.len() as i16)).to_be_bytes());
    let mut channel_data = Vec::new();
    // Photoshop records and the native stack both store paint order.
    for layer in &document.layers {
        check_cancelled(cancelled)?;
        write_layer(
            document,
            layer,
            &mut records,
            &mut channel_data,
            format,
            &mut pixels,
            cancelled,
        )
        .map_err(|error| format!("Photoshop layer {:?}: {error}", layer.id))?;
    }
    let layer_body = records.len() + channel_data.len();
    let layer_pad = layer_body.next_multiple_of(4) - layer_body;
    let layer_info = records.len() + channel_data.len() + layer_pad;
    let size_bytes = if format == PhotoshopFormat::Psb { 8 } else { 4 };
    let layer_and_mask = size_bytes + layer_info + 4;
    let total_before_composite = 34 + size_bytes + layer_and_mask;
    check_size(total_before_composite)?;

    check_cancelled(cancelled)?;
    let plan = PngPlan::new(document, None, 1, None)?;
    let mut rgba = plan.render_pixels(document, None)?;
    check_cancelled(cancelled)?;
    // The merged preview uses white-matted RGB plus transparency.
    // The editable layer records above retain their straight RGB channels.
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for value in &mut pixel[..3] {
            *value = ((u16::from(*value) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
    }
    let planes = make_planes(&rgba, size);
    let composite = packbits::encode(
        &[&planes[0], &planes[1], &planes[2], &planes[3]],
        size,
        format,
        cancelled,
    )?;
    check_size(total_before_composite + composite.len())?;
    let mut out = Vec::with_capacity(total_before_composite + composite.len());
    out.extend(MAGIC);
    out.extend(format.version().to_be_bytes());
    out.extend([0; 6]); // Header reserved bytes
    out.extend(4u16.to_be_bytes());
    out.extend(size.height.to_be_bytes());
    out.extend(size.width.to_be_bytes());
    out.extend(8u16.to_be_bytes());
    out.extend(3u16.to_be_bytes()); // RGB
    out.extend([0; 8]); // Color mode data and image resources
    write_size(&mut out, layer_and_mask, format);
    write_size(&mut out, layer_info, format);
    out.extend(records);
    out.extend(channel_data);
    out.extend_from_slice(&[0; 3][..layer_pad]);
    out.extend([0; 4]); // Global layer mask data
    out.extend(composite);
    Ok(out)
}

fn write_layer(
    document: &Document,
    layer: &Layer,
    records: &mut Vec<u8>,
    channel_data: &mut Vec<u8>,
    format: PhotoshopFormat,
    pixels: &mut u64,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let raster = layer
        .raster
        .as_ref()
        .filter(|_| matches!(layer.kind, Shape::Raster))
        .ok_or("Photoshop export requires raster layers")?;
    if raster.sequence.is_some()
        || raster.original.is_some()
        || !layer.keyframes.is_empty()
        || layer.span.is_some()
    {
        return Err("cannot preserve sequences, adjustments, keyframes, or layer spans".into());
    }
    let size = Size::new(raster.width, raster.height)?;
    if layer.width != f64::from(size.width) || layer.height != f64::from(size.height) {
        return Err("cannot preserve resized Photoshop raster layers".into());
    }
    let Matrix([a, b, c, d, tx, ty]) = layer.transform.unwrap_or(Matrix::IDENTITY);
    if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
        return Err("cannot preserve affine Photoshop raster transformations".into());
    }
    let offset = |value: f64| {
        if value.fract() != 0.0 || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value) {
            return Err("Photoshop layer bounds require signed whole-pixel positions");
        }
        Ok(value as i32)
    };
    let x = layer.x + tx;
    let y = layer.y + ty;
    let bounds = Bounds {
        top: offset(y)?,
        left: offset(x)?,
        bottom: offset(y + f64::from(size.height))?,
        right: offset(x + f64::from(size.width))?,
    };
    let blend = BLEND_MODES
        .iter()
        .find_map(|&(key, blend)| (blend == layer.blend).then_some(key))
        .ok_or("cannot preserve Photoshop layer blend mode")?;
    let mask = raster.mask.as_ref();
    if mask.is_some_and(|mask| mask.density != 1.0 || mask.feather != 0.0) {
        return Err("cannot preserve Photoshop mask density or feather".into());
    }
    charge(pixels, size, mask.is_some())?;

    let png = document
        .asset_png(&raster.asset)
        .ok_or("missing Photoshop layer image")?;
    let (_, _, rgba) = decode_rgba(png, true)?;
    let planes = make_planes(&rgba, size);
    let alpha_mask = if let Some(mask) = mask {
        let png = document
            .asset_png(&mask.asset)
            .ok_or("missing Photoshop mask image")?;
        let (_, _, rgba) = decode_rgba(png, true)?;
        Some(
            rgba.chunks_exact(4)
                .map(|pixel| pixel[3])
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };

    write_bounds(records, bounds);
    records.extend((if alpha_mask.is_some() { 5u16 } else { 4 }).to_be_bytes());
    let mut write_channel = |id: i16, plane: &[u8]| -> Result<(), String> {
        let bytes = packbits::encode(&[plane], size, format, cancelled)?;
        check_size(records.len() + channel_data.len() + bytes.len())?;
        records.extend(id.to_be_bytes());
        write_size(records, bytes.len(), format);
        channel_data.extend(bytes);
        Ok(())
    };
    for (id, plane) in [0, 1, 2, -1].into_iter().zip(&planes) {
        write_channel(id, plane)?;
    }
    if let Some(alpha) = alpha_mask {
        write_channel(-2, &alpha)?;
    }
    records.extend(b"8BIM");
    records.extend(blend);
    records.extend([
        (layer.opacity * 255.0).round() as u8,
        0, // Base clipping
        8 | if layer.visible { 0 } else { 2 },
        0,
    ]);

    let mut extra = Vec::new();
    if let Some(mask) = mask {
        extra.extend(20u32.to_be_bytes());
        write_bounds(&mut extra, bounds);
        extra.extend([255, if mask.enabled { 0 } else { 2 }, 0, 0]);
    } else {
        extra.extend([0; 4]);
    }
    extra.extend([0; 4]); // Default blend ranges
    write_name(&mut extra, layer.name.as_deref().unwrap_or(&layer.id));
    if layer.locked {
        extra.extend(b"8BIMlspf");
        extra.extend(4u32.to_be_bytes());
        extra.extend(0x8000_0000u32.to_be_bytes());
    }
    records.extend((extra.len() as u32).to_be_bytes());
    records.extend(extra);
    Ok(())
}

fn write_size(out: &mut Vec<u8>, length: usize, format: PhotoshopFormat) {
    match format {
        PhotoshopFormat::Psd => out.extend((length as u32).to_be_bytes()),
        PhotoshopFormat::Psb => out.extend((length as u64).to_be_bytes()),
    }
}

fn write_bounds(out: &mut Vec<u8>, bounds: Bounds) {
    for side in [bounds.top, bounds.left, bounds.bottom, bounds.right] {
        out.extend(side.to_be_bytes());
    }
}

fn write_name(extra: &mut Vec<u8>, name: &str) {
    let count = name.chars().count().min(255);
    extra.push(count as u8);
    extra.extend(
        name.chars()
            .take(count)
            .map(|ch| if ch.is_ascii() { ch as u8 } else { b'?' }),
    );
    extra.resize(extra.len() + ((4 - (count + 1) % 4) % 4), 0);
    let units = name.encode_utf16().collect::<Vec<_>>();
    extra.extend(b"8BIMluni");
    let units_bytes = 4 + 2 * units.len();
    let length = units_bytes.next_multiple_of(4);
    extra.extend((length as u32).to_be_bytes());
    extra.extend((units.len() as u32).to_be_bytes());
    for unit in units {
        extra.extend(unit.to_be_bytes());
    }
    extra.resize(extra.len() + length - units_bytes, 0);
}

fn make_planes(rgba: &[u8], size: Size) -> [Vec<u8>; 4] {
    let mut planes = std::array::from_fn(|_| Vec::with_capacity(size.pixels()));
    for pixel in rgba.chunks_exact(4) {
        for (plane, value) in planes.iter_mut().zip(pixel) {
            plane.push(*value);
        }
    }
    planes
}

fn check_size(size: usize) -> Result<(), String> {
    if size > PHOTOSHOP_MAX_BYTES {
        return Err("Photoshop export exceeds the 32 MiB file limit".into());
    }
    Ok(())
}
