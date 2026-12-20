use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read},
};

use roxmltree::{Document, Node, ParsingOptions};
use zip::{CompressionMethod, ZipArchive};

use super::{
    super::{MAX_XML_BYTES, OFFICE_MEDIA_REL, PACKAGE_RELS, PowerPointFormat, RELATIONS},
    PPTX_IMPORT_MAX_BYTES,
};
use crate::docs::slides::playback::av::{MAX_DECK_BYTES, SLIDE_AV_MAX_BYTES};

const MAX_ENTRIES: usize = 4096;
const MAX_RELATIONSHIPS: usize = 32_768;
const MAX_XML_PART: usize = 2 * 1024 * 1024;
const TYPES: &str = "[Content_Types].xml";
const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";

pub(super) struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    pub(super) main: String,
    pub(super) relationships: HashMap<String, Relations>,
}

#[derive(Default)]
pub(super) struct Relations(HashMap<String, Link>, HashMap<String, String>);

struct Link {
    kind: String,
    path: String,
}

impl Relations {
    pub(super) fn web(&self, id: &str) -> Result<&str, String> {
        self.1
            .get(id)
            .map(String::as_str)
            .ok_or_else(|| format!("Missing PowerPoint web link relationship {id:?}"))
    }

    pub(super) fn get(&self, id: &str, kind: &str) -> Result<&str, String> {
        self.0
            .get(id)
            .filter(|link| link.kind == kind)
            .map(|link| link.path.as_str())
            .ok_or_else(|| format!("missing PPTX {kind} relationship {id:?}"))
    }

    pub(super) fn one(&self, kind: &str) -> Result<Option<&str>, String> {
        let mut links = self.0.values().filter(|link| link.kind == kind);
        let first = links.next().map(|link| link.path.as_str());
        if links.next().is_some() {
            return Err(format!("ambiguous PPTX {kind} relationship"));
        }
        Ok(first)
    }

    pub(super) fn has_path(&self, kind: &str, path: &str) -> bool {
        self.0
            .values()
            .any(|link| link.kind == kind && link.path == path)
    }

    pub(super) fn count(&self, kind: &str) -> usize {
        self.0.values().filter(|link| link.kind == kind).count()
    }
}

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > PPTX_IMPORT_MAX_BYTES {
            return Err("PPTX exceeds the 32 MiB input limit".into());
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if archive.len() > MAX_ENTRIES {
            return Err(format!("PPTX exceeds {MAX_ENTRIES} ZIP entries"));
        }
        archive.validate_header_consistency().map_err(zip_error)?;
        let mut paths = HashSet::new();
        let mut names = HashSet::new();
        let mut rels = Vec::new();
        let mut xml_bytes = 0_u64;
        let mut binary_bytes = 0_u64;
        let mut av_bytes = 0_u64;
        for index in 0..archive.len() {
            let part = archive.by_index_raw(index).map_err(zip_error)?;
            let name = part.name().map_err(zip_error)?;
            let clean = name.strip_suffix('/').unwrap_or(&name);
            if part.name_raw() != name.as_bytes()
                || !clean.split('/').all(valid_component)
                || !names.insert(clean.to_ascii_lowercase())
            {
                return Err(format!("unsafe or ambiguous PPTX package path {name:?}"));
            }
            if part.encrypted()
                || part.is_symlink()
                || !matches!(
                    part.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
            {
                return Err(format!("unsupported PPTX ZIP entry {name:?}"));
            }
            if part.is_dir() {
                if part.size() != 0 {
                    return Err("PPTX ZIP directory contains data".into());
                }
                continue;
            }
            let image = media_path(clean);
            let av = av_mime(clean).is_some();
            let chart = chart_path(clean);
            let workbook = workbook_path(clean);
            let related_chart = clean
                .strip_prefix("ppt/charts/_rels/")
                .is_some_and(|name| !name.contains('/') && name.ends_with(".xml.rels"));
            if !(image
                || av
                || chart
                || workbook
                || related_chart
                || is_thumbnail(clean)
                || ((name.ends_with(".xml") || name.ends_with(".rels"))
                    && !clean.split('/').any(|part| {
                        matches!(
                            part.to_ascii_lowercase().as_str(),
                            "media"
                                | "embeddings"
                                | "activex"
                                | "charts"
                                | "customxml"
                                | "diagrams"
                                | "comments"
                        )
                    })))
            {
                return Err(format!("unsupported PPTX package part {name:?}"));
            }
            let (budget, used) = if av {
                (MAX_DECK_BYTES, &mut av_bytes)
            } else if image || workbook {
                (16 * 1024 * 1024, &mut binary_bytes)
            } else {
                (MAX_XML_BYTES, &mut xml_bytes)
            };
            *used = used.checked_add(part.size()).ok_or("oversized PPTX ZIP")?;
            let limit = if av {
                SLIDE_AV_MAX_BYTES
            } else if image {
                crate::docs::SLIDE_PICTURE_MAX_BYTES
            } else {
                MAX_XML_PART
            };
            if *used > budget as u64 || part.size() > limit as u64 {
                return Err("PPTX import exceeds its expanded part limit".into());
            }
            if name.ends_with(".rels") {
                rels.push(name.to_string());
            }
            paths.insert(name.into_owned());
        }
        let mut package = Self {
            archive,
            main: String::new(),
            relationships: HashMap::new(),
        };
        let types = package.read(TYPES)?;
        let types = parse_xml(&types)?;
        let root = types.root_element();
        if !root.has_tag_name((TYPES_NS, "Types")) {
            return Err("invalid PPTX content types manifest".into());
        }
        let mut overrides = HashMap::new();
        let mut defaults = HashMap::new();
        for node in root.children().filter(Node::is_element) {
            let mime = attribute(node, "ContentType")?;
            if mime.to_ascii_lowercase().contains("macroenabled")
                || mime.to_ascii_lowercase().contains("vbaproject")
            {
                return Err("macro-enabled presentations are unsupported".into());
            }
            if node.has_tag_name((TYPES_NS, "Override")) {
                let path = attribute(node, "PartName")?
                    .strip_prefix('/')
                    .ok_or("invalid PPTX content type path")?;
                if !paths.contains(path) || overrides.insert(path, mime).is_some() {
                    return Err(format!(
                        "missing or duplicate PPTX content type path {path:?}"
                    ));
                }
            } else if node.has_tag_name((TYPES_NS, "Default")) {
                let extension = attribute(node, "Extension")?.to_ascii_lowercase();
                if defaults.insert(extension, mime).is_some() {
                    return Err("duplicate PPTX content type default".into());
                }
            } else {
                return Err("unknown PPTX content type element".into());
            }
        }
        for path in &paths {
            let extension = path
                .rsplit_once('.')
                .map_or("", |(_, extension)| extension)
                .to_ascii_lowercase();
            let expected = if let Some(av) = av_mime(path) {
                Some(av)
            } else if media_path(path) {
                Some(if extension == "png" {
                    "image/png"
                } else {
                    "image/jpeg"
                })
            } else if chart_path(path) {
                Some("application/vnd.openxmlformats-officedocument.drawingml.chart+xml")
            } else if workbook_path(path) {
                Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
            } else {
                None
            };
            let actual = overrides
                .get(path.as_str())
                .copied()
                .or_else(|| defaults.get(&extension).copied());
            let wav_alias = expected == Some("audio/wav")
                && matches!(actual, Some("audio/x-wav" | "audio/wave"));
            if expected.is_some() && expected != actual && !wav_alias {
                return Err(format!(
                    "unsupported or missing PPTX content type for {path:?}"
                ));
            }
        }
        let mut remaining = MAX_RELATIONSHIPS;
        for path in rels {
            let part = package.read(&path)?;
            let owner = relationship_owner(&path)?;
            if (!owner.is_empty() && !paths.contains(&owner))
                || package.relationships.contains_key(&owner)
            {
                return Err(format!(
                    "unknown or duplicate PPTX relationship owner {owner:?}"
                ));
            }
            package.relationships.insert(
                owner.clone(),
                read_relations(&owner, &part, &paths, &mut remaining)?,
            );
        }
        let main = package
            .relations("")?
            .one("officeDocument")?
            .ok_or("missing PPTX presentation entry point")?;
        if ![
            PowerPointFormat::Presentation,
            PowerPointFormat::Template,
            PowerPointFormat::Show,
        ]
        .into_iter()
        .any(|kind| overrides.get(main).copied() == Some(kind.mime().as_str()))
        {
            return Err("PowerPoint file has an unsupported presentation, template or slideshow content type".into());
        }
        package.main = main.to_owned();
        Ok(package)
    }

    pub(super) fn relations(&self, path: &str) -> Result<&Relations, String> {
        self.relationships
            .get(path)
            .ok_or_else(|| format!("missing PPTX relationships for {path:?}"))
    }

    pub(super) fn read(&mut self, path: &str) -> Result<String, String> {
        let data = self.read_bytes(path, MAX_XML_PART)?;
        String::from_utf8(data).map_err(|_| format!("PPTX part {path:?} must be UTF-8 XML"))
    }

    pub(super) fn image(&mut self, path: &str) -> Result<Vec<u8>, String> {
        if !media_path(path) {
            return Err("unsupported PPTX image path".into());
        }
        self.read_bytes(path, crate::docs::SLIDE_PICTURE_MAX_BYTES)
    }

    pub(super) fn clip(&mut self, path: &str, mime: &str) -> Result<Vec<u8>, String> {
        if av_mime(path) != Some(mime) {
            return Err("PowerPoint clip does not match its media relationship".into());
        }
        self.read_bytes(path, SLIDE_AV_MAX_BYTES)
    }

    fn read_bytes(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let part = self
            .archive
            .by_name(path)
            .map_err(|error| format!("cannot read PPTX part {path:?}: {error}"))?;
        let declared = part.size();
        let mut data = Vec::new();
        part.take(limit as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|error| format!("invalid PPTX part {path:?}: {error}"))?;
        if data.len() as u64 != declared || data.len() > limit {
            return Err(format!("PPTX part {path:?} has an invalid expanded size"));
        }
        Ok(data)
    }

    pub(super) fn requires_editable_import(&mut self) -> Result<bool, String> {
        let root = self.relations(&self.main)?;
        let parts: Vec<_> = root
            .0
            .values()
            .filter(|link| link.kind == "slide")
            .map(|link| link.path.clone())
            .collect();
        for path in parts {
            let source = self.read(&path)?;
            let xml = parse_xml(&source)?;
            if xml.root_element().children().any(|node| {
                matches!(
                    node.tag_name().name(),
                    "transition" | "timing" | "AlternateContent"
                )
            }) || xml
                .descendants()
                .any(|node| super::is_p(node, "graphicFrame"))
                || xml
                    .descendants()
                    .filter(|node| super::is_p(*node, "sp"))
                    .any(|node| !node.descendants().any(|child| super::is_p(child, "ph")))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn has_links(&self) -> bool {
        self.relationships.iter().any(|(path, rels)| {
            !rels.1.is_empty() || (slide_part(path) && rels.count("slide") != 0)
        })
    }

    pub(super) fn has_media(&self) -> bool {
        self.relationships.values().any(|rels| {
            ["image", "chart", "audio", "video", "media"]
                .iter()
                .any(|kind| rels.count(kind) != 0)
        })
    }
}

fn media_path(path: &str) -> bool {
    path.strip_prefix("ppt/media/").is_some_and(|name| {
        !name.contains('/')
            && matches!(
                name.rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase())
                    .as_deref(),
                Some("png" | "jpg" | "jpeg")
            )
    })
}

fn av_mime(path: &str) -> Option<&'static str> {
    let name = path
        .strip_prefix("ppt/media/")
        .filter(|name| !name.contains('/'))?;
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "wav" => Some("audio/wav"),
        "webm" => Some("video/webm"),
        _ => None,
    }
}

fn chart_path(path: &str) -> bool {
    path.strip_prefix("ppt/charts/")
        .is_some_and(|name| !name.contains('/') && name.ends_with(".xml"))
}

fn workbook_path(path: &str) -> bool {
    path.strip_prefix("ppt/embeddings/")
        .is_some_and(|name| !name.contains('/') && name.ends_with(".xlsx"))
}

fn supported_media_relationship(kind: &str, owner: &str, path: &str) -> bool {
    let slide = owner
        .strip_prefix("ppt/slides/")
        .is_some_and(|part| !part.contains('/') && part.ends_with(".xml"));
    match kind {
        "image" => slide && media_path(path),
        "audio" => slide && av_mime(path) == Some("audio/wav"),
        "video" => slide && av_mime(path) == Some("video/webm"),
        "media" => slide && av_mime(path).is_some(),
        "chart" => slide && chart_path(path),
        "package" => chart_path(owner) && workbook_path(path),
        _ => false,
    }
}

fn valid_component(component: &str) -> bool {
    !component.is_empty()
        && !matches!(component, "." | "..")
        && component.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'[' | b']')
        })
}

fn relationship_owner(path: &str) -> Result<String, String> {
    if path == "_rels/.rels" {
        return Ok(String::new());
    }
    let Some((parent, file)) = path
        .rsplit_once("/_rels/")
        .or_else(|| path.strip_prefix("_rels/").map(|file| ("", file)))
    else {
        return Err(format!("invalid PPTX relationship part name {path:?}"));
    };
    let file = file
        .strip_suffix(".rels")
        .filter(|file| !file.contains('/'))
        .ok_or("invalid PPTX relationship file name")?;
    Ok(if parent.is_empty() {
        file.to_owned()
    } else {
        format!("{parent}/{file}")
    })
}

fn resolve_target(owner: &str, target: &str) -> Result<String, String> {
    let parent = owner.rsplit_once('/').map_or("", |(parent, _)| parent);
    let (base, target) = target
        .strip_prefix('/')
        .map_or((parent, target), |path| ("", path));
    let mut parts: Vec<_> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in target.split('/') {
        match part {
            ".." if parts.pop().is_some() => {}
            "." => {}
            name if valid_component(name) => parts.push(name),
            _ => return Err(format!("unsafe PPTX relationship target {target:?}")),
        }
    }
    if parts.is_empty() {
        return Err(format!("empty PPTX relationship target {target:?}"));
    }
    Ok(parts.join("/"))
}

fn is_thumbnail(path: &str) -> bool {
    matches!(
        path,
        "docProps/thumbnail.jpeg" | "docProps/thumbnail.jpg" | "docProps/thumbnail.png"
    )
}

fn slide_part(path: &str) -> bool {
    path.strip_prefix("ppt/slides/")
        .is_some_and(|part| !part.contains('/') && part.ends_with(".xml"))
}

fn read_relations(
    owner: &str,
    xml: &str,
    paths: &HashSet<String>,
    remaining: &mut usize,
) -> Result<Relations, String> {
    let doc = parse_xml(xml)?;
    let root = doc.root_element();
    if !root.has_tag_name((PACKAGE_RELS, "Relationships")) {
        return Err("invalid PPTX relationships XML".into());
    }
    let mut relations = Relations::default();
    for node in root.children().filter(Node::is_element) {
        *remaining = remaining
            .checked_sub(1)
            .ok_or("PPTX relationship budget exceeded")?;
        if !node.has_tag_name((PACKAGE_RELS, "Relationship")) {
            return Err("unsupported or external PPTX relationship".into());
        }
        let id = attribute(node, "Id")?;
        let uri = attribute(node, "Type")?;
        let target = attribute(node, "Target")?;
        let kind = uri
            .strip_prefix(RELATIONS)
            .or_else(|| uri.strip_prefix(STRICT_REL))
            .and_then(|name| name.strip_prefix('/'))
            .or_else(|| {
                uri.strip_prefix(PACKAGE_RELS)
                    .and_then(|name| name.strip_prefix("/metadata/"))
            })
            .or_else(|| (uri == OFFICE_MEDIA_REL).then_some("media"))
            .ok_or_else(|| format!("unsupported PPTX relationship {uri:?}"))?;
        if node.attribute("TargetMode") == Some("External")
            && kind == "hyperlink"
            && [RELATIONS, STRICT_REL]
                .iter()
                .any(|base| uri.strip_prefix(base) == Some("/hyperlink"))
            && slide_part(owner)
        {
            use crate::docs::slides::links::{MAX_SLIDE_LINKS, validate_url};
            validate_url(target)?;
            if relations.1.len() == MAX_SLIDE_LINKS
                || id.is_empty()
                || relations.0.contains_key(id)
                || relations.1.insert(id.into(), target.into()).is_some()
            {
                return Err("Duplicate or excessive PowerPoint web link relationships".into());
            }
            continue;
        }
        if !matches!(node.attribute("TargetMode"), None | Some("Internal")) {
            return Err("unsupported or external PPTX relationship".into());
        }
        let path = resolve_target(owner, target)?;
        if kind == "slide"
            && slide_part(owner)
            && (!slide_part(&path)
                || relations.count("slide") >= crate::docs::slides::links::MAX_SLIDE_LINKS)
        {
            return Err("Invalid or excessive internal PowerPoint slide destinations".into());
        }
        if !matches!(
            kind,
            "officeDocument"
                | "core-properties"
                | "extended-properties"
                | "custom-properties"
                | "slideMaster"
                | "slideLayout"
                | "slide"
                | "notesMaster"
                | "notesSlide"
                | "theme"
                | "presProps"
                | "viewProps"
                | "tableStyles"
                | "thumbnail"
        ) && !supported_media_relationship(kind, owner, &path)
            || (kind == "thumbnail" && (!owner.is_empty() || !is_thumbnail(&path)))
            || (kind != "thumbnail" && is_thumbnail(&path))
        {
            return Err(format!("unsupported PPTX relationship {kind:?}"));
        }
        if !paths.contains(&path)
            || id.is_empty()
            || relations.1.contains_key(id)
            || relations
                .0
                .insert(
                    id.to_owned(),
                    Link {
                        kind: kind.into(),
                        path,
                    },
                )
                .is_some()
        {
            return Err(format!(
                "missing target or duplicate PPTX relationship ID {id:?}"
            ));
        }
    }
    Ok(relations)
}

pub(super) fn parse_xml(xml: &str) -> Result<Document<'_>, String> {
    Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit: 300_000,
            ..ParsingOptions::default()
        },
    )
    .map_err(|error| format!("invalid PPTX XML: {error}"))
}

pub(super) fn attribute<'a>(node: Node<'a, '_>, key: &str) -> Result<&'a str, String> {
    node.attribute(key)
        .ok_or_else(|| format!("missing PPTX {key} attribute"))
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("invalid PPTX ZIP: {error}")
}
