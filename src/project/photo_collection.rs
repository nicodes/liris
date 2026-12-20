use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    PHOTO_COLLECTION_MAX_BYTES, PhotoCollectionReview, PhotoCollectionSpec, PhotoCollectionStatus,
    bounded_output::LimitedOutput,
};

use super::{ProjectError, Snapshot, optional_metadata, storage, store};

impl Snapshot {
    /// Reviews a numbered collection against this immutable revision and an optional CLI destination.
    pub fn review_photo_collection(
        &self,
        spec: &PhotoCollectionSpec,
        directory: Option<&Path>,
        skip_existing: bool,
    ) -> Result<PhotoCollectionReview, ProjectError> {
        let mut entries = self
            .document
            .plan_photo_collection(spec)
            .map_err(ProjectError::InvalidEdit)?;
        if let Some(directory) = directory {
            check_directory(directory)?;
            for row in &mut entries {
                if optional_metadata(&directory.join(&row.filename))?.is_some() {
                    row.status = if skip_existing {
                        PhotoCollectionStatus::Skipped
                    } else {
                        PhotoCollectionStatus::Exists
                    };
                }
            }
        }
        let can_export = !entries
            .iter()
            .any(|row| row.status == PhotoCollectionStatus::Exists);
        Ok(PhotoCollectionReview {
            revision: self.revision,
            entries,
            can_export,
        })
    }

    /// Installs numbered files exclusively. Existing files, directories and links stay untouched.
    pub fn write_photo_collection_directory(
        &self,
        spec: &PhotoCollectionSpec,
        directory: &Path,
        skip_existing: bool,
    ) -> Result<PhotoCollectionReview, ProjectError> {
        check_directory(directory)?;
        let directory =
            fs::canonicalize(directory).map_err(storage("resolve export directory", directory))?;
        let mut review = self.review_photo_collection(spec, Some(&directory), skip_existing)?;
        if !review.can_export {
            return Err(ProjectError::InvalidEdit(
                "A numbered output already exists. Review the collisions or choose Skip existing."
                    .into(),
            ));
        }
        // Finish decoding and encoding before publishing any output. Individual
        // installations remain exclusive even if another exporter wins a race.
        let mut total = 0_u64;
        let mut outputs = Vec::new();
        for (index, row) in review.entries.iter().enumerate() {
            if row.status != PhotoCollectionStatus::Ready {
                continue;
            }
            let bytes = self
                .document
                .render_photo_collection_row(spec, row)
                .map_err(ProjectError::InvalidDocument)?;
            total = total.saturating_add(bytes.len() as u64);
            if total > PHOTO_COLLECTION_MAX_BYTES {
                return Err(ProjectError::OutputTooLarge);
            }
            outputs.push((index, bytes));
        }
        // Check again before the first write after the potentially long render.
        for (index, _) in &outputs {
            let row = &mut review.entries[*index];
            if optional_metadata(&directory.join(&row.filename))?.is_some() {
                if !skip_existing {
                    return Err(ProjectError::InvalidEdit(
                        "A numbered output appeared while rendering. Review collisions again."
                            .into(),
                    ));
                }
                row.status = PhotoCollectionStatus::Skipped;
            }
        }
        let mut written = Vec::new();
        for (index, bytes) in outputs {
            let row = &mut review.entries[index];
            if row.status == PhotoCollectionStatus::Skipped {
                continue;
            }
            match store(&directory.join(&row.filename), &bytes, false) {
                Ok(()) => {
                    row.status = PhotoCollectionStatus::Written;
                    written.push(row.filename.clone());
                }
                Err(ProjectError::Storage { source, .. })
                    if skip_existing
                        && source.kind() == io::ErrorKind::AlreadyExists
                        && optional_metadata(&directory.join(&row.filename))?.is_some() =>
                {
                    row.status = PhotoCollectionStatus::Skipped;
                }
                Err(error) => {
                    return Err(ProjectError::InvalidEdit(format!(
                        "Could not install {:?}: {error}. Written files: {}",
                        row.filename,
                        if written.is_empty() {
                            "none".into()
                        } else {
                            written.join(", ")
                        }
                    )));
                }
            }
        }
        Ok(review)
    }

    /// Builds a deterministic ZIP without consulting the filesystem.
    pub fn photo_collection_zip(
        &self,
        spec: &PhotoCollectionSpec,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, ProjectError> {
        let review = self.review_photo_collection(spec, None, false)?;
        let mut zip = ZipWriter::new_stream(LimitedOutput::new(
            PHOTO_COLLECTION_MAX_BYTES,
            "Photo collection ZIP",
        ));
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        for row in review.entries {
            super::ensure_edit_active(&mut cancelled)?;
            let bytes = self
                .document
                .render_photo_collection_row(spec, &row)
                .map_err(ProjectError::InvalidDocument)?;
            super::ensure_edit_active(&mut cancelled)?;
            zip.start_file(row.filename, options)
                .and_then(|()| zip.write_all(&bytes).map_err(Into::into))
                .map_err(|error| {
                    ProjectError::InvalidDocument(format!(
                        "Cannot create Photo collection ZIP: {error}"
                    ))
                })?;
        }
        zip.finish()
            .map(|stream| stream.into_inner().bytes)
            .map_err(|error| {
                ProjectError::InvalidDocument(format!(
                    "Cannot finish Photo collection ZIP: {error}"
                ))
            })
    }

    /// Installs a completed Photo collection ZIP without replacing any existing destination.
    pub fn write_photo_collection_zip(
        &self,
        path: &Path,
        spec: &PhotoCollectionSpec,
    ) -> Result<usize, ProjectError> {
        if optional_metadata(path)?.is_some() {
            return Err(ProjectError::AlreadyExists(path.to_owned()));
        }
        let bytes = self.photo_collection_zip(spec, || false)?;
        store(path, &bytes, false)?;
        Ok(bytes.len())
    }
}

fn check_directory(path: &Path) -> Result<(), ProjectError> {
    let metadata = optional_metadata(path)?;
    if metadata.is_none_or(|entry| !entry.is_dir() || entry.is_symlink()) {
        return Err(ProjectError::InvalidPath(
            "Choose an existing, direct directory for the numbered outputs",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;
    use std::io::Cursor;

    use super::super::tests::TestDirectory;
    use super::*;
    use crate::{Document, PhotoExportFormat, ProjectFile, png_render::encode_png};

    #[test]
    fn numbered_outputs_are_ordered_aspect_fitted_and_exclusive() {
        let root = TestDirectory::new();
        let mut document = Document::new(80, 80).unwrap();
        for (id, width, height) in [("landscape", 72, 48), ("portrait", 48, 72)] {
            let data = encode_png(width, height, vec![76; (width * height * 4) as usize]).unwrap();
            document
                .edit(&[json!({
                    "op":"add_photo","id":id,"name":id,"image_data":STANDARD.encode(data)
                })])
                .unwrap();
        }
        let file = ProjectFile::new(root.0.join("original.json"));
        let snapshot = file.create(document).unwrap();
        let saved = fs::read(file.path()).unwrap();
        let mut spec = PhotoCollectionSpec {
            ids: vec!["portrait".into(), "landscape".into()],
            prefix: "proof".into(),
            start: 7,
            padding: 2,
            max_edge: 36,
            format: PhotoExportFormat::Png,
            quality: None,
        };
        let dir = root.0.join("out");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("proof-07.png"), b"Keep this").unwrap();
        let review = snapshot
            .review_photo_collection(&spec, Some(&dir), false)
            .unwrap();
        assert!(!review.can_export);
        assert_eq!(review.entries[0].output, [24, 36]);
        assert_eq!(review.entries[1].output, [36, 24]);
        assert!(
            snapshot
                .write_photo_collection_directory(&spec, &dir, false)
                .is_err()
        );
        assert!(!dir.join("proof-08.png").exists());
        let result = snapshot
            .write_photo_collection_directory(&spec, &dir, true)
            .unwrap();
        assert_eq!(result.entries[0].status, PhotoCollectionStatus::Skipped);
        assert_eq!(result.entries[1].status, PhotoCollectionStatus::Written);
        assert_eq!(fs::read(dir.join("proof-07.png")).unwrap(), b"Keep this");
        let archive = snapshot.photo_collection_zip(&spec, || false).unwrap();
        assert_eq!(
            archive,
            snapshot.photo_collection_zip(&spec, || false).unwrap()
        );
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
        assert_eq!(zip.by_index(0).unwrap().name().unwrap(), "proof-07.png");
        let mut bytes = Vec::new();
        use std::io::Read;
        zip.by_index(1).unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, fs::read(dir.join("proof-08.png")).unwrap());
        assert!(snapshot.photo_collection_zip(&spec, || true).is_err());
        spec.prefix = "../proof".into();
        assert!(
            snapshot
                .review_photo_collection(&spec, None, false)
                .is_err()
        );
        assert_eq!(fs::read(file.path()).unwrap(), saved);
    }
}
