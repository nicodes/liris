pub fn photo_png(color: [u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&color.repeat(4)).unwrap();
    writer.finish().unwrap();
    bytes
}

pub const ANIMATED_BADGE: &str = r##"[{"op":"create","kind":"rectangle","id":"badge","x":2,"y":1,"width":16,"height":12,"fill":"#ff6535"},{"op":"set_timeline","fps":12,"frames":24},{"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1},{"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25}]"##;

pub struct ApngFrame {
    pub size: (u32, u32),
    pub delay: (u16, u16),
    pub pixels: Vec<u8>,
}

pub fn read_apng(bytes: &[u8]) -> (u32, Vec<ApngFrame>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let animation = reader
        .info()
        .animation_control
        .expect("APNG animation header");
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let frames = (0..animation.num_frames)
        .map(|_| {
            let output = reader.next_frame(&mut buffer).unwrap();
            let control = reader.info().frame_control.unwrap();
            assert_eq!(output.color_type, png::ColorType::Rgba);
            assert_eq!(output.bit_depth, png::BitDepth::Eight);
            ApngFrame {
                size: (output.width, output.height),
                delay: (control.delay_num, control.delay_den),
                pixels: buffer[..output.buffer_size()].to_vec(),
            }
        })
        .collect();
    (animation.num_plays, frames)
}
