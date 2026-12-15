use crate::audio::recording::{Capture, Input, MIDI_MIME, PCM_MIME, TakeOptions};

use super::*;

pub(super) struct RecordingRequest {
    options: TakeOptions,
    revision: u64,
    audition: bool,
}

impl RecordingRequest {
    pub(super) fn parse(verb: &str, query: Option<&str>) -> ApiResult<Self> {
        let (revision, mut fields) = revision_query_fields(query, "Audio recording")?;
        let audition = verb == "preview-record-midi";
        let id = fields
            .remove("id")
            .ok_or_else(|| ApiError::invalid("Audio recording requires a take ID"))?;
        let options = TakeOptions::parse(verb, id, fields).map_err(ApiError::invalid)?;
        Ok(Self {
            options,
            revision,
            audition,
        })
    }

    pub(super) fn media(&self) -> (&'static str, usize, &'static str) {
        match self.options.input {
            Input::Pcm(input) => (
                PCM_MIME,
                input.max_bytes(),
                "Expected bounded raw PCM input",
            ),
            Input::Midi { .. } => (
                MIDI_MIME,
                liris::MIDI_CAPTURE_MAX_BYTES,
                "Expected bounded MIDI capture NDJSON",
            ),
        }
    }

    pub(super) fn finish(
        self,
        project: ProjectFile,
        body: Bytes,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        let snapshot = project.read().map_err(ApiError::unavailable)?;
        if snapshot.revision != self.revision {
            return Err(ApiError::edit(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }));
        }
        let (action, capture) = match self.options.input {
            Input::Pcm(_) => ("record-pcm", Capture::Pcm(body.to_vec())),
            Input::Midi { .. } => (
                "record-midi",
                Capture::Midi(liris::MidiCapture::read(&body[..]).map_err(ApiError::invalid)?),
            ),
        };
        if self.audition {
            let Capture::Midi(Some(capture)) = capture else {
                return Err(ApiError::invalid("MIDI preview requires a stopped take"));
            };
            let wav = snapshot
                .document
                .preview_midi_take(capture)
                .map_err(render_error)?;
            return Ok(response(StatusCode::OK, "audio/wav", wav));
        }
        let Some((edit, mut report)) = self
            .options
            .prepare(&snapshot, &capture)
            .map_err(render_error)?
        else {
            return Ok(json_reply(
                StatusCode::OK,
                json!({"action":action,"cancelled":true,"revision":snapshot.revision}),
            ));
        };
        if cancelled.load(Ordering::Relaxed) {
            return Err(ApiError::invalid("Audio recording request was cancelled"));
        }
        let saved = project
            .update(Some(self.revision), edit)
            .map_err(ApiError::edit)?;
        report["action"] = json!(action);
        report["revision"] = json!(saved.revision);
        report["id"] = json!(self.options.id);
        report["start"] = json!(self.options.start);
        Ok(json_reply(StatusCode::OK, report))
    }
}

pub(super) fn help() -> Value {
    let mut help = crate::audio::recording::help();
    help["routes"] = json!({
        "pcm":"POST [PROJECT_PREFIX]/record-pcm?id=ID&revision=N&start=FRAME&sample-rate=HZ&channels=N&format=f32le",
        "midi":"POST [PROJECT_PREFIX]/record-midi?id=ID&revision=N&start=FRAME&track=N",
        "preview_midi":"POST [PROJECT_PREFIX]/preview-record-midi?id=ID&revision=N&start=0",
        "pcm_content_type":PCM_MIME,
        "midi_content_type":MIDI_MIME
    });
    help
}
