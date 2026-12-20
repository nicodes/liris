pub mod transcript;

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

pub const PULSE_FRAMES: usize = 12_000;

pub fn pulse_wav(channels: u16, sample_rate: u32) -> Vec<u8> {
    pcm16_wave(channels, sample_rate, |frame| {
        let phase = (std::f64::consts::TAU * f64::from(frame) / 96.0).cos();
        [
            (8192.0 * phase).round() as i16,
            (-4096.0 * phase).round() as i16,
        ]
    })
}

pub const FADE_SAMPLE: [i16; 2] = [24_000, -16_000];

pub fn constant_stereo_wav() -> Vec<u8> {
    pcm16_wave(2, 48_000, |_| FADE_SAMPLE)
}

fn pcm16_wave(channels: u16, sample_rate: u32, sample: impl Fn(u32) -> [i16; 2]) -> Vec<u8> {
    let frames = PULSE_FRAMES as u32;
    let align = channels * 2;
    let data_size = frames * u32::from(align);
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(data_size + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * u32::from(align)).to_le_bytes());
    wav.extend_from_slice(&align.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());
    for frame in 0..frames {
        for channel in &sample(frame)[..usize::from(channels)] {
            wav.extend_from_slice(&channel.to_le_bytes());
        }
    }
    wav
}

pub fn decode_pcm16(wav: &[u8]) -> (u16, u32, Vec<i16>) {
    let u16_at = |index| u16::from_le_bytes(wav[index..index + 2].try_into().unwrap());
    let u32_at = |index| u32::from_le_bytes(wav[index..index + 4].try_into().unwrap());
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(u32_at(4) as usize + 8, wav.len());
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(u32_at(16), 16);
    assert_eq!(u16_at(20), 1);
    assert_eq!(u16_at(34), 16);
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(u32_at(40) as usize + 44, wav.len());
    let samples = wav[44..]
        .chunks_exact(2)
        .map(|bytes| i16::from_le_bytes(bytes.try_into().unwrap()))
        .collect();
    (u16_at(22), u32_at(24), samples)
}

pub const TRIANGLE_OBJ: &[u8] = b"o Peak\nv 0 0 0\nv 2 0 0\nv 0 2 0\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nusemtl Stone\nf 1/1/1 2/2/1 3/3/1\n";

pub fn depth_wav(depth: &str, samples: [f32; 2]) -> Vec<u8> {
    let (format, bits) = if depth == "24" {
        (1_u16, 24_u16)
    } else {
        (3, 32)
    };
    let block = bits / 8 * 2;
    let frames = 32_u32;
    let length = frames * u32::from(block);
    let fact_bytes = if format == 3 { 12 } else { 0 };
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + fact_bytes + length).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&format.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&48_000_u32.to_le_bytes());
    wav.extend_from_slice(&(48_000 * u32::from(block)).to_le_bytes());
    wav.extend_from_slice(&block.to_le_bytes());
    wav.extend_from_slice(&bits.to_le_bytes());
    if format == 3 {
        wav.extend_from_slice(b"fact");
        wav.extend_from_slice(&4_u32.to_le_bytes());
        wav.extend_from_slice(&frames.to_le_bytes());
    }
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&length.to_le_bytes());
    for _ in 0..frames {
        for sample in samples {
            if depth == "24" {
                wav.extend_from_slice(&((sample * 8_388_608.0) as i32).to_le_bytes()[..3]);
            } else {
                wav.extend_from_slice(&sample.to_le_bytes());
            }
        }
    }
    wav
}

pub struct DecodedDepthWav<'a> {
    pub format: u16,
    pub bits: u16,
    pub frames: u32,
    pub fact_frames: Option<u32>,
    pub samples: &'a [u8],
}

pub fn decode_depth_wav(wav: &[u8]) -> DecodedDepthWav<'_> {
    let u16_at = |offset| u16::from_le_bytes(wav[offset..offset + 2].try_into().unwrap());
    let u32_at = |offset| u32::from_le_bytes(wav[offset..offset + 4].try_into().unwrap());
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(u32_at(4) as usize + 8, wav.len());
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(u32_at(16), 16);
    let format = u16_at(20);
    let bits = u16_at(34);
    assert_eq!(u16_at(22), 2);
    assert_eq!(u32_at(24), 48_000);
    let block = u16_at(32);
    assert_eq!(block, bits / 4);
    let (data, fact_frames) = if format == 3 {
        assert_eq!(&wav[36..40], b"fact");
        assert_eq!(u32_at(40), 4);
        (48, Some(u32_at(44)))
    } else {
        (36, None)
    };
    assert_eq!(&wav[data..data + 4], b"data");
    let samples = &wav[data + 8..];
    assert_eq!(u32_at(data + 4) as usize, samples.len());
    assert_eq!(samples.len() % usize::from(block), 0);
    DecodedDepthWav {
        format,
        bits,
        frames: (samples.len() / usize::from(block)) as u32,
        fact_frames,
        samples,
    }
}

pub struct GifFrame {
    pub size: (u16, u16),
    pub delay: u16,
    pub pixels: Vec<u8>,
}

pub fn read_gif(data: &[u8]) -> (gif::Repeat, Vec<GifFrame>) {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut reader = options.read_info(std::io::Cursor::new(data)).unwrap();
    let mut frames = Vec::new();
    while let Some(frame) = reader.read_next_frame().unwrap() {
        assert_eq!((frame.left, frame.top), (0, 0));
        frames.push(GifFrame {
            size: (frame.width, frame.height),
            delay: frame.delay,
            pixels: frame.buffer.to_vec(),
        });
    }
    (reader.repeat(), frames)
}

/// Original baseline grayscale JPEG. A single zero DCT block decodes to solid midgray.
pub fn photo_jpeg(orientation: u8) -> Vec<u8> {
    fn segment(jpeg: &mut Vec<u8>, marker: u8, data: &[u8]) {
        jpeg.extend([0xff, marker]);
        jpeg.extend(u16::try_from(data.len() + 2).unwrap().to_be_bytes());
        jpeg.extend(data);
    }

    let mut jpeg = vec![0xff, 0xd8];
    segment(
        &mut jpeg,
        0xe1,
        &[
            b'E',
            b'x',
            b'i',
            b'f',
            0,
            0,
            b'I',
            b'I',
            42,
            0,
            8,
            0,
            0,
            0,
            1,
            0,
            0x12,
            1,
            3,
            0,
            1,
            0,
            0,
            0,
            orientation,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    let mut quantization = [1; 65];
    quantization[0] = 0;
    segment(&mut jpeg, 0xdb, &quantization);
    segment(&mut jpeg, 0xc0, &[8, 0, 2, 0, 3, 1, 1, 0x11, 0]);
    for table in [0x00, 0x10] {
        let mut huffman = [0; 18];
        huffman[0] = table;
        huffman[1] = 1;
        segment(&mut jpeg, 0xc4, &huffman);
    }
    segment(&mut jpeg, 0xda, &[1, 1, 0, 0, 63, 0]);
    jpeg.extend([0x3f, 0xff, 0xd9]);
    jpeg
}

pub fn clone_png_row(colors: &[[u8; 4]]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, colors.len().try_into().unwrap(), 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(colors.as_flattened()).unwrap();
    writer.finish().unwrap();
    bytes
}

pub mod synthetic_font;
pub use synthetic_font::synthetic_ttf;

pub fn mov_tracks(bytes: &[u8]) -> Vec<([u8; 4], [u8; 4])> {
    fn boxes(mut bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
        std::iter::from_fn(move || {
            if bytes.is_empty() {
                return None;
            }
            let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert!(size >= 8 && size <= bytes.len(), "invalid MOV box");
            let kind = bytes[4..8].try_into().unwrap();
            let body = &bytes[8..size];
            bytes = &bytes[size..];
            Some((kind, body))
        })
    }
    fn child<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
        boxes(bytes).find(|(name, _)| name == kind).unwrap().1
    }
    assert_eq!(&child(bytes, b"ftyp")[..4], b"qt  ");
    let moov = child(bytes, b"moov");
    boxes(moov)
        .filter(|(kind, _)| kind == b"trak")
        .map(|(_, track)| {
            let media = child(track, b"mdia");
            let handler = child(media, b"hdlr")[8..12].try_into().unwrap();
            let description = child(child(child(media, b"minf"), b"stbl"), b"stsd");
            let codec = description[12..16].try_into().unwrap();
            (handler, codec)
        })
        .collect()
}

pub fn heal_png(with_blemish: bool) -> Vec<u8> {
    let mut data = if with_blemish {
        [160, 160, 160, 255]
    } else {
        [50, 50, 50, 255]
    }
    .repeat(40 * 40);
    if with_blemish {
        let sample = (20 * 40 + 20) * 4;
        data[sample..sample + 4].copy_from_slice(&[30, 30, 30, 255]);
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 40, 40);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    bytes
}

pub fn tiny_linear_dng() -> Vec<u8> {
    let words = |values: &[u16]| {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let longs = |values: &[u32]| {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let fields = [
        (256u16, 3u16, 1u32, words(&[2])),
        (257, 3, 1, words(&[2])),
        (258, 3, 3, words(&[16; 3])),
        (259, 3, 1, words(&[1])),
        (262, 3, 1, words(&[34892])),
        (273, 4, 1, longs(&[0])),
        (277, 3, 1, words(&[3])),
        (278, 4, 1, longs(&[2])),
        (279, 4, 1, longs(&[24])),
        (50706, 1, 4, vec![1, 4, 0, 0]),
        (50714, 3, 3, words(&[100; 3])),
        (50717, 3, 3, words(&[10100; 3])),
        (
            50721,
            10,
            9,
            longs(&[1, 1, 0, 1, 0, 1, 0, 1, 1, 1, 0, 1, 0, 1, 0, 1, 1, 1]),
        ),
        (50728, 5, 3, longs(&[1; 6])),
    ];
    let mut bytes = b"II".to_vec();
    bytes.extend(words(&[42]));
    bytes.extend(longs(&[8]));
    bytes.extend(words(&[fields.len() as u16]));
    bytes.resize(14 + fields.len() * 12, 0);
    let mut strip_offset = 0;
    for (index, (tag, kind, count, data)) in fields.into_iter().enumerate() {
        let entry = 10 + index * 12;
        bytes[entry..entry + 4].copy_from_slice(&words(&[tag, kind]));
        bytes[entry + 4..entry + 8].copy_from_slice(&longs(&[count]));
        if tag == 273 {
            strip_offset = entry + 8;
        }
        if data.len() <= 4 {
            bytes[entry + 8..entry + 8 + data.len()].copy_from_slice(&data);
        } else {
            let offset = bytes.len() as u32;
            bytes[entry + 8..entry + 12].copy_from_slice(&longs(&[offset]));
            bytes.extend(data);
        }
    }
    let pixels = bytes.len() as u32;
    bytes[strip_offset..strip_offset + 4].copy_from_slice(&longs(&[pixels]));
    bytes.extend(words(&[1900; 12]));
    bytes
}

#[allow(dead_code)]
pub mod idml;

#[allow(dead_code)]
pub mod aaf;
pub mod workbook_fixture;

pub fn sketch_design_fixture() -> Vec<u8> {
    use serde_json::json;
    use std::io::Write;
    let page = "aadc1103-67ad-4fe5-988a-b262a49fd21b";
    let archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut output = archive;
    let frame = |x, y, w, h| json!({"_class":"rect","x":x,"y":y,"width":w,"height":h});
    for (path, body) in [
        ("meta.json".into(), json!({"version":136})),
        (
            "document.json".into(),
            json!({"_class":"document","name":"Signal desk","pages":[{"_ref":format!("pages/{page}")}]}),
        ),
        (
            format!("pages/{page}.json"),
            json!({"_class":"page","name":"Signal desk","do_objectID":page,"layers":[{
                "_class":"artboard","do_objectID":"9933bb0c-1232-4b5e-aec9-a474c277298c","name":"Badge review","frame":frame(20,18,144,90),
                "layers":[{
                    "_class":"rectangle","do_objectID":"62581725-461e-4821-b715-5ab24eda29ec","name":"Badge","frame":frame(6,9,42,26),
                    "style":{"fills":[{"isEnabled":true,"fillType":0,"color":{"red":0.2,"green":0.4,"blue":0.6,"alpha":1.0}}]}
                },{
                    "_class":"symbolInstance","do_objectID":"326dcc0c-cbf0-4ef5-b38c-e00da1605200","name":"Detached symbol","frame":frame(70,10,12,12)
                }]
            }]}),
        ),
    ] {
        output
            .start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        output
            .write_all(&serde_json::to_vec(&body).unwrap())
            .unwrap();
    }
    output.finish().unwrap().into_inner()
}

pub fn extension_manifest() -> serde_json::Value {
    serde_json::json!({
        "version":1,"id":"coastal","name":"Coastal marks","release":"1.0",
        "permissions":["edit-artwork"],
        "commands":{"decorate":{"label":"Decorate mark","parameters":{
            "ink":{"type":"color","default":"#125678"},
            "caption":{"type":"text","default":"Coastal mark"},
            "place_x":{"type":"number","default":18},
            "show":{"type":"boolean","default":true}
        },"steps":[
            {"op":"set","id":"subject","fill":{"$input":"ink"},"name":{"$input":"caption"},"visible":{"$input":"show"}},
            {"op":"duplicate","id":"subject","new_id":"badge"},
            {"op":"move","id":"badge","x":{"$input":"place_x"},"y":9}
        ]}}
    })
}

pub fn density_png(density: Option<png::PixelDimensions>, depth: png::BitDepth) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 8, 6);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(depth);
        encoder.set_pixel_dims(density);
        let mut writer = encoder.write_header().unwrap();
        let pixels = (0..6)
            .flat_map(|y| (0..8).flat_map(move |x| [x * 21, y * 34, (x + y) * 12, 255]))
            .collect::<Vec<u8>>();
        if depth == png::BitDepth::Sixteen {
            let sixteen = pixels
                .iter()
                .flat_map(|&value| [value, value])
                .collect::<Vec<_>>();
            writer.write_image_data(&sixteen).unwrap();
        } else {
            writer.write_image_data(&pixels).unwrap();
        }
        writer.finish().unwrap();
    }
    bytes
}
