use std::{collections::BTreeMap, io::Cursor, path::Path};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use roxmltree::{Document as Xml, Node};
use serde::Serialize;

use super::IDML_MAX_BYTES;

const SIGNATURE: &[u8] = b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1d";
const HEADER_BYTES: usize = 37;
const PAGE_BYTES: usize = 4096;
const OBJECT_BYTES: usize = 32;
const MAX_PREVIEW_PAGES: usize = 16;
const OBJECT_HEADER: &[u8] = b"\xde\x39\x39\x79\x51\x88\x4b\x6c\x8e\x63\xee\xf8\xae\xe0\xdd\x38";
const OBJECT_TRAILER: &[u8] = b"\xfd\xce\xdb\x70\xf7\x86\x4b\x4f\xa4\xd3\xc7\x28\xb3\x41\x71\x06";
const PACKET_BEGIN: &[u8] = b"<?xpacket begin";
const XMP_LIMIT: usize = 2 * 1024 * 1024;
const IMAGE_LIMIT: usize = 1024 * 1024;
const IMAGE_DIMENSION: u32 = 1024;
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XMP_PAGE: &str = "http://ns.adobe.com/xap/1.0/t/pg/";
const XMP_IMAGE: &str = "http://ns.adobe.com/xap/1.0/g/img/";

#[derive(Debug, Serialize)]
pub struct InDesignInspection {
    pub bytes: usize,
    pub title: Option<String>,
    pub creator_tool: Option<String>,
    pub preview: Option<InDesignPreview>,
    pub preview_page: Option<u32>,
    pub preview_pages: Vec<InDesignPreviewPage>,
    pub document_preview: bool,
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

#[derive(Debug, Serialize)]
pub struct InDesignPreviewPage {
    pub page: u32,
    pub width: u32,
    pub height: u32,
}

impl InDesignPreview {
    pub fn png_bytes(&self) -> Result<Vec<u8>, String> {
        STANDARD
            .decode(&self.data)
            .map_err(|_| "invalid InDesign preview data".into())
    }

    pub fn write_png(&self, path: &Path) -> Result<usize, String> {
        let bytes = self.png_bytes()?;
        crate::project::store(path, &bytes, false).map_err(|error| error.to_string())?;
        Ok(bytes.len())
    }
}

struct DecodedThumbnail {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl DecodedThumbnail {
    fn encode(self) -> Result<InDesignPreview, String> {
        let png = crate::png_render::encode_png(self.width, self.height, self.pixels)?;
        Ok(InDesignPreview {
            width: self.width,
            height: self.height,
            media_type: "image/png",
            data: STANDARD.encode(png),
        })
    }
}

/// Recognizes the native InDesign signature without validating the proprietary object directory.
pub fn is_indesign_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(SIGNATURE)
}

/// Reads bounded document metadata and the default preview from an InDesign binary.
pub fn inspect_indesign(bytes: &[u8]) -> Result<InDesignInspection, String> {
    inspect_indesign_page(bytes, None)
}

/// Retrieves one numbered page preview and lists available pages. A missing page
/// is an error so a placement can never silently substitute another image.
pub fn inspect_indesign_page(
    bytes: &[u8],
    page: Option<u32>,
) -> Result<InDesignInspection, String> {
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
    let structured = bytes.get(16..24) == Some(b"DOCUMENT");
    if !structured && !matches!(bytes[24], 1 | 2) {
        return Err(
            "the InDesign file has an unsupported byte order. Export IDML from InDesign.".into(),
        );
    }
    let mut report = InDesignInspection {
        bytes: bytes.len(),
        title: None,
        creator_tool: None,
        preview: None,
        preview_page: None,
        preview_pages: Vec::new(),
        document_preview: false,
        editable: false,
        warnings: vec![
            "Binary inspection reads document metadata and embedded raster previews. Export IDML from InDesign to edit the layout.",
        ],
    };
    let missing_page = || {
        format!(
            "InDesign file has no supported embedded preview for page {}",
            page.unwrap_or_default()
        )
    };
    let document_packet = if structured {
        contiguous_metadata(bytes)
    } else {
        // Retain bounded packet recovery for legacy carriers with no document master.
        Ok(metadata_packet(bytes))
    };
    let packet = match document_packet {
        Ok(Some(packet)) => packet,
        Ok(None) => {
            if page.is_some() {
                return Err(missing_page());
            }
            report
                .warnings
                .push("No supported embedded XMP metadata packet was found.");
            return Ok(report);
        }
        Err(warning) => {
            if page.is_some() {
                return Err(missing_page());
            }
            report.warnings.push(warning);
            return Ok(report);
        }
    };
    let Ok(xml) = Xml::parse(packet) else {
        if page.is_some() {
            return Err(missing_page());
        }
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
        if page.is_some() {
            return Err(missing_page());
        }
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
    let document_preview = root
        .descendants()
        .find(|node| node.has_tag_name((XMP, "Thumbnails")))
        .and_then(|thumbnails| {
            thumbnails
                .descendants()
                .filter(|node| node.has_tag_name((RDF, "li")))
                .take(4)
                .find_map(|node| thumbnail(node).ok())
        });
    report.document_preview = document_preview.is_some();
    let (preview_pages, selected) = page_previews(root, page, document_preview.is_none());
    report.preview_pages = preview_pages;
    let preview = if let Some((number, image)) = selected {
        report.preview_page = Some(number);
        Some(image)
    } else if page.is_some() {
        return Err(missing_page());
    } else {
        document_preview
    };
    report.preview = preview.map(DecodedThumbnail::encode).transpose()?;
    if report.preview.is_none() {
        report
            .warnings
            .push("No supported embedded JPEG or PNG preview was found.");
    }
    Ok(report)
}

fn page_previews(
    root: Node<'_, '_>,
    requested: Option<u32>,
    default_to_page: bool,
) -> (Vec<InDesignPreviewPage>, Option<(u32, DecodedThumbnail)>) {
    let mut pages = BTreeMap::new();
    let mut selected = None;
    let Some(sequence) = root
        .descendants()
        .find(|node| node.has_tag_name((XMP, "PageInfo")))
        .and_then(|info| info.children().find(|node| node.has_tag_name((RDF, "Seq"))))
    else {
        return (Vec::new(), None);
    };
    for item in sequence
        .children()
        .filter(|node| node.has_tag_name((RDF, "li")))
        .take(MAX_PREVIEW_PAGES)
    {
        let Some(page) = property(item, XMP_PAGE, "PageNumber")
            .and_then(|number| number.trim().parse::<u32>().ok())
            .filter(|page| *page > 0)
        else {
            continue;
        };
        if pages.contains_key(&page) {
            continue;
        }
        let Ok(image) = thumbnail(item) else {
            continue;
        };
        pages.insert(
            page,
            InDesignPreviewPage {
                page,
                width: image.width,
                height: image.height,
            },
        );
        let use_page = requested.map_or_else(
            || default_to_page && selected.as_ref().is_none_or(|(number, _)| page < *number),
            |requested| requested == page,
        );
        if use_page {
            selected = Some((page, image));
        }
    }
    (pages.into_values().collect(), selected)
}

// Adobe XMP Specification Part 3, section 2.4.2. This structure locates
// document metadata without scanning stale pages or linked graphics.
fn contiguous_metadata(bytes: &[u8]) -> Result<Option<&str>, &'static str> {
    const BAD_MASTER: &str = "The InDesign database master pages are incomplete or invalid.";
    const BAD_OBJECT: &str = "The InDesign embedded metadata object is incomplete or invalid.";
    fn master(page: &[u8]) -> Option<(u64, usize, u8)> {
        if !page.starts_with(SIGNATURE) || page.get(16..24)? != b"DOCUMENT" {
            return None;
        }
        let endian = *page.get(24)?;
        let sequence = u64::from_le_bytes(page.get(264..272)?.try_into().ok()?);
        let count = u32::from_le_bytes(page.get(280..284)?.try_into().ok()?);
        let offset = usize::try_from(count).ok()?.checked_mul(PAGE_BYTES)?;
        Some((sequence, offset, endian))
    }
    if bytes.len() < 2 * PAGE_BYTES || !bytes.len().is_multiple_of(PAGE_BYTES) {
        return Err(BAD_MASTER);
    }
    let first = master(&bytes[..PAGE_BYTES]).ok_or(BAD_MASTER)?;
    let second = master(&bytes[PAGE_BYTES..2 * PAGE_BYTES]).ok_or(BAD_MASTER)?;
    let (_, offset, endian) = if first.0 >= second.0 { first } else { second };
    if offset < 2 * PAGE_BYTES || offset > bytes.len() || !matches!(endian, 1 | 2) {
        return Err(BAD_MASTER);
    }
    let mut objects = &bytes[offset..];
    let mut packet = None;
    while !objects.is_empty() {
        if !objects.starts_with(OBJECT_HEADER) {
            return if objects.iter().all(|byte| *byte == 0) {
                Ok(packet)
            } else {
                Err(BAD_OBJECT)
            };
        }
        let header = objects.get(..OBJECT_BYTES).ok_or(BAD_OBJECT)?;
        let length = u32::from_le_bytes(header[24..28].try_into().expect("object length field"));
        let trailer_start = OBJECT_BYTES
            .checked_add(length as usize)
            .ok_or(BAD_OBJECT)?;
        let trailer_end = trailer_start.checked_add(OBJECT_BYTES).ok_or(BAD_OBJECT)?;
        let trailer = objects.get(trailer_start..trailer_end).ok_or(BAD_OBJECT)?;
        if !trailer.starts_with(OBJECT_TRAILER) || trailer[16..] != header[16..] {
            return Err(BAD_OBJECT);
        }
        let body = &objects[OBJECT_BYTES..trailer_start];
        objects = &objects[trailer_end..];
        let Some((prefix, payload)) = body.split_at_checked(4) else {
            continue;
        };
        if !payload.starts_with(PACKET_BEGIN) {
            continue;
        }
        let prefix = prefix.try_into().expect("XMP length field");
        let length = if endian == 1 {
            u32::from_le_bytes(prefix)
        } else {
            u32::from_be_bytes(prefix)
        };
        if payload.len() != length as usize || payload.len() > XMP_LIMIT || packet.is_some() {
            return Err(BAD_OBJECT);
        }
        packet = Some(metadata_packet(payload).ok_or(BAD_OBJECT)?);
    }
    Ok(packet)
}

fn metadata_packet(bytes: &[u8]) -> Option<&str> {
    let start = bytes
        .windows(PACKET_BEGIN.len())
        .position(|part| part == PACKET_BEGIN)?;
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

fn thumbnail(node: Node<'_, '_>) -> Result<DecodedThumbnail, String> {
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
    Ok(DecodedThumbnail {
        width,
        height,
        pixels,
    })
}
