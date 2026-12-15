use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use roxmltree::{Document, Node, ParsingOptions};
use zip::{CompressionMethod, ZipArchive};

use super::super::XLSX_IMPORT_MAX_BYTES;

const MAX_ENTRIES: usize = 256;
const MAX_EXPANDED: u64 = 32 * 1024 * 1024;
pub(super) const MAX_PART: usize = 8 * 1024 * 1024;
pub(super) const MAX_MANIFEST: usize = 256 * 1024;
const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(super) const REL_NS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(super) const STRICT_REL_NS: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const MAIN_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";

pub(super) struct Package<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
}

pub(super) struct Relationship {
    pub(super) kind: String,
    pub(super) target: String,
}

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > XLSX_IMPORT_MAX_BYTES {
            return Err("XLSX input exceeds 16 MiB".into());
        }
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if zip.len() > MAX_ENTRIES {
            return Err("XLSX archive has too many entries".into());
        }
        zip.validate_header_consistency().map_err(zip_error)?;
        let mut names = HashSet::new();
        let mut expanded = 0u64;
        for index in 0..zip.len() {
            let part = zip.by_index_raw(index).map_err(zip_error)?;
            let name = part.name().map_err(zip_error)?;
            let key = name.trim_end_matches('/').to_ascii_lowercase();
            if part.name_raw() != name.as_bytes()
                || !valid_path(name.trim_end_matches('/'))
                || !names.insert(key.clone())
            {
                return Err("XLSX archive contains an invalid or duplicate part name".into());
            }
            if key.ends_with("vbaproject.bin") || key.ends_with("vbadata.xml") {
                return Err("macro-enabled XLSX workbooks are unsupported".into());
            }
            if key.split('/').any(|segment| segment == "externallinks") {
                return Err("external XLSX workbook links are unsupported".into());
            }
            if part.encrypted()
                || part.is_symlink()
                || !matches!(
                    part.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
            {
                return Err("unsupported XLSX archive entry".into());
            }
            expanded = expanded
                .checked_add(part.size())
                .ok_or("invalid XLSX expanded size")?;
            if expanded > MAX_EXPANDED {
                return Err("XLSX archive exceeds the expanded size limit".into());
            }
        }
        Ok(Self { zip })
    }

    pub(super) fn read(&mut self, name: &str, limit: usize) -> Result<String, String> {
        let part = self
            .zip
            .by_name(name)
            .map_err(|error| format!("cannot read XLSX part {name:?}: {error}"))?;
        let size = part.size();
        if part.is_dir() || size > limit as u64 {
            return Err(format!("invalid or oversized XLSX part {name:?}"));
        }
        let mut output = String::with_capacity(size as usize);
        part.take(limit as u64 + 1)
            .read_to_string(&mut output)
            .map_err(|error| format!("cannot decode XLSX part {name:?}: {error}"))?;
        if output.len() as u64 != size || output.len() > limit {
            return Err(format!("invalid expanded size for XLSX part {name:?}"));
        }
        Ok(output)
    }

    pub(super) fn check_workbook_type(&mut self, workbook: &str) -> Result<(), String> {
        let manifest = self.read("[Content_Types].xml", MAX_MANIFEST)?;
        let xml = parse_xml(&manifest, 4096)?;
        let root = xml.root_element();
        if !root.has_tag_name((TYPES_NS, "Types")) {
            return Err("invalid XLSX content type manifest".into());
        }
        let mut found = false;
        for part in root.children().filter(Node::is_element) {
            let kind = part
                .attribute("ContentType")
                .ok_or("missing XLSX content type")?;
            let lower = kind.to_ascii_lowercase();
            if lower.contains("macroenabled") || lower.contains("vbaproject") {
                return Err("macro-enabled XLSX workbooks are unsupported".into());
            }
            if part.has_tag_name((TYPES_NS, "Override"))
                && part
                    .attribute("PartName")
                    .and_then(|name| name.strip_prefix('/'))
                    == Some(workbook)
            {
                if found || kind != MAIN_TYPE {
                    return Err("unsupported or duplicate XLSX workbook content type".into());
                }
                found = true;
            }
        }
        found
            .then_some(())
            .ok_or_else(|| "missing XLSX workbook content type".into())
    }

    pub(super) fn relationships(
        &mut self,
        owner: &str,
    ) -> Result<HashMap<String, Relationship>, String> {
        self.read_relationships(owner, None)
    }

    pub(super) fn part_relationships(
        &mut self,
        owner: &str,
        kind: &str,
    ) -> Result<HashMap<String, Relationship>, String> {
        self.read_relationships(owner, Some(kind))
    }

    fn read_relationships(
        &mut self,
        owner: &str,
        desired_kind: Option<&str>,
    ) -> Result<HashMap<String, Relationship>, String> {
        let (dir, file) = owner.rsplit_once('/').unwrap_or(("", owner));
        let base = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let part = format!("{base}_rels/{file}.rels");
        let content = self.read(&part, MAX_MANIFEST)?;
        let xml = parse_xml(&content, 4096)?;
        let root = xml.root_element();
        if !root.has_tag_name((RELS_NS, "Relationships")) {
            return Err("invalid XLSX relationships part".into());
        }
        let mut relations = HashMap::new();
        let mut ids = HashSet::new();
        for node in root.children().filter(Node::is_element) {
            if !node.has_tag_name((RELS_NS, "Relationship")) {
                return Err("invalid XLSX relationship".into());
            }
            let id = node.attribute("Id").ok_or("missing XLSX relationship ID")?;
            let raw_kind = node
                .attribute("Type")
                .ok_or("missing XLSX relationship type")?;
            if id.is_empty() || !ids.insert(id) {
                return Err("empty or duplicate XLSX relationship ID".into());
            }
            let kind = [REL_NS, STRICT_REL_NS].into_iter().find_map(|ns| {
                raw_kind
                    .strip_prefix(ns)
                    .and_then(|suffix| suffix.strip_prefix('/'))
            });
            if desired_kind.is_some() && kind != desired_kind {
                continue;
            }
            let target = node
                .attribute("Target")
                .ok_or("missing XLSX relationship target")?;
            if !matches!(node.attribute("TargetMode"), None | Some("Internal")) {
                return Err("external XLSX relationship is unsupported".into());
            }
            let target = if desired_kind.is_some() {
                part_target(dir, target)?
            } else {
                let path = match target.strip_prefix('/') {
                    Some(absolute) => absolute.to_owned(),
                    None => format!("{base}{target}"),
                };
                if !valid_path(&path) {
                    return Err("invalid XLSX relationship target".into());
                }
                path
            };
            relations.insert(
                id.to_owned(),
                Relationship {
                    kind: kind.unwrap_or(raw_kind).to_owned(),
                    target,
                },
            );
        }
        Ok(relations)
    }
}

pub(super) fn relationship_id<'a, 'input>(node: Node<'a, 'input>) -> Result<&'a str, String> {
    let mut ids = [REL_NS, STRICT_REL_NS]
        .into_iter()
        .filter_map(|ns| node.attribute((ns, "id")));
    let id = ids
        .next()
        .filter(|id| !id.is_empty())
        .ok_or("missing XLSX part relationship ID")?;
    if ids.next().is_some() {
        return Err("ambiguous XLSX part relationship ID".into());
    }
    Ok(id)
}

fn part_target(dir: &str, target: &str) -> Result<String, String> {
    if target.len() > 512 {
        return Err("invalid XLSX part relationship target".into());
    }
    if let Some(path) = target.strip_prefix('/') {
        return valid_path(path)
            .then(|| path.to_owned())
            .ok_or_else(|| "invalid XLSX part relationship target".into());
    }
    let mut parts: Vec<_> = dir
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    for segment in target.split('/') {
        if segment == ".." {
            if parts.pop().is_none() {
                return Err("XLSX part relationship escapes the archive root".into());
            }
        } else if segment != "[Content_Types].xml" && valid_path(segment) {
            parts.push(segment);
        } else {
            return Err("invalid XLSX part relationship target".into());
        }
    }
    let path = parts.join("/");
    valid_path(&path)
        .then_some(path)
        .ok_or_else(|| "invalid XLSX part relationship target".into())
}

fn valid_path(path: &str) -> bool {
    path == "[Content_Types].xml"
        || (path.len() <= 512
            && path.split('/').all(|segment| {
                !matches!(segment, "" | "." | "..")
                    && segment.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
                    })
            }))
}

pub(super) fn parse_xml(xml: &str, nodes_limit: u32) -> Result<Document<'_>, String> {
    Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit,
            ..ParsingOptions::default()
        },
    )
    .map_err(|error| format!("invalid XLSX XML: {error}"))
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("invalid XLSX ZIP: {error}")
}
