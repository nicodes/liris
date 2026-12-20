use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use super::{
    ApiError, ApiResult, ProjectError, ProjectFile, Reply, StatusCode, Studio, json, json_reply,
    render_error,
};
use liris::ProjectEdit;

#[derive(Default)]
struct Progress {
    completed: AtomicU32,
    total: AtomicU32,
}

fn active() -> &'static Mutex<BTreeMap<PathBuf, Arc<Progress>>> {
    static ACTIVE: OnceLock<Mutex<BTreeMap<PathBuf, Arc<Progress>>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

struct BakeGuard {
    path: PathBuf,
    counters: Arc<Progress>,
}

impl BakeGuard {
    fn acquire(path: &Path) -> ApiResult<Self> {
        let mut active = active().lock().map_err(ApiError::unavailable)?;
        if active.contains_key(path) {
            return Err(ApiError::unavailable(
                "A Sculpt physics bake is already running for this project",
            ));
        }
        let counters = Arc::new(Progress::default());
        active.insert(path.to_owned(), Arc::clone(&counters));
        Ok(Self {
            path: path.to_owned(),
            counters,
        })
    }
}

impl Drop for BakeGuard {
    fn drop(&mut self) {
        if let Ok(mut active) = active().lock() {
            active.remove(&self.path);
        }
    }
}

impl Studio {
    pub(super) fn sculpt_physics_status(
        &self,
        project: Option<&str>,
        revision: u64,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let snapshot = ProjectFile::new(&path)
            .read()
            .map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let progress=active().lock().map_err(ApiError::unavailable)?.get(&path).map(|counters|
            json!({"completed":counters.completed.load(Ordering::Relaxed),"total":counters.total.load(Ordering::Relaxed)}));
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":snapshot.revision,"physics":snapshot.document.sculpt_physics_status(),"progress":progress}),
        ))
    }

    pub(super) fn sculpt_physics_bake(
        &self,
        project: Option<&str>,
        revision: u64,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let (_, path) = self.map_project(project)?;
        let _slot = Arc::clone(&self.docs_exports)
            .try_acquire_owned()
            .map_err(|_| {
                ApiError::unavailable("Studio is already baking or exporting. Try again.")
            })?;
        let file = ProjectFile::new(&path);
        let snapshot = file.read().map_err(ApiError::unavailable)?;
        if snapshot.revision != revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let job = BakeGuard::acquire(&path)?;
        let prepared = snapshot
            .document
            .prepare_sculpt_physics(
                |completed, total| {
                    job.counters.total.store(total, Ordering::Relaxed);
                    job.counters.completed.store(completed, Ordering::Relaxed);
                },
                || cancelled.load(Ordering::Relaxed),
            )
            .map_err(render_error)?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(ApiError::invalid("Sculpt physics bake cancelled"));
        }
        let saved = file
            .update(
                Some(revision),
                ProjectEdit::SculptPhysicsBake(Box::new(prepared)),
            )
            .map_err(ApiError::edit)?;
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":saved.revision,"physics":saved.document.sculpt_physics_status()}),
        ))
    }
}
