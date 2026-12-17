use std::io::Cursor;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use roxmltree::{Document as Xml, Node};
use serde::Serialize;

use super::IDML_MAX_BYTES;

const SIGNATURE: &[u8] = b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1d";
const HEADER_BYTES: usize = 37;
const XMP_LIMIT: usize = 2 * 1024 * 1024;
const IMAGE_LIMIT: usize = 1024 * 1024;
const IMAGE_DIMENSION: u32 = 1024;
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XMP_IMAGE: &str = "http://ns.adobe.com/xap/1.0/g/img/";

#[derive(Debug, Serialize)]
pub struct InDesignInspection {
    pub bytes: usize,
    pub title: Option<String>,
    pub creator_tool: Option<String>,
    pub preview: Option<InDesignPreview>,
    pub editable: bool,
    pub warnings: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct InDesignPreview {
    pub width: u32,
    pub height: u32,
    pub media_type: &'static str,
    pub data: String,
}

/// Recognizes the native InDesign signature without validating the proprietary object directory.
pub fn is_indesign_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(SIGNATURE)
}

/// Reads bounded metadata and a declared XMP thumbnail from an InDesign binary.
pub fn inspect_indesign(bytes: &[u8]) -> Result<InDesignInspection, String> {
    if bytes.len() > IDML_MAX_BYTES {
        return Err("InDesign inspection accepts files of at most 16 MiB".into());
    }
    if !is_indesign_binary(bytes) {
        return Err(
            "expected a native INDD or INDT signature. For editable opening choose an IDML export."
                .into(),
        );
    }
    if bytes.len() < HEADER_BYTES {
        return Err(
            "the InDesign header is truncated. Reopen the source in InDesign and export IDML."
                .into(),
        );
    }
    if !matches!(bytes[24], 1 | 2) {
        return Err(
            "the InDesign file has an unsupported byte order. Export IDML from InDesign.".into(),
        );
    }
    let mut report = InDesignInspection {
        bytes: bytes.len(),
        title: None,
        creator_tool: None,
        preview: None,
        editable: false,
        warnings: vec![
            "Binary inspection reads available metadata and its embedded thumbnail. Export IDML from InDesign to open the layout for editing.",
        ],
    };
    let Some(packet) = metadata_packet(bytes) else {
        report
            .warnings
            .push("No supported embedded XMP metadata packet was found.");
        return Ok(report);
    };
    let Ok(xml) = Xml::parse(packet) else {
        report
            .warnings
            .push("The embedded XMP metadata is invalid or unsupported.");
        return Ok(report);
    };
    let root = xml.root_element();
    if !root
        .descendants()
        .any(|node| node.has_tag_name((RDF, "RDF")))
    {
        report
            .warnings
            .push("The embedded metadata lacks an XMP RDF document.");
        return Ok(report);
    }
    report.title = root
        .descendants()
        .find(|node| node.has_tag_name((DC, "title")))
        .and_then(|title| {
            title
                .descendants()
                .find(|node| {
                    node.has_tag_name((RDF, "li"))
                        && node.attribute(("http://www.w3.org/XML/1998/namespace", "lang"))
                            == Some("x-default")
                })
                .or_else(|| {
                    title
                        .descendants()
                        .find(|node| node.has_tag_name((RDF, "li")))
                })
                .and_then(|node| node.text())
                .or_else(|| title.text())
        })
        .and_then(short_text);
    report.creator_tool = property(root, XMP, "CreatorTool").and_then(short_text);
    if let Some(thumbnails) = root
        .descendants()
        .find(|node| node.has_tag_name((XMP, "Thumbnails")))
    {
        report.preview = thumbnails
            .descendants()
            .filter(|node| node.has_tag_name((RDF, "li")))
            .take(4)
            .find_map(|node| thumbnail(node).ok());
    }
    if report.preview.is_none() {
        report.warnings.push("No supported thumbnail was found. The preview reader supports bounded JPEG or PNG in an XMP thumbnail.");
    }
    Ok(report)
}

fn metadata_packet(bytes: &[u8]) -> Option<&str> {
    let start = bytes
        .windows(b"<?xpacket begin".len())
        .position(|part| part == b"<?xpacket begin")?;
    let tail = &bytes[start..bytes.len().min(start.saturating_add(XMP_LIMIT))];
    let end = tail
        .windows(b"<?xpacket end".len())
        .position(|part| part == b"<?xpacket end")?;
    let tail_end = tail[end..].windows(2).position(|part| part == b"?>")?;
    std::str::from_utf8(&tail[..end + tail_end + 2]).ok()
}

fn property<'a>(node: Node<'a, '_>, namespace: &str, name: &str) -> Option<&'a str> {
    node.descendants().find_map(|item| {
        item.attribute((namespace, name)).or_else(|| {
            item.has_tag_name((namespace, name))
                .then(|| item.text())
                .flatten()
        })
    })
}

fn short_text(value: &str) -> Option<String> {
    let cleaned = value
        .trim()
        .chars()
        .filter(|char| !char.is_control())
        .take(256)
        .collect::<String>();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn thumbnail(node: Node<'_, '_>) -> Result<InDesignPreview, String> {
    let format = property(node, XMP_IMAGE, "format").ok_or("missing thumbnail format")?;
    let source = property(node, XMP_IMAGE, "image").ok_or("missing thumbnail")?;
    if source.len() > IMAGE_LIMIT.div_ceil(3) * 4 + 65536 {
        return Err("thumbnail exceeds size budget".into());
    }
    let encoded = source.split_ascii_whitespace().collect::<String>();
    let bytes = STANDARD
        .decode(&encoded)
        .map_err(|_| "invalid base64 thumbnail")?;
    if bytes.len() > IMAGE_LIMIT {
        return Err("thumbnail exceeds size budget".into());
    }
    let bounds = |width, height| {
        if (1..=IMAGE_DIMENSION).contains(&width) && (1..=IMAGE_DIMENSION).contains(&height) {
            Ok(())
        } else {
            Err("thumbnail exceeds the 1024 pixel limit".to_string())
        }
    };
    let (width, height, pixels) =
        if format.eq_ignore_ascii_case("jpeg") || format.eq_ignore_ascii_case("jpg") {
            let reader =
                || image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Jpeg);
            let (width, height) = reader()
                .into_dimensions()
                .map_err(|_| "invalid JPEG thumbnail")?;
            bounds(width, height)?;
            let image = reader()
                .decode()
                .map_err(|_| "cannot decode JPEG thumbnail")?
                .into_rgba8();
            (image.width(), image.height(), image.into_raw())
        } else if format.eq_ignore_ascii_case("png") {
            let reader = png::Decoder::new(Cursor::new(&bytes))
                .read_info()
                .map_err(|_| "invalid PNG thumbnail")?;
            bounds(reader.info().width, reader.info().height)?;
            crate::raster::decode_rgba(&bytes, false)?
        } else {
            return Err("unsupported thumbnail format".into());
        };
    bounds(width, height)?;
    let png = crate::png_render::encode_png(width, height, pixels)?;
    Ok(InDesignPreview {
        width,
        height,
        media_type: "image/png",
        data: STANDARD.encode(png),
    })
}
