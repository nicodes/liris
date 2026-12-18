use std::{fs::Metadata, path::PathBuf, sync::Arc};

use crate::{Assets, ProjectError, ProjectFile};

/// One verified pool of PNG bytes referenced by a current project snapshot.
#[derive(Default)]
pub struct ProjectPngCache(Option<CachedPngs>);

struct CachedPngs {
    path: PathBuf,
    identity: FileIdentity,
    assets: Assets,
}

#[derive(Eq, PartialEq)]
struct FileIdentity {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

#[cfg(unix)]
fn identity(metadata: &Metadata) -> Option<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    if metadata.ino() == 0 {
        return None;
    }
    Some(FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        size: metadata.len(),
        modified: (metadata.mtime(), metadata.mtime_nsec()),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
    })
}

#[cfg(not(unix))]
fn identity(_: &Metadata) -> Option<FileIdentity> {
    // Keep the direct read path where equivalent identity metadata is unavailable.
    None
}

impl ProjectFile {
    /// Reads a current PNG, reusing decoded project metadata when the opened
    /// file has the same identity as the last verified snapshot.
    pub fn read_png_cached(
        &self,
        id: &str,
        cache: &mut ProjectPngCache,
    ) -> Result<Option<Arc<Vec<u8>>>, ProjectError> {
        let (file, metadata) = self.open_snapshot_file()?;
        let stamp = identity(&metadata);
        if let Some(cached) = &cache.0
            && cached.path == self.path
            && stamp.as_ref() == Some(&cached.identity)
        {
            if let Some(image) = cached.assets.image(id) {
                return Ok(Some(Arc::clone(&image.png)));
            }
        } else {
            cache.0 = None;
        }
        let project = self.load_snapshot_file(&file)?;
        let png = project.document.assets.image(id).map_or_else(
            || {
                project
                    .document
                    .asset_png(id)
                    .map(|bytes| Arc::new(bytes.to_vec()))
            },
            |image| Some(Arc::clone(&image.png)),
        );
        if let Some(stamp) = stamp
            && file
                .metadata()
                .ok()
                .and_then(|value| identity(&value))
                .as_ref()
                == Some(&stamp)
        {
            cache.0 = Some(CachedPngs {
                path: self.path.clone(),
                identity: stamp,
                assets: project.document.assets,
            });
        }
        Ok(png)
    }
}
