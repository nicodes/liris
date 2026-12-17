use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read},
};

use roxmltree::{Document, Node, ParsingOptions};
use zip::{CompressionMethod, ZipArchive};

use super::{
    super::{MAX_XML_BYTES, PACKAGE_RELS, PowerPointFormat, RELATIONS},
    PPTX_IMPORT_MAX_BYTES,
};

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
pub(super) struct Relations(HashMap<String, Link>);

struct Link {
    kind: String,
    path: String,
}

impl Relations {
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
        let mut bytes = 0_u64;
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
            if !(name.ends_with(".xml") || name.ends_with(".rels") || is_thumbnail(clean))
                || clean.split('/').any(|part| {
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
                })
            {
                return Err(format!("unsupported PPTX package part {name:?}"));
            }
            bytes = bytes.checked_add(part.size()).ok_or("oversized PPTX ZIP")?;
            if bytes > MAX_XML_BYTES as u64 || part.size() > MAX_XML_PART as u64 {
                return Err("PPTX import exceeds its expanded XML limit".into());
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
        let mut defaults = HashSet::new();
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
                if !defaults.insert(extension) {
                    return Err("duplicate PPTX content type default".into());
                }
            } else {
                return Err("unknown PPTX content type element".into());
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
        let part = self
            .archive
            .by_name(path)
            .map_err(|error| format!("cannot read PPTX part {path:?}: {error}"))?;
        let declared = part.size();
        let mut data = Vec::new();
        part.take(MAX_XML_PART as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|error| format!("invalid PPTX part {path:?}: {error}"))?;
        if data.len() as u64 != declared || data.len() > MAX_XML_PART {
            return Err(format!("PPTX part {path:?} has an invalid expanded size"));
        }
        String::from_utf8(data).map_err(|_| format!("PPTX part {path:?} must be UTF-8 XML"))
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
        if !node.has_tag_name((PACKAGE_RELS, "Relationship"))
            || !matches!(node.attribute("TargetMode"), None | Some("Internal"))
        {
            return Err("unsupported or external PPTX relationship".into());
        }
        let id = attribute(node, "Id")?;
        let uri = attribute(node, "Type")?;
        let path = resolve_target(owner, attribute(node, "Target")?)?;
        let kind = uri
            .strip_prefix(RELATIONS)
            .or_else(|| uri.strip_prefix(STRICT_REL))
            .and_then(|name| name.strip_prefix('/'))
            .or_else(|| {
                uri.strip_prefix(PACKAGE_RELS)
                    .and_then(|name| name.strip_prefix("/metadata/"))
            })
            .ok_or_else(|| format!("unsupported PPTX relationship {uri:?}"))?;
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
        ) || (kind == "thumbnail" && (!owner.is_empty() || !is_thumbnail(&path)))
            || (kind != "thumbnail" && is_thumbnail(&path))
        {
            return Err(format!("unsupported PPTX relationship {kind:?}"));
        }
        if !paths.contains(&path)
            || id.is_empty()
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
