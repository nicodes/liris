//! Explicit export of an isolated, materialized Fontconfig session kit.

use std::{
    collections::BTreeSet,
    io::{Cursor, Write},
    path::Path,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use skrifa::raw::TableProvider;

use crate::{Document, Snapshot};

use super::pool::{EmbeddedFont, open_face};

/// Maximum number of original faces in one portable session.
pub const FONT_SESSION_MAX_FACES: usize = 8;

const CONFIG: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fontconfig>
  <dir prefix="relative">fonts</dir>
  <cachedir prefix="xdg">fontconfig</cachedir>
</fontconfig>
"#;

const GUIDE: &str = r#"# Isolated Fontconfig session

Verify you have permission to use or share every original font file. The
font embedding flags report what was encoded in the font; they do not grant
permission to copy, activate or redistribute it.

On a system with Fontconfig, extract this ZIP into a new private directory.
Use absolute paths to that directory and to a separate new private cache
directory. Run the example in a shell without changing your shell profile:

    KIT=/absolute/path/to/extracted-kit
    SESSION_CACHE="$(mktemp -d)"
    env FONTCONFIG_FILE="$KIT/fonts.conf" FONTCONFIG_PATH="$KIT" \
      XDG_CACHE_HOME="$SESSION_CACHE" fc-list --format '%{family} | %{file}\n'

Use the same three environment variables when starting a fresh process of
a trusted Fontconfig-aware application. An already running application may
keep its existing font configuration. This configuration discovers only the
kit's fonts; apps that bundle fonts or ignore Fontconfig may behave differently.

End the process and omit those overrides when starting the app again. Remove
the temporary cache when finished. The ZIP does not contain an installer or
shell script, and neither export nor extraction changes your system font
directories or configuration.
"#;

struct Face<'a> {
    font: &'a EmbeddedFont,
    record: Value,
}

impl Document {
    fn font_session_faces(&self, ids: &[String]) -> Result<Vec<Face<'_>>, String> {
        if !(1..=FONT_SESSION_MAX_FACES).contains(&ids.len()) {
            return Err(format!(
                "Select 1 to {FONT_SESSION_MAX_FACES} project font faces"
            ));
        }
        let mut sorted = BTreeSet::new();
        for digest in ids {
            if digest.len() != 64
                || !digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
                || !sorted.insert(digest.as_str())
            {
                return Err(
                    "Choose distinct embedded face digests from the project font list".into(),
                );
            }
        }
        sorted.into_iter().map(|id| {
            let font = self.font_assets.get(id)?;
            let face = open_face(&font.bytes)?;
            let fs_type = face.os2().ok().map(|table| table.fs_type());
            let (eligible, diagnostic) = match fs_type {
                Some(0) => (true, "Zero embedding flags. Confirm your own permission to use or share the full file."),
                Some(_) => (false, "Only fonts with zero OS/2 embedding flags are eligible for this full-file kit."),
                None => (false, "Missing or unreadable OS/2 table. Full-file kit export is unavailable for this face."),
            };
            let extension = if font.bytes.starts_with(b"OTTO") {"otf"} else {"ttf"};
            Ok(Face {font, record:json!({
                "font":id,"family":font.family,"style":font.style,"bytes":font.bytes.len(),
                "path":format!("fonts/{id}.{extension}"),
                "fs_type":fs_type,"eligible":eligible,"diagnostic":diagnostic,
            })})
        }).collect()
    }
}

impl Snapshot {
    /// Review the exact project faces, technical flags and revision before export.
    pub fn preview_font_session(&self, ids: &[String]) -> Result<Value, String> {
        let selected = self.document.font_session_faces(ids)?;
        let faces = selected.iter().map(|face| &face.record).collect::<Vec<_>>();
        let eligible = faces.iter().all(|face| face["eligible"] == true);
        let bytes = selected
            .iter()
            .map(|face| face.font.bytes.len())
            .sum::<usize>();
        let mut report = json!({
            "format":"liris-fontconfig-session-v1","revision":self.revision,"faces":faces,
            "font_bytes":bytes,"can_export":eligible,"requires_acknowledgement":true,
            "scope":"Only new Fontconfig-aware processes run with the kit-specific environment. No system installation.",
            "permission":"Embedding flags are technical metadata. Export requires permission to copy and share every full font file.",
        });
        if eligible {
            let plan = serde_json::to_vec(&report).map_err(|error| error.to_string())?;
            report["plan"] = json!(format!("{:x}", Sha256::digest(plan)));
        }
        Ok(report)
    }

    /// Produce a portable ZIP of the reviewed faces without changing project state.
    pub fn export_font_session(
        &self,
        ids: &[String],
        plan: &str,
        acknowledged: bool,
    ) -> Result<Vec<u8>, String> {
        let report = self.preview_font_session(ids)?;
        if report["can_export"] != true {
            return Err(
                "One or more selected faces are ineligible for a full-file font session kit".into(),
            );
        }
        if !acknowledged {
            return Err(
                "Acknowledge permission to copy and share all selected full font files".into(),
            );
        }
        if report["plan"].as_str() != Some(plan) {
            return Err(
                "Review the current project faces and revision before exporting the kit".into(),
            );
        }
        let manifest = json!({
            "format":"liris-fontconfig-session-v1","configuration":"fonts.conf",
            "project_revision":self.revision,"faces":report["faces"],"permission_acknowledged":true,
        });
        let manifest = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        {
            let mut add = |name: &str, bytes: &[u8]| -> Result<(), String> {
                zip.start_file(
                    name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Stored)
                        .unix_permissions(0o600),
                )
                .map_err(|error| error.to_string())?;
                zip.write_all(bytes).map_err(|error| error.to_string())
            };
            add("README.md", GUIDE.as_bytes())?;
            add("fonts.conf", CONFIG.as_bytes())?;
            add("manifest.json", &manifest)?;
            for face in self.document.font_session_faces(ids)? {
                add(
                    face.record["path"].as_str().expect("generated path"),
                    &face.font.bytes,
                )?;
            }
        }
        zip.finish()
            .map(|file| file.into_inner())
            .map_err(|error| error.to_string())
    }

    /// Write a reviewed kit at a new local ZIP destination.
    pub fn write_font_session(
        &self,
        output: &Path,
        ids: &[String],
        plan: &str,
        acknowledged: bool,
    ) -> Result<usize, String> {
        if !output
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("zip"))
        {
            return Err("Font session kit output requires a new .zip file".into());
        }
        let bytes = self.export_font_session(ids, plan, acknowledged)?;
        crate::project::store(output, &bytes, false).map_err(|error| error.to_string())?;
        Ok(bytes.len())
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::Read;

    use super::*;
    use crate::typography::{font_fixture::synthetic_ttf_with_permissions, pool::fingerprint};

    #[test]
    fn kit_keeps_exact_reviewed_faces_and_refuses_unknown_flags_and_stale_plan() {
        let original = synthetic_ttf_with_permissions(Some(0));
        let editable_only = synthetic_ttf_with_permissions(Some(8));
        let missing_flags = synthetic_ttf_with_permissions(None);
        let mut document = Document::new(100, 60).unwrap();
        document.edit(&[
            json!({"op":"add_font_collection","id":"letters","name":"Letters"}),
            json!({"op":"add_font","collection":"letters","font_data":STANDARD.encode(&original)}),
            json!({"op":"add_font","collection":"letters","font_data":STANDARD.encode(&editable_only)}),
            json!({"op":"add_font","collection":"letters","font_data":STANDARD.encode(&missing_flags)}),
        ]).unwrap();
        let snapshot = Snapshot {
            revision: 7,
            document,
        };
        let permitted = fingerprint(&original);
        let faces = [permitted.clone()];
        let report = snapshot.preview_font_session(&faces).unwrap();
        assert_eq!(report["faces"][0]["fs_type"], 0);
        assert_eq!(report["can_export"], true);
        let plan = report["plan"].as_str().unwrap();
        assert!(snapshot.export_font_session(&faces, plan, false).is_err());
        assert!(
            snapshot
                .export_font_session(&faces, "changed", true)
                .is_err()
        );
        let kit = snapshot.export_font_session(&faces, plan, true).unwrap();
        assert_eq!(
            snapshot.export_font_session(&faces, plan, true).unwrap(),
            kit
        );
        let mut zip = zip::ZipArchive::new(Cursor::new(kit)).unwrap();
        assert_eq!(zip.len(), 4);
        let mut bytes = Vec::new();
        zip.by_name(&format!("fonts/{permitted}.ttf"))
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, original);
        let mut config = String::new();
        zip.by_name("fonts.conf")
            .unwrap()
            .read_to_string(&mut config)
            .unwrap();
        assert_eq!(config, CONFIG);
        assert!(!config.contains("<include"));
        for (bytes, flags) in [(editable_only, json!(8)), (missing_flags, Value::Null)] {
            let selection = [fingerprint(&bytes)];
            let review = snapshot.preview_font_session(&selection).unwrap();
            assert_eq!(review["can_export"], false);
            assert_eq!(review["faces"][0]["fs_type"], flags);
            assert!(
                snapshot
                    .export_font_session(&selection, plan, true)
                    .is_err()
            );
        }
        assert!(
            snapshot
                .preview_font_session(&[permitted.clone(), permitted])
                .is_err()
        );
        let stale = Snapshot {
            revision: 8,
            document: snapshot.document,
        };
        assert!(stale.export_font_session(&faces, plan, true).is_err());
    }
}
