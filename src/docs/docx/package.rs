use std::{
    collections::HashSet,
    io::{Cursor, Read, Write},
};

use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::{DOCX_IMPORT_MAX_BYTES, MAIN_PART, XML_HEADER, elements, parse_xml};

const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL_TYPES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const STRICT_REL_TYPES: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/";
const MAIN_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const TYPES_PART: &str = "[Content_Types].xml";
const ROOT_RELS: &str = "_rels/.rels";
const STORY_RELS: &str = "word/_rels/document.xml.rels";
const MAX_ENTRIES: usize = 128;
const MAX_EXPANDED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PACKAGE_XML: usize = 256 * 1024;
const MAX_PACKAGE_NODES: u32 = 8192;

pub(super) const COMMENTS: &str = "word/comments.xml";
pub(super) const COMMENTS_EXTENDED: &str = "word/commentsExtended.xml";
const REVIEW_PARTS: [(&str, &str, &str); 4] = [
    (
        COMMENTS,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
        "comments",
    ),
    (
        COMMENTS_EXTENDED,
        "http://schemas.microsoft.com/office/2011/relationships/commentsExtended",
        "commentsExtended",
    ),
    (
        "word/commentsIds.xml",
        "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds",
        "commentsIds",
    ),
    (
        "word/commentsExtensible.xml",
        "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible",
        "commentsExtensible",
    ),
];
const REVIEW_TYPE_PREFIX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";

pub(super) struct Package<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > DOCX_IMPORT_MAX_BYTES {
            return Err(format!("DOCX import exceeds {DOCX_IMPORT_MAX_BYTES} bytes"));
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if archive.len() > MAX_ENTRIES {
            return Err(format!("DOCX archive exceeds {MAX_ENTRIES} entries"));
        }
        archive.validate_header_consistency().map_err(zip_error)?;
        let mut names = HashSet::new();
        let mut relationships = Vec::new();
        let mut review_parts = HashSet::new();
        let mut expanded = 0_u64;
        for index in 0..archive.len() {
            let part = archive.by_index_raw(index).map_err(zip_error)?;
            let name = part.name().map_err(zip_error)?;
            if part.name_raw() != name.as_bytes() || !valid_path(name.trim_end_matches('/')) {
                return Err(format!("invalid DOCX package part name {name:?}"));
            }
            let lowercase = name.trim_end_matches('/').to_ascii_lowercase();
            if !names.insert(lowercase.clone()) {
                return Err(format!("ambiguous DOCX package part name {name:?}"));
            }
            if part.encrypted() || part.is_symlink() {
                return Err("DOCX cannot contain encrypted or linked ZIP entries".into());
            }
            if !matches!(
                part.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            ) {
                return Err("DOCX archive uses an unsupported compression method".into());
            }
            let review = REVIEW_PARTS.iter().find(|(path, _, _)| *path == name);
            if let Some((path, _, _)) = review {
                if part.is_dir() {
                    return Err("invalid directory in DOCX review parts".into());
                }
                review_parts.insert(*path);
            }
            if lowercase.starts_with("word/media/")
                || lowercase.starts_with("word/embeddings/")
                || lowercase.ends_with(".bin")
                || (review.is_none()
                    && ["comments", "footnotes", "endnotes", "header", "footer"]
                        .iter()
                        .any(|prefix| {
                            lowercase
                                .strip_prefix("word/")
                                .is_some_and(|name| name.starts_with(prefix))
                        }))
            {
                return Err(format!("unsupported DOCX package part {name:?}"));
            }
            expanded = expanded
                .checked_add(part.size())
                .ok_or("invalid DOCX expanded size")?;
            if expanded > MAX_EXPANDED_BYTES {
                return Err("DOCX archive exceeds the expanded size limit".into());
            }
            if lowercase.ends_with(".rels") {
                relationships.push(name.into_owned());
            }
        }

        let mut package = Self(archive);
        let types = package.read(TYPES_PART, MAX_PACKAGE_XML)?;
        let declared_review = verify_main_content_type(&types)?;
        if !relationships.iter().any(|name| name == ROOT_RELS) {
            return Err("DOCX package lacks its root relationships part".into());
        }
        let mut linked_review = HashSet::new();
        for part in relationships {
            let xml = package.read(&part, MAX_PACKAGE_XML)?;
            verify_relationships(&part, &xml, &mut linked_review)?;
        }
        if review_parts != declared_review
            || review_parts != linked_review
            || !review_parts.is_empty() && !review_parts.contains(COMMENTS)
        {
            return Err("DOCX review parts require matching package entries, content types and relationships".into());
        }
        Ok(package)
    }

    pub(super) fn has_part(&self, name: &str) -> bool {
        self.0.index_for_name(name).is_some()
    }

    pub(super) fn read(&mut self, name: &str, limit: usize) -> Result<String, String> {
        let part = self
            .0
            .by_name(name)
            .map_err(|error| format!("cannot read DOCX part {name:?}: {error}"))?;
        let size = part.size();
        if part.is_dir() || size > limit as u64 {
            return Err(format!("invalid or oversized DOCX part {name:?}"));
        }
        let mut text = String::with_capacity(size as usize);
        part.take(limit as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|error| format!("cannot decode DOCX XML part {name:?}: {error}"))?;
        if text.len() as u64 != size || text.len() > limit {
            return Err(format!("invalid expanded size for DOCX part {name:?}"));
        }
        Ok(text)
    }
}

fn valid_path(path: &str) -> bool {
    if path == TYPES_PART {
        return true;
    }
    path.len() <= 512
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        })
}

fn verify_main_content_type(text: &str) -> Result<HashSet<&'static str>, String> {
    let xml = parse_xml(text, MAX_PACKAGE_NODES)?;
    let root = xml.root_element();
    if !root.has_tag_name((TYPES_NS, "Types")) {
        return Err("invalid DOCX content types".into());
    }
    let mut main = false;
    let mut parts = HashSet::new();
    let mut review = HashSet::new();
    for item in elements(root) {
        let item = item?;
        let content_type = item
            .attribute("ContentType")
            .ok_or("missing DOCX content type")?;
        if content_type.contains("macroEnabled") {
            return Err("macro-enabled DOCX packages are unsupported".into());
        }
        if item.has_tag_name((TYPES_NS, "Override")) {
            let part = item
                .attribute("PartName")
                .ok_or("missing DOCX content type part name")?;
            if !parts.insert(part.to_ascii_lowercase()) {
                return Err("ambiguous DOCX content type override".into());
            }
            if part.strip_prefix('/') == Some(MAIN_PART) {
                if content_type != MAIN_TYPE {
                    return Err("unsupported DOCX main story content type".into());
                }
                main = true;
            }
            if let Some((name, _, kind)) = REVIEW_PARTS
                .iter()
                .find(|(name, _, _)| part.strip_prefix('/') == Some(*name))
            {
                if content_type != format!("{REVIEW_TYPE_PREFIX}{kind}+xml") {
                    return Err(format!("unsupported DOCX content type for {part:?}"));
                }
                review.insert(*name);
            }
        } else if !item.has_tag_name((TYPES_NS, "Default")) {
            return Err("unsupported DOCX content type entry".into());
        }
        if super::elements(item).next().transpose()?.is_some() {
            return Err("unexpected DOCX content type content".into());
        }
    }
    if !main {
        return Err("DOCX package lacks a supported main story content type".into());
    }
    Ok(review)
}

fn verify_relationships(
    part: &str,
    text: &str,
    linked_review: &mut HashSet<&'static str>,
) -> Result<(), String> {
    let xml = parse_xml(text, MAX_PACKAGE_NODES)?;
    let root = xml.root_element();
    if !root.has_tag_name((RELS_NS, "Relationships")) {
        return Err("invalid DOCX relationships root".into());
    }
    let mut ids = HashSet::new();
    let mut main = false;
    for item in elements(root) {
        let item = item?;
        if !item.has_tag_name((RELS_NS, "Relationship"))
            || elements(item).next().transpose()?.is_some()
        {
            return Err("invalid DOCX relationship entry".into());
        }
        let id = item
            .attribute("Id")
            .filter(|id| !id.is_empty())
            .ok_or("missing DOCX relationship ID")?;
        if !ids.insert(id) {
            return Err("duplicate DOCX relationship ID".into());
        }
        if !matches!(item.attribute("TargetMode"), None | Some("Internal")) {
            return Err("DOCX external relationships are unsupported".into());
        }
        let target = item
            .attribute("Target")
            .ok_or("missing DOCX relationship target")?;
        let target = target.strip_prefix('/').unwrap_or(target);
        if !valid_path(target) {
            return Err(format!("unsupported DOCX relationship target {target:?}"));
        }
        if let Some((path, _, _)) = REVIEW_PARTS.iter().find(|(_, uri, _)| {
            item.attribute("Type") == Some(*uri)
                || item
                    .attribute("Type")
                    .and_then(|kind| kind.strip_prefix(STRICT_REL_TYPES))
                    == Some("comments")
                    && *uri == REVIEW_PARTS[0].1
        }) {
            if part != STORY_RELS
                || target != *path && Some(target) != path.strip_prefix("word/")
                || !linked_review.insert(*path)
            {
                return Err(format!("invalid DOCX review relationship to {target:?}"));
            }
            continue;
        }
        let relation = item
            .attribute("Type")
            .and_then(|kind| {
                kind.strip_prefix(REL_TYPES)
                    .or_else(|| kind.strip_prefix(STRICT_REL_TYPES))
                    .or_else(|| {
                        kind.strip_prefix(
                            "http://schemas.openxmlformats.org/package/2006/relationships/",
                        )
                    })
            })
            .ok_or("unsupported DOCX relationship type")?;
        match (part, relation) {
            (ROOT_RELS, "officeDocument") if !main && target == MAIN_PART => main = true,
            (
                ROOT_RELS,
                "metadata/core-properties" | "extended-properties" | "custom-properties",
            ) => {}
            (
                STORY_RELS,
                "styles" | "stylesWithEffects" | "settings" | "theme" | "fontTable" | "webSettings"
                | "numbering",
            ) => {}
            _ => {
                return Err(format!(
                    "unsupported DOCX relationship type {relation:?} in {part:?}"
                ));
            }
        }
    }
    if part == ROOT_RELS && !main {
        return Err("DOCX package lacks a supported main story relationship".into());
    }
    Ok(())
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("invalid DOCX ZIP package: {error}")
}

pub(super) fn write_package(
    document: &str,
    styles: &str,
    comments: Option<(&str, &str)>,
) -> Result<Vec<u8>, String> {
    let mut types = format!(
        "{XML_HEADER}<Types xmlns=\"{TYPES_NS}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/{MAIN_PART}\" ContentType=\"{MAIN_TYPE}\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>"
    );
    let root_rels = format!(
        "{XML_HEADER}<Relationships xmlns=\"{RELS_NS}\"><Relationship Id=\"rId1\" Type=\"{REL_TYPES}officeDocument\" Target=\"{MAIN_PART}\"/></Relationships>"
    );
    let mut story_rels = format!(
        "{XML_HEADER}<Relationships xmlns=\"{RELS_NS}\"><Relationship Id=\"rId1\" Type=\"{REL_TYPES}styles\" Target=\"styles.xml\"/></Relationships>"
    );
    if comments.is_some() {
        let ty_end = types.len() - "</Types>".len();
        let rel_end = story_rels.len() - "</Relationships>".len();
        types.truncate(ty_end);
        story_rels.truncate(rel_end);
        for (index, (path, relation, kind)) in REVIEW_PARTS[..2].iter().enumerate() {
            use std::fmt::Write as _;
            let target = path
                .strip_prefix("word/")
                .expect("review part in story directory");
            let _ = write!(
                types,
                "<Override PartName=\"/{path}\" ContentType=\"{REVIEW_TYPE_PREFIX}{kind}+xml\"/>"
            );
            let _ = write!(
                story_rels,
                "<Relationship Id=\"rId{}\" Type=\"{relation}\" Target=\"{target}\"/>",
                index + 2
            );
        }
        types.push_str("</Types>");
        story_rels.push_str("</Relationships>");
    }
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for (name, content) in [
        (TYPES_PART, types.as_str()),
        (ROOT_RELS, root_rels.as_str()),
        (MAIN_PART, document),
        (STORY_RELS, story_rels.as_str()),
        ("word/styles.xml", styles),
    ]
    .into_iter()
    .chain(
        comments
            .into_iter()
            .flat_map(|(body, extended)| [(COMMENTS, body), (COMMENTS_EXTENDED, extended)]),
    ) {
        archive.start_file(name, options).map_err(zip_error)?;
        archive
            .write_all(content.as_bytes())
            .map_err(|error| format!("cannot write DOCX ZIP package: {error}"))?;
    }
    archive
        .finish()
        .map(|archive| archive.into_inner())
        .map_err(zip_error)
}
