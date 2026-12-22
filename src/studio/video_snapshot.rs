use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{VideoFrameSnapshot, VideoSnapshotView};

pub(super) struct FrameQuery {
    revision: u64,
    frame: u32,
    board: Option<String>,
}

impl FrameQuery {
    pub(super) fn parse(
        query: Option<&str>,
        compare: bool,
    ) -> ApiResult<(Self, Option<VideoSnapshotView>)> {
        let (revision, mut fields) = revision_query_fields(query, "Video frame snapshot")?;
        let frame = fields
            .remove("frame")
            .ok_or_else(|| ApiError::invalid("Supply the Video frame"))?;
        let frame = crate::video::frame_number(&frame).map_err(ApiError::invalid)?;
        let board = fields.remove("board");
        if board
            .as_deref()
            .is_some_and(|id| !Artboard::is_valid_id(id))
        {
            return Err(ApiError::invalid("Invalid Video snapshot artboard"));
        }
        let view = if compare {
            Some(
                crate::video::snapshots::view(
                    fields.remove("view").as_deref(),
                    fields.remove("wipe").as_deref(),
                )
                .map_err(ApiError::invalid)?,
            )
        } else {
            None
        };
        if !fields.is_empty() {
            return Err(ApiError::invalid("Unexpected Video snapshot option"));
        }
        Ok((
            Self {
                revision,
                frame,
                board,
            },
            view,
        ))
    }

    fn load(&self, studio: &Studio, project: Option<&str>) -> ApiResult<Document> {
        let (_, path) = studio.map_project(project)?;
        let saved = ProjectFile::new(path).read().map_err(ApiError::edit)?;
        if saved.revision != self.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: saved.revision,
            }));
        }
        Ok(saved.document)
    }
}

pub(super) fn capture(
    studio: &Studio,
    project: Option<&str>,
    query: FrameQuery,
) -> ApiResult<Reply> {
    let slot = studio
        .png_exports
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::unavailable("Studio is rendering another frame. Try again."))?;
    let doc = query.load(studio, project)?;
    let snapshot = doc
        .take_video_snapshot(query.revision, query.frame, query.board.as_deref())
        .map_err(render_error)?;
    attachment(
        JSON,
        slotted_json(snapshot.to_json().map_err(render_error)?, slot),
        "frame-snapshot.json",
    )
}

pub(super) fn inspect(body: &[u8]) -> ApiResult<Reply> {
    let snapshot = VideoFrameSnapshot::read(body).map_err(ApiError::invalid)?;
    Ok(json_reply(StatusCode::OK, snapshot.inspect()))
}

pub(super) fn compare(
    studio: &Studio,
    project: Option<&str>,
    query: FrameQuery,
    view: VideoSnapshotView,
    body: &[u8],
) -> ApiResult<Reply> {
    let slot = studio
        .png_exports
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::unavailable("Studio is rendering another frame. Try again."))?;
    let doc = query.load(studio, project)?;
    let snapshot = VideoFrameSnapshot::read(body).map_err(ApiError::invalid)?;
    let (proof, png) = doc
        .compare_video_snapshot(
            &snapshot,
            query.revision,
            query.frame,
            query.board.as_deref(),
            view,
        )
        .map_err(render_error)?;
    let bytes = serde_json::to_vec(
        &json!({"revision":query.revision,"comparison":proof,"png":STANDARD.encode(png)}),
    )
    .map_err(ApiError::unavailable)?;
    Ok(response(StatusCode::OK, JSON, slotted_json(bytes, slot)))
}

fn slotted_json(bytes: Vec<u8>, slot: OwnedSemaphorePermit) -> Bytes {
    Bytes::from_owner(SlottedBody { bytes, _slot: slot })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_transfer_permit_lives_with_the_payload() {
        let slots = Arc::new(Semaphore::new(1));
        let transfer = slotted_json(
            br#"{"snapshot":"test"}"#.to_vec(),
            slots.clone().try_acquire_owned().unwrap(),
        );
        let queued = transfer.clone();
        drop(transfer);
        assert!(slots.clone().try_acquire_owned().is_err());
        drop(queued);
        assert!(slots.try_acquire_owned().is_ok());
    }
}
