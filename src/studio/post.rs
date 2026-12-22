use super::*;

impl Studio {
    // Keep the blocking worker's stack bounded in debug builds by giving each
    // endpoint family its own frame. The dispatcher only forwards the request.
    pub(super) fn post(
        &self,
        action: Post,
        body: Bytes,
        filename: &str,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        match action {
            Post::InspectVideoSnapshot => video_snapshot::inspect(&body),
            Post::CompareVideoSnapshot(project, query, view) => {
                video_snapshot::compare(self, project.as_deref(), query, view, &body)
            }
            Post::MeasureRoundtrip => roundtrip::post(&body, cancelled),
            Post::InspectClapEditorReport => {
                let report =
                    crate::audio::editor_report::inspect(&body).map_err(ApiError::invalid)?;
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::CorrectTakeTiming(project, apply) => {
                roundtrip::correct_take(self, project.as_deref(), apply, &body, cancelled)
            }
            Post::AudioWindowLink(project, preview) => {
                let input = decode(&body, "Invalid recorder window link")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result =
                    crate::video::window_link::execute(&ProjectFile::new(path), input, preview)
                        .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::FlattenMulticam(project) => {
                let request: Revision = decode(&body, "Invalid multicam flatten request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let saved = ProjectFile::new(path)
                    .update_cancellable(request.revision, ProjectEdit::FlattenMulticam, || {
                        cancelled.load(Ordering::Relaxed)
                    })
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"multicam":null}),
                ))
            }
            Post::PluginBounce(..)
            | Post::PluginRender(..)
            | Post::PluginAutomation(..)
            | Post::StripSilence(..)
            | Post::LevelControls(..)
            | Post::AudioKeys(..)
            | Post::PointTrack(..)
            | Post::SceneDetection(..)
            | Post::PasteVideoAttributes(..)
            | Post::PreviewClipGrade(..)
            | Post::ExportClipGrade(..)
            | Post::ReadClipGradePreset
            | Post::RecordAudio(..)
            | Post::ImportMidi(..)
            | Post::MidiInfo(..)
            | Post::SetBeatSample(..)
            | Post::PlaceMidi(..)
            | Post::ImportAudio(..)
            | Post::PlaceAudio(..) => self.post_audio(action, body, filename, cancelled),
            Post::PdfBates(..)
            | Post::PdfVerify(..)
            | Post::PdfSign(..)
            | Post::PdfUnlock(..)
            | Post::PdfProtect(..)
            | Post::PdfRecognize(..)
            | Post::PublicationPress { .. }
            | Post::VectorPdf(..) => self.post_pdf(action, body, filename, cancelled),
            Post::MergeRecipients(project, action) => {
                self.post_merge_recipients(project, action, body)
            }
            Post::SlideTimingPreview(project) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    edit: liris::SlideTimingEdit,
                }
                let request: Request = decode(&body, "Invalid slide timing request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut plan = snapshot
                    .document
                    .preview_slide_timing(&request.edit)
                    .map_err(render_error)?;
                plan["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, plan))
            }
            Post::PasteToArtboardsPreview(project) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    spec: liris::PasteToArtboards,
                }
                let request: Request = decode(&body, "Invalid artboard paste review request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is processing another review. Try again.")
                    })?;
                let mut plan = snapshot
                    .document
                    .preview_paste_to_artboards(&request.spec)
                    .map_err(render_error)?;
                plan["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, plan))
            }
            Post::PublicationDuplicatePreview(project) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    spec: liris::PublicationDuplicate,
                }
                let request: Request = decode(&body, "Invalid publication copy review request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is processing another review. Try again.")
                    })?;
                let mut plan = snapshot
                    .document
                    .preview_publication_duplicate(&request.spec)
                    .map_err(render_error)?;
                plan["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, plan))
            }
            Post::DocsCompare(..)
            | Post::ArtworkFind(..)
            | Post::DocsFind(..)
            | Post::Preferences(..)
            | Post::ProjectHandoff(..)
            | Post::RevisionReview(..)
            | Post::RevisionJump(..)
            | Post::NamedVersion(..)
            | Post::Extension(..)
            | Post::ProjectSync(..)
            | Post::Organizations(..)
            | Post::ActionRecipe(..)
            | Post::PhotoActions(..)
            | Post::Inspection(..)
            | Post::New => self.post_project(action, body),
            Post::GradientPresets(..)
            | Post::ArtworkGuides(..)
            | Post::ArtworkView(..)
            | Post::DrawPerspective(..)
            | Post::SimplifyPath(..)
            | Post::PreviewStrokeOutline(..)
            | Post::SelectionTransfer(..)
            | Post::Font { .. }
            | Post::PreviewColors(..)
            | Post::Prototype(..)
            | Post::PreviewEdit(..)
            | Post::PreviewDrawKeyShift(..)
            | Post::PositionVelocity(..)
            | Post::PreviewDrawObjectBlend(..)
            | Post::PreviewUnpackComposition(..) => self.post_artwork(action, body),
            Post::AssetLink(..)
            | Post::SketchDesign(..)
            | Post::InspectPenpot
            | Post::ImportPenpot(..)
            | Post::RefreshPenpotLibrary(..)
            | Post::PlacePenpot(..)
            | Post::InspectIdml(..)
            | Post::NativeIdmlStories(_)
            | Post::NativeIdmlRendition(_)
            | Post::ImportIdml(..)
            | Post::PlaceIdml(..)
            | Post::PublicationRelinkPreview(..)
            | Post::PublicationRelinkBatch(..)
            | Post::FontSession(..)
            | Post::PublicationCachedArtwork(..)
            | Post::PublicationCachedArtworkBatch { .. }
            | Post::PublicationPackage(..)
            | Post::ImportSvg
            | Post::ImportSheet(..)
            | Post::ImportDelimited(..)
            | Post::ImportTxt
            | Post::ImportDocx
            | Post::ImportIndexedDocx
            | Post::ImportOdt
            | Post::ImportRtf
            | Post::ImportLegacyDoc
            | Post::ImportXlsx { .. }
            | Post::ImportXlsm { .. }
            | Post::ImportOds
            | Post::ImportPptx
            | Post::ImportPotx
            | Post::ImportPpsx
            | Post::PreviewOutline(..)
            | Post::ExportSlideImages(..) => self.post_exchange(action, body, filename, cancelled),
            Post::DrawAnimation(..)
            | Post::AnimationExchange(..)
            | Post::Aaf(..)
            | Post::RenderQueue(..)
            | Post::EpisodeRender(..)
            | Post::EpisodeDelivery(..)
            | Post::EpisodePackage(..)
            | Post::RecordingSlate(..)
            | Post::Recordings(..)
            | Post::RecordingPreview(..)
            | Post::RecordingProxy(..)
            | Post::Transcripts(..)
            | Post::Episode(..)
            | Post::EpisodeBrand(..)
            | Post::EpisodeAudio(..)
            | Post::EpisodePublication(..)
            | Post::EpisodeGraphics(..)
            | Post::ProductInsert(..)
            | Post::Speech(..)
            | Post::PlaceMov(..)
            | Post::PlaceSequence(..)
            | Post::InspectTimeline
            | Post::ImportTimeline(..)
            | Post::ImportOtio
            | Post::ImportMov
            | Post::ImportMp4 => self.post_video(action, body, filename, cancelled),
            Post::ImportLayeredPhoto(..)
            | Post::ImportDepthPhoto
            | Post::ImportRaster(..)
            | Post::PlaceRaster(..)
            | Post::PlaceSmartStack(..)
            | Post::SmartObject { .. }
            | Post::PreviewDevelopment(..)
            | Post::PreviewPhotoMaskRefinement(..)
            | Post::PreviewPhotoMaskEffect(..)
            | Post::PreviewCatalogSync(..)
            | Post::PreviewCatalogFields(..)
            | Post::ExportPhoto(..)
            | Post::PhotoCollection { .. }
            | Post::PreviewXmp(..)
            | Post::ExportXmp(..)
            | Post::ExportLayerComps(..)
            | Post::PhotoPrint { .. }
            | Post::PhotoContactSheet { .. }
            | Post::PhotoSlides { .. }
            | Post::EpisodeThumbnail(..)
            | Post::Photos(..)
            | Post::PreviewRepair(..)
            | Post::PhotoPerspectivePreview(..)
            | Post::PhotoLensPreview(..) => self.post_photo(action, body, filename, cancelled),
            Post::SetMeshMap(..)
            | Post::SetTexture(..)
            | Post::SculptEnvironment(..)
            | Post::SculptPath(..)
            | Post::SculptPhysics(..)
            | Post::SketchCorner(..)
            | Post::SketchOffset(..)
            | Post::SketchBoundary(..)
            | Post::SketchWindow(..)
            | Post::SketchDxf { .. }
            | Post::MaterialSbs { .. }
            | Post::ApplyMaterial(..)
            | Post::SculptComponents(..)
            | Post::StencilPrintProof { .. }
            | Post::SculptDense { .. }
            | Post::SculptRig(..)
            | Post::SculptModifiers(..)
            | Post::SculptTextureLayersAt(..)
            | Post::SculptTextureRay(..)
            | Post::SculptTextureStackPreview(..)
            | Post::SculptTextureMix(..)
            | Post::SculptDecal(..)
            | Post::SculptGeometry(..)
            | Post::SculptOrganic(..)
            | Post::ImportMesh(..)
            | Post::SculptDetailSource { .. }
            | Post::PlaceMesh(..) => self.post_sculpt(action, body, filename, cancelled),
            Post::Edit(id, operation) => self.post_edit(id, operation, body),
        }
    }

    fn post_audio(
        &self,
        action: Post,
        body: Bytes,
        filename: &str,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        match action {
            Post::PluginBounce(request) => request.execute(self, &body),
            Post::PluginRender(request) => request.execute(self, &body, cancelled),
            Post::PluginAutomation(request) => request.execute(self, &body),
            Post::StripSilence(request) => request.execute(self, &body),
            Post::LevelControls(project, preview) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let result = if preview {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Request {
                        revision: u64,
                        capture: liris::LevelCapture,
                    }
                    let request: Request = decode(&body, "Invalid level capture")?;
                    let control = file
                        .preview_level_control(request.revision, &request.capture)
                        .map_err(ApiError::edit)?;
                    json!({"revision":request.revision,"control":control})
                } else {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Request {
                        revision: u64,
                        edit: liris::LevelControlEdit,
                    }
                    let request: Request = decode(&body, "Invalid level control edit")?;
                    let saved = file
                        .update(
                            Some(request.revision),
                            ProjectEdit::LevelControls(request.edit),
                        )
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::ReadClipGradePreset => {
                let preset = liris::ClipGradePreset::from_json(&body).map_err(ApiError::invalid)?;
                Ok(json_reply(StatusCode::OK, json!(preset)))
            }
            Post::ExportClipGrade(project) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    revision: u64,
                    id: String,
                    name: String,
                }
                let input: Input = decode(&body, "Invalid clip grade export")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let saved = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if input.revision != saved.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: saved.revision,
                    }));
                }
                let preset = saved
                    .document
                    .export_clip_grade(&input.id, &input.name)
                    .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, json!(preset)))
            }
            Post::PreviewClipGrade(project) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    revision: u64,
                    edit: liris::ClipGradeEdit,
                    frame: Option<u32>,
                }
                let input: Input = decode(&body, "Invalid clip grade preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if input.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let (report, png) = snapshot
                    .document
                    .preview_clip_grade(&input.edit, input.frame)
                    .map_err(render_error)?;
                use base64::{Engine, engine::general_purpose::STANDARD};
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":snapshot.revision,"clip":report,"png":STANDARD.encode(png)}),
                ))
            }
            Post::PasteVideoAttributes(project, applying) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    revision: u64,
                    spec: liris::VideoAttributePaste,
                    proof: Option<String>,
                    plan: Option<String>,
                }
                let input: Input = decode(&body, "Invalid picture attribute review")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let payload = if applying {
                    let token = input
                        .plan
                        .filter(|token| {
                            token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                        .ok_or_else(|| {
                            ApiError::invalid("Apply requires a reviewed attribute plan")
                        })?;
                    if input.proof.is_some() {
                        return Err(ApiError::invalid(
                            "Render picture proofs in the preview request",
                        ));
                    }
                    let saved = file
                        .update_cancellable(
                            input.revision,
                            ProjectEdit::PasteVideoAttributes(input.spec, token),
                            || cancelled.load(Ordering::Relaxed),
                        )
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                } else {
                    if input.plan.is_some() {
                        return Err(ApiError::invalid(
                            "Attribute preview does not accept an apply plan",
                        ));
                    }
                    let _slot =
                        if input.proof.is_some() {
                            Some(Arc::clone(&self.png_exports).try_acquire_owned().map_err(
                                |_| {
                                    ApiError::unavailable(
                                        "Studio is rendering another export. Try again.",
                                    )
                                },
                            )?)
                        } else {
                            None
                        };
                    file.preview_video_attribute_paste(
                        input.revision,
                        &input.spec,
                        input.proof.as_deref(),
                    )
                    .map_err(ApiError::edit)?
                };
                Ok(json_reply(StatusCode::OK, payload))
            }
            Post::SceneDetection(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Preview {
                    revision: u64,
                    options: liris::SceneDetectionOptions,
                }
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Edit {
                    revision: u64,
                    edit: liris::SceneDetectionEdit,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let _worker = scene_detection_worker()?;
                let result = if preview {
                    let input: Preview = decode(&body, "Invalid scene detection options")?;
                    let plan = file
                        .preview_scene_detection(input.revision, &input.options)
                        .map_err(ApiError::edit)?;
                    json!({"revision":input.revision,"plan":plan})
                } else {
                    let input: Edit = decode(&body, "Invalid scene detection edit")?;
                    let applied = json!({"cuts":input.edit.cuts,"output":input.edit.output});
                    let saved = file
                        .update(
                            Some(input.revision),
                            ProjectEdit::SceneDetection(input.edit),
                        )
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision,"applied":applied})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::PointTrack(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    revision: u64,
                    request: liris::PointTrackRequest,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let input: Input = decode(&body, "Invalid point track options")?;
                let _worker = point_track_worker()?;
                let result = if preview {
                    let plan = file
                        .preview_point_track(input.revision, &input.request)
                        .map_err(ApiError::edit)?;
                    json!({"revision":input.revision,"plan":plan})
                } else {
                    let saved = file
                        .update(Some(input.revision), ProjectEdit::PointTrack(input.request))
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::AudioKeys(project, preview) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let request: liris::AudioKeyRequest = decode(&body, "Invalid audio key options")?;
                let result = if preview {
                    let plan = file.preview_audio_keys(&request).map_err(ApiError::edit)?;
                    json!({"revision":request.revision,"plan":plan})
                } else {
                    let saved = file.accept_audio_keys(request).map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::RecordAudio(project, recording) => {
                let (_, path) = self.map_project(project.as_deref())?;
                recording.finish(ProjectFile::new(path), body, cancelled)
            }
            Post::ImportMidi(split) => {
                let document = Document::from_midi(&body, split).map_err(render_error)?;
                let info = self.library.create(
                    imported_title_with_extensions(filename, &[".midi", ".mid"]),
                    document,
                )?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::MidiInfo(split) => {
                let import = liris::MidiImport::new(&body, split).map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, import.summary()))
            }
            Post::SetBeatSample(project, request) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = ProjectEdit::set_beat_sample(&body, &request.voice, request.options)
                    .map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(request.revision), edit)
                    .map_err(ApiError::edit)?;
                let mut reply = saved.document.read_beat_instruments();
                reply["revision"] = json!(saved.revision);
                Ok(json_reply(StatusCode::OK, reply))
            }
            Post::PlaceMidi(project, placement) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit =
                    ProjectEdit::place_midi(&body, &placement.id, placement.start, placement.split)
                        .map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(placement.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"place-midi"}),
                ))
            }
            Post::ImportAudio(format) => {
                if matches!(format, AudioFormat::M4a) {
                    let audio = liris::CodecTools::discover()
                        .and_then(|tools| {
                            tools.read_aac_cancellable(&body, || cancelled.load(Ordering::Relaxed))
                        })
                        .map_err(render_error)?;
                    let document = Document::from_wav(&audio.wav, crate::audio::DEFAULT_ID)
                        .map_err(render_error)?;
                    let info = self
                        .library
                        .create(imported_title(filename, ".m4a"), document)?;
                    let mut result = json!(info);
                    result["report"] = audio.report;
                    return Ok(json_reply(StatusCode::CREATED, result));
                }
                let document = match format {
                    AudioFormat::Wav | AudioFormat::Bwf => {
                        Document::from_wav(&body, crate::audio::DEFAULT_ID)
                    }
                    AudioFormat::Aiff => Document::from_aiff(&body, crate::audio::DEFAULT_ID),
                    AudioFormat::Flac => Document::from_flac(&body, crate::audio::DEFAULT_ID),
                    AudioFormat::M4a => unreachable!(),
                }
                .map_err(render_error)?;
                let title = match format {
                    AudioFormat::Wav | AudioFormat::Bwf => {
                        imported_title_with_extensions(filename, &[".wav", ".bwf"])
                    }
                    AudioFormat::Flac => imported_title(filename, ".flac"),
                    AudioFormat::M4a => unreachable!(),
                    AudioFormat::Aiff => {
                        imported_title_with_extensions(filename, &[".aiff", ".aif", ".aifc"])
                    }
                };
                let info = self.library.create(title, document)?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::PlaceAudio(format, project, options) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = match format {
                    AudioFormat::Wav | AudioFormat::Bwf => {
                        ProjectEdit::place_wav(&body, &options.id, options.start)
                    }
                    AudioFormat::Aiff => ProjectEdit::place_aiff(&body, &options.id, options.start),
                    AudioFormat::Flac => ProjectEdit::place_flac(&body, &options.id, options.start),
                    AudioFormat::M4a => {
                        let current_revision = ProjectFile::new(&path)
                            .read()
                            .map_err(ApiError::edit)?
                            .revision;
                        if current_revision != options.revision {
                            return Err(ApiError::edit(ProjectError::Conflict {
                                current_revision,
                            }));
                        }
                        let audio = liris::CodecTools::discover()
                            .and_then(|tools| {
                                tools.read_aac_cancellable(&body, || {
                                    cancelled.load(Ordering::Relaxed)
                                })
                            })
                            .map_err(render_error)?;
                        ProjectEdit::place_wav(&audio.wav, &options.id, options.start)
                    }
                }
                .map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(options.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"place"}),
                ))
            }
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_pdf(
        &self,
        action: Post,
        body: Bytes,
        filename: &str,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        match action {
            Post::PdfVerify(project) => {
                self.map_project(project.as_deref())?;
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is preparing other artwork. Try again.")
                })?;
                let report =
                    liris::verify_pdf_signatures(&body, || cancelled.load(Ordering::Relaxed))
                        .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::PdfSign(project) => {
                let payload: PdfSign = serde_json::from_slice(&body).map_err(|_| {
                    ApiError::invalid(
                        "Provide a PDF revision, local signing identity and passphrase",
                    )
                })?;
                let password = payload.password;
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != payload.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is preparing other artwork. Try again.")
                    })?;
                let bytes = base64::Engine::decode(
                    &base64::engine::general_purpose::STANDARD,
                    payload.identity,
                )
                .map_err(|_| ApiError::invalid("Provide a local PKCS#12 file of at most 1 MiB"))?;
                let signed = snapshot
                    .document
                    .export_signed_pdf(&bytes, &password, || cancelled.load(Ordering::Relaxed))
                    .map_err(render_error)?;
                attachment(
                    "application/pdf",
                    Bytes::from_owner(SlottedBody {
                        bytes: signed,
                        _slot: slot,
                    }),
                    &export_filename(&info.filename, None, "-signed.pdf"),
                )
            }
            Post::PdfUnlock(project) => {
                // A decode error can carry attacker-provided JSON keys or values.
                let payload: PdfUnlock = serde_json::from_slice(&body).map_err(|_| {
                    ApiError::invalid(
                        "Provide PDF data, password, revision and replacement consent",
                    )
                })?;
                let password = payload.password;
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let snapshot = file.read().map_err(ApiError::unavailable)?;
                if snapshot.revision != payload.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is preparing other artwork. Try again.")
                })?;
                let bytes = base64::Engine::decode(
                    &base64::engine::general_purpose::STANDARD,
                    payload.data,
                )
                .map_err(|_| ApiError::invalid("Provide a local encrypted PDF of at most 8 MiB"))?;
                let pdf = liris::PdfInput::read_protected(bytes, &password, || {
                    cancelled.load(Ordering::Relaxed)
                })
                .map_err(render_error)?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err(ApiError::invalid("Opening the protected PDF was cancelled"));
                }
                let saved = file
                    .update(
                        Some(payload.revision),
                        ProjectEdit::ImportPdf(pdf, payload.replace),
                    )
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision}),
                ))
            }
            Post::PdfProtect(project) => {
                let payload: PdfProtect = serde_json::from_slice(&body)
                    .map_err(|_| ApiError::invalid("Provide a PDF revision and open password"))?;
                let password = payload.password;
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != payload.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is preparing other artwork. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .export_protected_pdf(&password, || cancelled.load(Ordering::Relaxed))
                    .map_err(render_error)?;
                attachment(
                    "application/pdf",
                    Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                    &export_filename(&info.filename, None, "-protected.pdf"),
                )
            }
            Post::PdfBates(export) => pdf_bates::run(self, &body, export, cancelled),
            Post::PdfRecognize(project) => {
                let payload: PdfRecognition = decode(
                    &body,
                    "Provide PDF revision, page, language and optional DPI",
                )?;
                let (_, path) = self.map_project(project.as_deref())?;
                let project = ProjectFile::new(path);
                let snapshot = project.read().map_err(ApiError::unavailable)?;
                if snapshot.revision != payload.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is preparing other artwork. Try again.")
                })?;
                let prepared = snapshot
                    .document
                    .recognize_pdf(
                        &payload.page,
                        &payload.language,
                        payload.dpi.unwrap_or(liris::PDF_OCR_DEFAULT_DPI),
                        || cancelled.load(Ordering::Relaxed),
                    )
                    .map_err(render_error)?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err(ApiError::invalid("PDF OCR cancelled"));
                }
                let saved = project
                    .update(
                        Some(payload.revision),
                        ProjectEdit::InstallPdfOcr(Box::new(prepared)),
                    )
                    .map_err(ApiError::edit)?;
                let mut report = saved
                    .document
                    .read_pdf_ocr(&payload.page)
                    .map_err(render_error)?;
                report["revision"] = json!(saved.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::PublicationPress {
                project,
                revision,
                options,
                download,
            } => {
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is preparing other artwork. Try again.")
                    })?;
                if !download {
                    let report = snapshot
                        .document
                        .publication_press_report(&options, &body)
                        .map_err(render_error)?;
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"report":report}),
                    ));
                }
                let (bytes, _) = snapshot
                    .document
                    .export_publication_press(&options, &body, || cancelled.load(Ordering::Relaxed))
                    .map_err(render_error)?;
                attachment(
                    "application/pdf",
                    Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                    &export_filename(&info.filename, None, "-press.pdf"),
                )
            }
            Post::VectorPdf(request) => vector_pdf::import(self, request, body, filename),
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_project(&self, action: Post, body: Bytes) -> ApiResult<Reply> {
        match action {
            Post::ArtworkFind(project, action) => {
                artwork_find::post(self, project.as_deref(), &body, action)
            }
            Post::DocsFind(project, action) => {
                docs_find::post(self, project.as_deref(), &body, action)
            }
            Post::DocsCompare(project, accept) => {
                docs_compare::post(self, project.as_deref(), &body, accept)
            }
            Post::Preferences(request) => request.update(self, &body),
            Post::ProjectHandoff(project) => {
                project_handoff::update(self, project.as_deref(), &body)
            }
            Post::RevisionJump(project) => revisions::jump(self, project.as_deref(), &body),
            Post::RevisionReview(project, comment) => {
                revisions::update(self, project.as_deref(), comment, &body)
            }
            Post::NamedVersion(project) => {
                revisions::update_version(self, project.as_deref(), &body)
            }
            Post::Extension(request) => request.run(self, &body),
            Post::ProjectSync(request) => request.run(self, &body),
            Post::Organizations(request) => request.run(self, &body),
            Post::ActionRecipe(request) => request.run(self, &body),
            Post::PhotoActions(project) => {
                use crate::photo::actions::{Operation, Output, Request};
                let request: Request = decode(&body, "Invalid Photo action request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let slot = if matches!(&request.operation, Operation::Preview { .. }) {
                    Some(
                        Arc::clone(&self.png_exports)
                            .try_acquire_owned()
                            .map_err(|_| {
                                ApiError::unavailable(
                                    "Studio is rendering another export. Try again.",
                                )
                            })?,
                    )
                } else {
                    None
                };
                match crate::photo::actions::execute(&ProjectFile::new(path), request)
                    .map_err(ApiError::edit)?
                {
                    Output::Json(value) => Ok(json_reply(StatusCode::OK, value)),
                    Output::Png(bytes) => {
                        let body = Bytes::from_owner(SlottedBody {
                            bytes,
                            _slot: slot.expect("preview slot"),
                        });
                        Ok(response(StatusCode::OK, PNG, body))
                    }
                }
            }
            Post::Inspection(request) => request.execute(self, &body),
            Post::New => {
                let payload: NewProject =
                    decode(&body, "Provide a project name, width, and height")?;
                let (name, document) = payload.prepare()?;
                Ok(json_reply(
                    StatusCode::CREATED,
                    self.library.create(name, document)?,
                ))
            }
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_artwork(&self, action: Post, body: Bytes) -> ApiResult<Reply> {
        match action {
            Post::GradientPresets(project) => {
                gradient_presets::post(self, project.as_deref(), &body)
            }
            Post::ArtworkView(project) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    edit: liris::ArtworkViewEdit,
                }
                let input: Request = decode(&body, "Invalid saved artwork view edit")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let saved = ProjectFile::new(path)
                    .update(Some(input.revision), ProjectEdit::ArtworkView(input.edit))
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"views":saved.document.inspect_artwork_views()}),
                ))
            }
            Post::ArtworkGuides(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Preview {
                    revision: u64,
                    request: liris::GuideSnapRequest,
                }
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Edit {
                    revision: u64,
                    edit: liris::ArtworkGuideEdit,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let result = if preview {
                    let input: Preview = decode(&body, "Invalid layout guide snap request")?;
                    let plan = file
                        .preview_artwork_guide_snap(input.revision, &input.request)
                        .map_err(ApiError::edit)?;
                    json!({"revision":input.revision,"plan":plan})
                } else {
                    let input: Edit = decode(&body, "Invalid layout guide edit")?;
                    let board = input.edit.board().to_owned();
                    let saved = file
                        .update(Some(input.revision), ProjectEdit::ArtworkGuides(input.edit))
                        .map_err(ApiError::edit)?;
                    let guides = saved
                        .document
                        .artwork_guides(&board)
                        .map_err(ApiError::invalid)?;
                    json!({"revision":saved.revision,"board":board,"guide_count":guides.len(),"guides":guides})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::DrawPerspective(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    edit: liris::DrawPerspectiveEdit,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let request: Request = decode(&body, "Invalid Draw perspective request")?;
                let result = if preview {
                    let projection = file
                        .preview_draw_perspective(request.revision, &request.edit)
                        .map_err(ApiError::edit)?;
                    json!({"revision":request.revision,"projection":projection})
                } else {
                    let saved = file
                        .update(
                            Some(request.revision),
                            ProjectEdit::DrawPerspective(request.edit),
                        )
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::PreviewStrokeOutline(project) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request: StrokeOutlineRequest = decode(&body, "Invalid stroke outline")?;
                let outline = ProjectFile::new(path)
                    .preview_outline_stroke(request.revision, &request.id)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":request.revision,"outline":outline}),
                ))
            }
            Post::SimplifyPath(project, preview) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let request: SimplifyPathRequest = decode(&body, "Invalid path simplification")?;
                if preview {
                    let plan = file
                        .preview_simplify_path(request.revision, &request.id, request.options)
                        .map_err(ApiError::edit)?;
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":request.revision,"simplification":plan}),
                    ));
                }
                let saved = file
                    .update(
                        Some(request.revision),
                        ProjectEdit::SimplifyPath(request.id, request.options),
                    )
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision}),
                ))
            }
            Post::SelectionTransfer(project, action) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                match action {
                    SelectionTransfer::ExportReview | SelectionTransfer::Export => {
                        let request: liris::SelectionExportRequest =
                            decode(&body, "Invalid selection export request")?;
                        if matches!(action, SelectionTransfer::ExportReview) {
                            let review = file
                                .review_selection_export(&request)
                                .map_err(ApiError::edit)?;
                            return Ok(json_reply(StatusCode::OK, json!(review)));
                        }
                        let content_type = match request.format {
                            liris::SelectionExportFormat::Png => PNG,
                            liris::SelectionExportFormat::Svg => SVG,
                            liris::SelectionExportFormat::Pdf => "application/pdf",
                        };
                        let bytes = file.export_selection(&request).map_err(ApiError::edit)?;
                        Ok(response(StatusCode::OK, content_type, bytes))
                    }
                    SelectionTransfer::Copy => {
                        let request: CopySelectionRequest =
                            decode(&body, "Invalid copy selection")?;
                        let bytes = file
                            .copy_selection(&request.ids, Some(request.revision))
                            .map_err(ApiError::edit)?;
                        Ok(response(StatusCode::OK, JSON, bytes))
                    }
                    SelectionTransfer::Preview | SelectionTransfer::Paste => {
                        let request: PasteSelectionRequest =
                            decode(&body, "Invalid paste selection")?;
                        let bytes = serde_json::to_vec(&request.selection)
                            .map_err(|_| ApiError::invalid("Invalid selection JSON"))?;
                        let plan = match action {
                            SelectionTransfer::Preview => file.preview_paste_selection(
                                request.revision,
                                &bytes,
                                request.offset,
                            ),
                            _ => file.paste_selection(request.revision, &bytes, request.offset),
                        }
                        .map_err(ApiError::edit)?;
                        Ok(json_reply(StatusCode::OK, json!(plan)))
                    }
                }
            }
            Post::Font {
                preview: false,
                sample,
                ..
            } => {
                let info = liris::inspect_font(&body, &sample).map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, info))
            }
            Post::Font {
                preview: true,
                sample,
                axes,
            } => {
                let svg =
                    liris::preview_font_with_axes(&body, &sample, &axes).map_err(render_error)?;
                Ok(response(StatusCode::OK, SVG, svg))
            }
            Post::PreviewColors(project) => {
                let request: PreviewColors = decode(&body, "Invalid color import preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let preview = crate::canvas::preview_color_import(&snapshot, &request.json)
                    .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, preview))
            }
            Post::Prototype(project) => {
                let request: PrototypeRequest = decode(&body, "Invalid prototype request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let start = request.start.as_deref();
                let output = match (request.clicks, request.events, request.steps) {
                    (None, Some(events), None) => {
                        crate::canvas::preview_prototype_events(&snapshot, start, &events)
                    }
                    (Some(clicks), None, None) => {
                        crate::canvas::preview_prototype(&snapshot, start, &clicks)
                    }
                    (None, None, Some(steps)) => {
                        crate::canvas::preview_prototype_steps(&snapshot, start, &steps)
                    }
                    _ => {
                        return Err(ApiError::invalid(
                            "Provide exactly one of clicks, events or steps for a prototype preview.",
                        ));
                    }
                }
                .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, output))
            }
            Post::PreviewDrawObjectBlend(project) => {
                let request: crate::object_blend_cli::PreviewRequest =
                    decode(&body, "Invalid Draw object blend preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut report = snapshot
                    .document
                    .preview_draw_object_blend(request.edit, request.board.as_deref())
                    .map_err(render_error)?;
                report["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::PositionVelocity(project, apply) => {
                let request = decode(&body, "Invalid position velocity request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let (revision, plan) =
                    crate::position_velocity_cli::review(&ProjectFile::new(path), request, apply)
                        .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":revision,"plan":plan}),
                ))
            }
            Post::PreviewDrawKeyShift(project) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request: PreviewDrawKeyShift = decode(&body, "Invalid Draw key shift preview")?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let plan = snapshot
                    .document
                    .preview_draw_key_shift(request.scene.as_deref(), &request.edit)
                    .map_err(ApiError::invalid)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":snapshot.revision,"plan":plan}),
                ))
            }
            Post::PreviewUnpackComposition(project) => {
                use base64::{Engine, engine::general_purpose::STANDARD};
                let request: PreviewUnpackComposition =
                    decode(&body, "Invalid composition unpack preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let snapshot = file.read().map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let (png, plan) = snapshot
                    .document
                    .preview_unpack_composition_frame(&request.id, request.frame)
                    .map_err(render_error)?;
                let current = file.read().map_err(ApiError::unavailable)?.revision;
                if current != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: current,
                    }));
                }
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":request.revision,"frame":request.frame,
                    "plan":plan,"png":STANDARD.encode(png)}),
                ))
            }
            Post::PreviewEdit(project) => {
                let request: PreviewEdit = decode(&body, "Invalid edit preview body")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut preview = snapshot
                    .document
                    .preview_edit(request.change)
                    .map_err(render_error)?;
                preview["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, preview))
            }
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_exchange(
        &self,
        action: Post,
        body: Bytes,
        filename: &str,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        match action {
            Post::AssetLink(request) => request.run(self, &body, filename),
            Post::SketchDesign(allow_loss) => {
                let source = liris::PreparedSketchDesign::read(&body).map_err(render_error)?;
                let report = source.report().clone();
                if let Some(allow_loss) = allow_loss {
                    let document = source.into_document(allow_loss).map_err(render_error)?;
                    let project = self
                        .library
                        .create(imported_title(filename, ".sketch"), document)?;
                    Ok(json_reply(
                        StatusCode::CREATED,
                        json!({"project":project,"report":report}),
                    ))
                } else {
                    Ok(json_reply(StatusCode::OK, json!({"report":report})))
                }
            }
            Post::InspectPenpot => {
                let report = Document::inspect_penpot(&body).map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, json!({"report":report})))
            }
            Post::ImportPenpot(allow_loss) => {
                let (document, report) =
                    Document::import_penpot(&body, allow_loss).map_err(render_error)?;
                let project = self
                    .library
                    .create(imported_title(filename, ".penpot"), document)?;
                Ok(json_reply(
                    StatusCode::CREATED,
                    json!({"project":project,"report":report}),
                ))
            }
            Post::RefreshPenpotLibrary(project, revision, allow_loss) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let current = file.read().map_err(ApiError::unavailable)?;
                check_penpot_revision(current.revision, revision)?;
                let source = liris::PreparedPenpot::read(&body, true).map_err(render_error)?;
                let report = source
                    .preview_library_refresh(&current.document)
                    .map_err(render_error)?;
                let mut result = json!({"revision":current.revision,"refresh":report});
                if let Some(allow_loss) = allow_loss {
                    let saved = file
                        .update(
                            Some(revision),
                            ProjectEdit::RefreshPenpotLibrary(Box::new(source), allow_loss),
                        )
                        .map_err(ApiError::edit)?;
                    result["revision"] = json!(saved.revision);
                    result["action"] = json!("refresh-penpot-library");
                }
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::PlacePenpot(project, revision, library_only, allow_loss) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let project = ProjectFile::new(path);
                let current = project.read().map_err(ApiError::unavailable)?;
                check_penpot_revision(current.revision, revision)?;
                let source =
                    liris::PreparedPenpot::read(&body, library_only).map_err(render_error)?;
                let report = source.placement_report(&current.document);
                if let Some(allow_loss) = allow_loss {
                    let saved = project
                        .update(
                            Some(revision),
                            ProjectEdit::PlacePenpot(Box::new(source), allow_loss),
                        )
                        .map_err(ApiError::edit)?;
                    Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":saved.revision,"report":report}),
                    ))
                } else {
                    let collisions = source.collisions(&current.document);
                    Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"report":report,"collisions":collisions}),
                    ))
                }
            }
            Post::NativeIdmlRendition(uid) => {
                let raster =
                    liris::extract_indesign_cached_raster(&body, uid).map_err(render_error)?;
                let info = raster.info();
                let name = format!("indd-cached-{uid}.{}", info.extension());
                attachment(info.media_type, raster.into_bytes(), &name)
            }
            Post::NativeIdmlStories(save) => {
                let (prepared, provenance) =
                    liris::PreparedIdml::read_native(&body).map_err(render_error)?;
                let report = prepared.report();
                if save {
                    let document = prepared.document(true).map_err(render_error)?;
                    let project = self.library.create(
                        imported_title_with_extensions(filename, &[".indd", ".indt"]),
                        document,
                    )?;
                    Ok(json_reply(
                        StatusCode::CREATED,
                        json!({"project":project,"report":report,"native_provenance":provenance}),
                    ))
                } else {
                    prepared.validate().map_err(render_error)?;
                    Ok(json_reply(
                        StatusCode::OK,
                        json!({"report":report,"native_provenance":provenance}),
                    ))
                }
            }
            Post::InspectIdml(page, recover) => {
                let decoded = percent_decode_str(filename).decode_utf8_lossy();
                let native_name = std::path::Path::new(decoded.as_ref())
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        ["indd", "indt"]
                            .iter()
                            .any(|value| extension.eq_ignore_ascii_case(value))
                    });
                if liris::is_indesign_binary(&body)
                    || native_name && !body.starts_with(b"PK\x03\x04")
                {
                    if recover {
                        return Err(ApiError::invalid(
                            "Editable text recovery requires an IDML package",
                        ));
                    }
                    let report = liris::inspect_indesign_page(&body, page).map_err(render_error)?;
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"native_indesign": report}),
                    ));
                }
                if page.is_some() {
                    return Err(ApiError::invalid(
                        "Page preview selection requires a native INDD or INDT file",
                    ));
                }
                let prepared = liris::PreparedIdml::read_with_recovery(&body, recover)
                    .map_err(render_error)?;
                prepared.validate().map_err(render_error)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"report": prepared.report()}),
                ))
            }
            Post::ImportIdml(allow_loss, recover) => {
                let prepared = liris::PreparedIdml::read_with_recovery(&body, recover)
                    .map_err(render_error)?;
                let report = prepared.report();
                let document = prepared.document(allow_loss).map_err(render_error)?;
                let project = self.library.create(
                    imported_title_with_extensions(filename, &[".idml", ".indd", ".indt"]),
                    document,
                )?;
                Ok(json_reply(
                    StatusCode::CREATED,
                    json!({"project": project, "report": report}),
                ))
            }
            Post::PublicationPackage(project, export) => {
                let request: crate::canvas::package::Request =
                    decode(&body, "Invalid publication package request")?;
                if request.plan.is_some() != export {
                    return Err(ApiError::invalid(
                        "Review the publication package before exporting it",
                    ));
                }
                let slot = Arc::clone(&self.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is preparing another document. Try again.")
                    })?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path).read().map_err(|_| {
                    ApiError::unavailable("The current publication could not be read")
                })?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let is_cancelled = || cancelled.load(Ordering::Relaxed);
                if let Some(plan) = request.plan {
                    let (bytes, _) = snapshot
                        .export_publication_package(request.options, &plan, is_cancelled)
                        .map_err(render_error)?;
                    let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                    attachment("application/zip", body, "publication-package.zip")
                } else {
                    let report = snapshot
                        .preview_publication_package(request.options, is_cancelled)
                        .map_err(render_error)?;
                    Ok(json_reply(StatusCode::OK, report))
                }
            }
            Post::FontSession(project, exporting) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request: crate::fonts_cli::activation::Request =
                    serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if exporting {
                    let plan = request.plan.as_deref().ok_or_else(|| {
                        ApiError::invalid("Supply the reviewed font session plan")
                    })?;
                    let slot = Arc::clone(&self.png_exports)
                        .try_acquire_owned()
                        .map_err(|_| {
                            ApiError::unavailable("Studio is handling another export. Try again.")
                        })?;
                    let bytes = snapshot
                        .export_font_session(&request.fonts, plan, request.acknowledge_rights)
                        .map_err(render_error)?;
                    return attachment(
                        "application/zip",
                        Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
                        "font-session.zip",
                    );
                }
                if request.plan.is_some() || request.acknowledge_rights {
                    return Err(ApiError::invalid(
                        "Preview takes only revision and selected font faces",
                    ));
                }
                let report = snapshot
                    .preview_font_session(&request.fonts)
                    .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::PublicationRelinkBatch(project, revision, applying) => {
                use base64::{Engine, engine::general_purpose::STANDARD};

                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct BatchRequest {
                    files: Value,
                    #[serde(default)]
                    plan: Option<String>,
                    uses: Option<Vec<String>>,
                    proof_page: Option<String>,
                }
                let payload: BatchRequest =
                    serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                if applying && payload.proof_page.is_some() {
                    return Err(ApiError::invalid(
                        "A page proof is available only during preview",
                    ));
                }
                if payload.plan.is_some() != applying {
                    return Err(ApiError::invalid(
                        "Applying an artwork batch requires its reviewed plan",
                    ));
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let _worker = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable(
                            "Studio is processing another artwork proof. Try again.",
                        )
                    })?;
                let selection =
                    liris::ArtworkSelection::read_json(payload.files).map_err(ApiError::invalid)?;
                let selection = if let Some(uses) = payload.uses {
                    selection.with_uses(uses).map_err(ApiError::invalid)?
                } else {
                    selection
                };
                let project = ProjectFile::new(path);
                let report = if let Some(plan) = payload.plan {
                    if plan.len() != 64 || !plan.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return Err(ApiError::invalid("Invalid reviewed artwork plan"));
                    }
                    let saved = project
                        .update_cancellable(
                            revision,
                            ProjectEdit::RelinkPublicationBatch(selection, plan),
                            || cancelled.load(Ordering::Relaxed),
                        )
                        .map_err(ApiError::edit)?;
                    let mut report = saved
                        .document
                        .publication_imported_artwork()
                        .map_err(ApiError::invalid)?;
                    report["revision"] = json!(saved.revision);
                    report
                } else {
                    let (mut report, proof) = project
                        .preview_publication_artwork_page(
                            revision,
                            &selection,
                            payload.proof_page.as_deref(),
                        )
                        .map_err(ApiError::edit)?;
                    if let Some(proof) = proof {
                        report["proof"] =
                            json!({"page":payload.proof_page,"png":STANDARD.encode(proof)});
                    }
                    report
                };
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::PublicationCachedArtworkBatch {
                project,
                revision,
                ids,
                plan,
                proof_page,
                allow_partial_page,
            } => {
                let (_, path) = self.map_project(project.as_deref())?;
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let (mut report, png) = ProjectFile::new(path)
                    .publication_cached_artwork_batch_with_options(
                        revision,
                        &ids,
                        &body,
                        plan.as_deref(),
                        liris::NativeArtworkBatchOptions {
                            proof_page: proof_page.as_deref(),
                            allow_partial_page,
                        },
                        || cancelled.load(Ordering::Relaxed),
                    )
                    .map_err(ApiError::edit)?;
                if let Some(png) = png {
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    report["proof"] = json!({"page":proof_page,"png":STANDARD.encode(png)});
                }
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::PublicationCachedArtwork(project, revision, id, plan) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let (mut report, png) = ProjectFile::new(path)
                    .publication_cached_artwork(
                        revision,
                        &id,
                        &body,
                        plan.as_deref(),
                        plan.is_none(),
                        || cancelled.load(Ordering::Relaxed),
                    )
                    .map_err(ApiError::edit)?;
                if let Some(png) = png {
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    report["proof_png"] = json!(STANDARD.encode(png));
                }
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::PublicationRelinkPreview(project, revision, id) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .preview_publication_relink(&id, &body)
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                Ok(response(StatusCode::OK, PNG, body))
            }
            Post::PlaceIdml(project, revision, allow_loss, recover) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let prepared = liris::PreparedIdml::read_with_recovery(&body, recover)
                    .map_err(render_error)?;
                let report = prepared.report();
                let saved = ProjectFile::new(path)
                    .update(Some(revision), ProjectEdit::PlaceIdml(prepared, allow_loss))
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision": saved.revision, "report": report}),
                ))
            }
            Post::ImportSvg => {
                let svg = std::str::from_utf8(&body).map_err(ApiError::invalid)?;
                let document = Document::from_svg(svg)
                    .map_err(|error| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error))?;
                let name = imported_title(filename, ".svg");
                Ok(json_reply(
                    StatusCode::CREATED,
                    self.library.create(name, document)?,
                ))
            }
            Post::ImportSheet(format, project, options) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = ProjectEdit::import_sheet(
                    &body,
                    format,
                    &options.id,
                    options.name.as_deref(),
                    options.as_text,
                )
                .map_err(ApiError::edit)?;
                let snapshot = ProjectFile::new(path)
                    .update(Some(options.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({
                        "revision":snapshot.revision,"action":"import-sheet","sheet":options.id
                    }),
                ))
            }
            Post::ImportDelimited(format) => {
                let suffix = match format {
                    Delimiter::Csv => ".csv",
                    Delimiter::Tsv => ".tsv",
                };
                let document =
                    Document::from_delimited(&body, format, crate::docs_cli::FIRST_SHEET_NAME)
                        .map_err(render_error)?;
                let info = self
                    .library
                    .create(imported_title(filename, suffix), document)?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::ImportTxt
            | Post::ImportDocx
            | Post::ImportIndexedDocx
            | Post::ImportOdt
            | Post::ImportRtf
            | Post::ImportLegacyDoc
            | Post::ImportXlsx { .. }
            | Post::ImportXlsm { .. }
            | Post::ImportOds
            | Post::ImportPptx
            | Post::ImportPotx
            | Post::ImportPpsx => {
                let (document, suffix) = match action {
                    Post::ImportIndexedDocx => (Document::from_indexed_docx(&body), ".docx"),
                    Post::ImportDocx => (Document::from_docx(&body), ".docx"),
                    Post::ImportOdt => (Document::from_odt(&body), ".odt"),
                    Post::ImportRtf => (Document::from_rtf(&body), ".rtf"),
                    Post::ImportLegacyDoc => (Document::from_legacy_doc(&body), ".doc"),
                    Post::ImportOds => (Document::from_ods(&body), ".ods"),
                    Post::ImportXlsm {
                        without_charts,
                        without_tables,
                        preserve_vba,
                    } => (
                        Document::from_xlsm(&body, without_charts, without_tables, preserve_vba),
                        ".xlsm",
                    ),
                    Post::ImportXlsx {
                        without_charts,
                        without_tables,
                    } => (
                        Document::from_xlsx_with_options(&body, without_charts, without_tables),
                        ".xlsx",
                    ),
                    Post::ImportPptx => (Document::from_pptx(&body), ".pptx"),
                    Post::ImportPotx => (Document::from_pptx(&body), ".potx"),
                    Post::ImportPpsx => (Document::from_pptx(&body), ".ppsx"),
                    _ => (Document::from_txt(&body), ".txt"),
                };
                let info = self.library.create(
                    imported_title(filename, suffix),
                    document.map_err(render_error)?,
                )?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::PreviewOutline(project) => {
                let request: PreviewOutline = decode(&body, "Invalid slide outline preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let preview = crate::docs_cli::preview_outline(
                    &snapshot,
                    &request.text,
                    request.format.as_deref().unwrap_or("auto"),
                    request.after.as_deref(),
                )
                .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, preview))
            }
            Post::ExportSlideImages(project) => {
                let request: SlideImagesRequest = decode(&body, "Invalid slide images request")?;
                let options = liris::SlideImagesOptions {
                    slides: request.slides.as_deref(),
                    include_hidden: request.include_hidden,
                    format: crate::docs_cli::slide_images_format(
                        &request.format,
                        request.transparent,
                    )
                    .map_err(ApiError::invalid)?,
                    scale: request.scale,
                };
                if !(1..=liris::SLIDE_IMAGE_MAX_SCALE).contains(&options.scale) {
                    return Err(ApiError::invalid("Slide image scale must be 1 through 4"));
                }
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .export_slides_images_cancellable(options, || cancelled.load(Ordering::Relaxed))
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(
                    "application/zip",
                    body,
                    &export_filename(&info.filename, None, "-slide-images.zip"),
                )
            }
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_video(
        &self,
        action: Post,
        body: Bytes,
        filename: &str,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        match action {
            Post::DrawAnimation(request) => request.run(self, body, filename),
            Post::AnimationExchange(request) => request.handle(self, &body),
            Post::Aaf(request) => request.handle(self, &body, filename),
            Post::RecordingProxy(project, revision) => {
                let operation = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::proxy::execute(
                    &ProjectFile::new(path),
                    operation,
                    Some(revision),
                    Default::default(),
                    cancelled,
                    |_| {},
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::RecordingSlate(project, revision) => {
                let operation = decode(&body, "Invalid recording slate request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::recording_slate::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    operation,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::Recordings(project, revision) => {
                let operation = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::recordings::execute(
                    operation,
                    Some(&ProjectFile::new(path)),
                    Some(revision),
                    None,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::RecordingPreview(project, revision) => {
                static WORKER: std::sync::Mutex<()> = std::sync::Mutex::new(());
                let options = decode(&body, "Invalid recording preview request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let _worker = WORKER.try_lock().map_err(|_| {
                    ApiError::invalid("Studio is already decoding a recording preview. Try again.")
                })?;
                let result = crate::video::recording_preview::studio(
                    &ProjectFile::new(path),
                    revision,
                    options,
                    &mut || cancelled.load(Ordering::Relaxed),
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::Transcripts(project, revision) => {
                let operation = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::transcripts::execute(
                    &ProjectFile::new(path),
                    revision,
                    operation,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::Speech(project, revision) => {
                let request = decode(&body, "Invalid transcript selection request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::speech::execute(
                    &ProjectFile::new(path),
                    revision,
                    request,
                    None,
                    &mut || cancelled.load(std::sync::atomic::Ordering::Relaxed),
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::EpisodeAudio(project, revision) => {
                let request = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::episode_audio::studio(
                    &ProjectFile::new(path),
                    revision,
                    request,
                    &mut || cancelled.load(Ordering::Relaxed),
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::ProductInsert(project, revision) => {
                let input: crate::video::product_insert::StudioRequest =
                    decode(&body, "Invalid product insert operation")?;
                let (_, target) = self.map_project(project.as_deref())?;
                let selected =
                    (!input.source_project.is_empty()).then_some(input.source_project.as_str());
                let (_, source) = self.map_project(selected)?;
                let result = crate::video::product_insert::execute(
                    &ProjectFile::new(target),
                    revision,
                    &ProjectFile::new(source),
                    input.source_revision,
                    input.operation,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::EpisodeGraphics(project, revision) => {
                let request = decode(&body, "Invalid episode graphics operation")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::episode_graphics::execute(
                    &ProjectFile::new(path),
                    revision,
                    request,
                    None,
                    &mut || cancelled.load(std::sync::atomic::Ordering::Relaxed),
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::EpisodePublication(project, revision) => {
                let request = decode(&body, "Invalid episode publication operation")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::episode_publication::execute(
                    &ProjectFile::new(path),
                    revision,
                    request,
                    None,
                    &mut || cancelled.load(std::sync::atomic::Ordering::Relaxed),
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::EpisodeBrand(project, revision) => {
                let request = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result =
                    crate::canvas::brand::execute(&ProjectFile::new(path), Some(revision), request)
                        .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::Episode(project, revision) => {
                let request = decode(&body, "Invalid episode review request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let result = crate::video::episode::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    request,
                    None,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::EpisodeDelivery(project) => {
                let request = decode(&body, "Invalid episode delivery request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let _slot = self.render_jobs.clone().try_acquire_owned().map_err(|_| {
                    ApiError::unavailable("Studio is already processing a render or download")
                })?;
                let verified = crate::video::episode_delivery::execute(&path, request, None, None)
                    .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, verified))
            }
            Post::EpisodePackage(project, revision) => {
                let request: crate::video::episode_package::Request =
                    decode(&body, "Invalid episode package request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let thumbnail = request
                    .thumbnail
                    .as_ref()
                    .map(|thumbnail| {
                        let (_, path) = self.library.project(&thumbnail.project)?;
                        Ok::<_, ApiError>((path, thumbnail.revision))
                    })
                    .transpose()?;
                let _slot = self.render_jobs.clone().try_acquire_owned().map_err(|_| {
                    ApiError::unavailable("Studio is already processing a render or download")
                })?;
                let result = crate::video::episode_package::execute(
                    &path,
                    revision,
                    &request.id,
                    &request.folder,
                    None,
                    thumbnail
                        .as_ref()
                        .map(|(path, revision)| (path.as_path(), *revision)),
                    matches!(
                        request.action,
                        crate::video::episode_package::Action::Export
                    ),
                    &mut || cancelled.load(Ordering::Relaxed),
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::EpisodeRender(project) => {
                let request = decode(&body, "Invalid episode render request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                match crate::video::episode_render::execute(&path, request, None, true) {
                    Ok(result) => Ok(json_reply(StatusCode::OK, result)),
                    Err(error) if error.starts_with("Project revision conflict") => {
                        let current = ProjectFile::new(&path)
                            .read()
                            .map_err(ApiError::unavailable)?;
                        Err(ApiError::edit(ProjectError::Conflict {
                            current_revision: current.revision,
                        }))
                    }
                    Err(error) => Err(render_error(error)),
                }
            }
            Post::RenderQueue(project) => {
                #[derive(serde::Deserialize)]
                #[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
                enum Action {
                    Enqueue {
                        revision: u64,
                        spec: liris::render_queue::RenderSpec,
                    },
                    Run {
                        id: String,
                    },
                    Cancel {
                        id: String,
                    },
                    Remove {
                        id: String,
                    },
                }
                let action: Action = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let queue = liris::render_queue::RenderQueue::new(&path).map_err(render_error)?;
                let result = match action {
                    Action::Enqueue { revision, spec } => {
                        let snapshot = ProjectFile::new(&path)
                            .read()
                            .map_err(ApiError::unavailable)?;
                        if snapshot.revision != revision {
                            return Err(ApiError::edit(ProjectError::Conflict {
                                current_revision: snapshot.revision,
                            }));
                        }
                        let job = match queue.enqueue(revision, spec) {
                            Ok(job) => job,
                            Err(error) if error.starts_with("project revision conflict") => {
                                let snapshot = ProjectFile::new(&path)
                                    .read()
                                    .map_err(ApiError::unavailable)?;
                                return Err(ApiError::edit(ProjectError::Conflict {
                                    current_revision: snapshot.revision,
                                }));
                            }
                            Err(error) => return Err(render_error(error)),
                        };
                        json!(job)
                    }
                    Action::Run { id } => {
                        let _slot = self.render_jobs.clone().try_acquire_owned().map_err(|_| {
                            ApiError::unavailable("Studio is already running a render job")
                        })?;
                        json!(queue.run(&id).map_err(render_error)?)
                    }
                    Action::Cancel { id } => json!(queue.cancel(&id).map_err(render_error)?),
                    Action::Remove { id } => {
                        queue.remove(&id).map_err(render_error)?;
                        json!({"removed":id})
                    }
                };
                Ok(json_reply(StatusCode::OK, result))
            }

            Post::PlaceMov(project, options) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let project = ProjectFile::new(path);
                let prepare = if options.compressed || liris::CodecTools::is_h264_container(&body) {
                    let current_revision = project.read().map_err(ApiError::edit)?.revision;
                    if current_revision != options.revision {
                        return Err(ApiError::edit(ProjectError::Conflict { current_revision }));
                    }
                    ProjectEdit::place_mp4
                } else {
                    ProjectEdit::place_mov
                };
                let edit = prepare(
                    &body,
                    &options.id,
                    options.start,
                    options.from,
                    options.to,
                    options.silent,
                )
                .map_err(ApiError::edit)?;
                let saved = project
                    .update(Some(options.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"place-mov"}),
                ))
            }
            Post::PlaceSequence(project) => {
                let upload: crate::video::sequence::Upload =
                    decode(&body, "Expected PNG sequence placement details")?;
                let revision = upload.revision;
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = upload.edit().map_err(render_error)?;
                let saved = ProjectFile::new(path)
                    .update(Some(revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"place-sequence"}),
                ))
            }
            Post::InspectTimeline => {
                let timeline = Document::prepare_timeline_zip(&body, None).map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, timeline.report().clone()))
            }
            Post::ImportTimeline(allow_loss) => {
                let timeline = Document::prepare_timeline_zip(&body, None).map_err(render_error)?;
                let document = timeline.into_document(allow_loss).map_err(render_error)?;
                let title =
                    imported_title_with_extensions(filename, &[".fcpxml.zip", ".otio.zip", ".zip"]);
                let info = self.library.create(title, document)?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::ImportOtio => {
                let document = Document::from_otio(&body).map_err(render_error)?;
                let title = imported_title_with_extensions(filename, &[".otio.zip", ".zip"]);
                let info = self.library.create(title, document)?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::ImportMov if !liris::CodecTools::is_h264_container(&body) => {
                let document = Document::from_mov(&body, crate::video::movie_import::DEFAULT_ID)
                    .map_err(render_error)?;
                let info = self
                    .library
                    .create(imported_title(filename, ".mov"), document)?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::ImportMov | Post::ImportMp4 => {
                let movie = liris::CodecTools::discover()
                    .and_then(|tools| {
                        tools.read_movie_cancellable(
                            &body,
                            crate::video::movie_import::DEFAULT_ID,
                            true,
                            || cancelled.load(Ordering::Relaxed),
                        )
                    })
                    .map_err(render_error)?;
                let info = self.library.create(
                    imported_title_with_extensions(filename, &[".mp4", ".mov"]),
                    movie.document,
                )?;
                let mut result = json!(info);
                result["report"] = movie.report;
                Ok(json_reply(StatusCode::CREATED, result))
            }
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_photo(
        &self,
        action: Post,
        body: Bytes,
        filename: &str,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        match action {
            Post::EpisodeThumbnail(project, revision) => {
                let request = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let outcome = crate::photo::thumbnail::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    request,
                    None,
                    &mut || cancelled.load(Ordering::Relaxed),
                )
                .map_err(ApiError::edit)?;
                match outcome {
                    crate::photo::thumbnail::Outcome::Json(data) => {
                        Ok(json_reply(StatusCode::OK, data))
                    }
                    crate::photo::thumbnail::Outcome::New(document) => {
                        let title = document
                            .thumbnail_provenance()
                            .expect("thumbnail project")
                            .variant
                            .clone();
                        Ok(json_reply(
                            StatusCode::CREATED,
                            self.library.create(title, *document)?,
                        ))
                    }
                }
            }
            Post::ImportLayeredPhoto(format) => {
                let document = format.document(&body).map_err(render_error)?;
                let info = self
                    .library
                    .create(imported_title(filename, format.extension()), document)?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::ImportDepthPhoto => {
                let document = Document::from_depth_photo(&body, None).map_err(render_error)?;
                let title = imported_title_with_extensions(
                    filename,
                    &[".png", ".jpg", ".jpeg", ".tif", ".tiff", ".hdr", ".rgbe"],
                );
                Ok(json_reply(
                    StatusCode::CREATED,
                    self.library.create(title, document)?,
                ))
            }
            Post::ImportRaster(format) => {
                let document = format
                    .document(&body, crate::photo::DEFAULT_ID)
                    .map_err(render_error)?;
                let name = match format {
                    RasterInput::Png => imported_title(filename, ".png"),
                    RasterInput::Jpeg => {
                        imported_title_with_extensions(filename, &[".jpg", ".jpeg"])
                    }
                };
                Ok(json_reply(
                    StatusCode::CREATED,
                    self.library.create(name, document)?,
                ))
            }
            Post::PlaceRaster(format, project, options) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = format
                    .edit(&body, &options.id, options.x, options.y)
                    .map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(options.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"place"}),
                ))
            }
            Post::PlaceSmartStack(project, options) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let project = ProjectFile::new(path);
                let snapshot = project.read().map_err(ApiError::unavailable)?;
                if snapshot.revision != options.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let exposures = stack_upload(&body)?;
                let _slot = self.png_exports.try_acquire().map_err(|_| {
                    ApiError::unavailable("Studio is rendering another export. Try again.")
                })?;
                let edit = ProjectEdit::place_smart_stack(
                    &exposures,
                    liris::SmartStackMode::Median,
                    &options.id,
                    options.x,
                    options.y,
                )
                .map_err(ApiError::edit)?;
                let saved = project
                    .update(Some(options.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"place-smart-stack"}),
                ))
            }
            Post::SmartObject {
                project,
                id,
                revision,
                origin,
            } => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = match origin {
                    Some((x, y)) => ProjectEdit::place_smart(&body, &id, x, y),
                    None => ProjectEdit::replace_smart(&body, &id),
                };
                let saved = ProjectFile::new(path)
                    .update(Some(revision), edit.map_err(ApiError::edit)?)
                    .map_err(ApiError::edit)?;
                let action = if origin.is_some() {
                    "place-smart"
                } else {
                    "replace-smart"
                };
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":action}),
                ))
            }
            Post::PreviewDevelopment(project) => {
                let request: PhotoDevelopmentRequest =
                    decode(&body, "Invalid photo development preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .preview_development(request.into_edit()?)
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                Ok(response(StatusCode::OK, PNG, body))
            }
            Post::PreviewPhotoMaskRefinement(project) => {
                use base64::{Engine as _, engine::general_purpose::STANDARD};
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct RefineMask {
                    revision: u64,
                    id: String,
                    operation: liris::MaskRefinement,
                }
                let request: RefineMask = decode(&body, "Invalid mask refinement request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let slot = self.png_exports.clone().try_acquire_owned().map_err(|_| {
                    ApiError::unavailable("Studio is rendering artwork. Try again.")
                })?;
                let saved = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if saved.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: saved.revision,
                    }));
                }
                let reviewed = saved
                    .document
                    .preview_mask_refinement(&request.id, request.operation, true)
                    .map_err(render_error)?;
                let [before, after] = reviewed.proof.expect("requested mask proof");
                let data = json!({"revision":request.revision,"changed":reviewed.report.changed(),
                    "report":reviewed.report,"before_png":STANDARD.encode(before),"after_png":STANDARD.encode(after)});
                let bytes = serde_json::to_vec(&data).map_err(ApiError::unavailable)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                Ok(response(StatusCode::OK, JSON, body))
            }
            Post::PreviewPhotoMaskEffect(project) => {
                let request: PhotoMaskEffectRequest =
                    decode(&body, "Invalid Photo mask effect review")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if let Some(id) = request.image {
                    let slot = Arc::clone(&self.png_exports)
                        .try_acquire_owned()
                        .map_err(|_| {
                            ApiError::unavailable("Studio is rendering another export. Try again.")
                        })?;
                    let bytes = snapshot
                        .document
                        .render_photo_mask_effect_preview(&request.request, &id, request.before)
                        .map_err(render_error)?;
                    let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                    return Ok(response(StatusCode::OK, PNG, body));
                }
                if request.before {
                    return Err(ApiError::invalid(
                        "Choose a target photo for the saved image preview",
                    ));
                }
                let mut review = snapshot
                    .document
                    .preview_photo_mask_effect(&request.request)
                    .map_err(render_error)?;
                review["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, review))
            }
            Post::PhotoCollection { project, export } => {
                let request: PhotoCollectionRequest =
                    decode(&body, "Invalid Photo collection request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if !export {
                    let review = snapshot
                        .review_photo_collection(&request.spec, None, false)
                        .map_err(ApiError::edit)?;
                    return Ok(json_reply(StatusCode::OK, json!(review)));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let bytes = snapshot
                    .photo_collection_zip(&request.spec, || cancelled.load(Ordering::Relaxed))
                    .map_err(ApiError::edit)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(
                    "application/zip",
                    body,
                    &format!("{}.zip", request.spec.prefix),
                )
            }
            Post::ExportPhoto(project) => {
                let request: PhotoExportRequest = decode(&body, "Invalid photo export request")?;
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let (media, suffix) = match request.format {
                    liris::PhotoExportFormat::Png => (PNG, "-photo.png"),
                    liris::PhotoExportFormat::Jpeg => (JPEG, "-photo.jpg"),
                };
                let bytes = snapshot
                    .document
                    .export_photo(&request.id, request.format, request.quality)
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(media, body, &export_filename(&info.filename, None, suffix))
            }
            Post::PreviewCatalogFields(project) => {
                let request: crate::photo::catalog_fields::PreviewRequest =
                    decode(&body, "Invalid photo catalog fields preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let review = crate::photo::catalog_fields::report(&snapshot, request.edit)
                    .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, review))
            }
            Post::PreviewCatalogSync(project) => {
                let mut request: Value = decode(&body, "Invalid photo catalog sync preview")?;
                let fields = request
                    .as_object_mut()
                    .ok_or_else(|| ApiError::invalid("Expected photo catalog sync options"))?;
                let revision = fields
                    .remove("revision")
                    .and_then(|value| value.as_u64())
                    .ok_or_else(|| {
                        ApiError::invalid("Photo catalog sync preview requires a revision")
                    })?;
                let selection = serde_json::from_value(request).map_err(ApiError::invalid)?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut preview = snapshot
                    .document
                    .preview_photo_catalog_sync(selection)
                    .map_err(render_error)?;
                preview["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, preview))
            }
            Post::PreviewXmp(project) => {
                let request: PhotoXmpRequest = decode(&body, "Invalid photo XMP preview request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let edit = serde_json::to_value(request)
                    .and_then(serde_json::from_value)
                    .map_err(ApiError::invalid)?;
                let mut preview = snapshot.document.preview_xmp(edit).map_err(render_error)?;
                preview["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, preview))
            }
            Post::ExportXmp(project) => {
                let request: PhotoXmpExport = decode(&body, "Invalid photo XMP export request")?;
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let bytes = snapshot
                    .document
                    .export_xmp(&request.id)
                    .map_err(render_error)?;
                attachment(
                    "application/rdf+xml",
                    bytes,
                    &export_filename(&info.filename, None, "-photo.xmp"),
                )
            }
            Post::ExportLayerComps(project) => {
                layer_comps::export(self, project.as_deref(), &body, cancelled)
            }
            Post::PhotoPrint { project, pdf } => {
                photo_print::render(self, project.as_deref(), pdf, &body, cancelled)
            }
            Post::PhotoContactSheet { project, output } => {
                let request: PhotoContactSheetRequest =
                    decode(&body, "Invalid photo contact sheet request")?;
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if !matches!(output, ContactOutput::Png) && request.page.is_some() {
                    return Err(ApiError::invalid(
                        "A page number only applies to a PNG contact sheet",
                    ));
                }
                if matches!(output, ContactOutput::Plan) {
                    let plan = snapshot
                        .document
                        .plan_photo_contact_sheet(&request.options)
                        .map_err(render_error)?;
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":snapshot.revision,"plan":plan}),
                    ));
                }
                let slot = Arc::clone(&self.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                let (bytes, media, suffix) = if matches!(output, ContactOutput::Png) {
                    let page = request.page.ok_or_else(|| {
                        ApiError::invalid("Specify the one-based contact sheet page")
                    })?;
                    let bytes = snapshot
                        .document
                        .render_photo_contact_sheet(&request.options, page)
                        .map_err(render_error)?;
                    (bytes, "image/png", format!("-contact-sheet-{page}.png"))
                } else {
                    let bytes = snapshot
                        .document
                        .export_photo_contact_sheet_cancellable(&request.options, || {
                            cancelled.load(Ordering::Relaxed)
                        })
                        .map_err(render_error)?;
                    (bytes, "application/pdf", "-contact-sheet.pdf".to_owned())
                };
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(media, body, &export_filename(&info.filename, None, &suffix))
            }
            Post::PhotoSlides { project, export } => {
                let request: PhotoSlidesRequest = decode(&body, "Invalid photo slideshow request")?;
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let options = request.into_options();
                if !export {
                    let mut plan = snapshot
                        .document
                        .preview_photo_slides(&options)
                        .map_err(render_error)?;
                    plan["revision"] = json!(snapshot.revision);
                    return Ok(json_reply(StatusCode::OK, plan));
                }
                let slot = Arc::clone(&self.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is exporting another document. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .export_photo_slides(&options)
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                attachment(
                    crate::docs_cli::PPTX_MEDIA_TYPE,
                    body,
                    &export_filename(&info.filename, None, "-photo-slides.pptx"),
                )
            }
            Post::Photos(project) => {
                let request: PhotoList =
                    decode(&body, "Expected revision and one of query or filter")?;
                let (query, filter) = match (request.query, request.filter.as_deref()) {
                    (Some(query), None) => (query, None),
                    (None, Some(filter)) => (liris::PhotoQuery::default(), Some(filter)),
                    _ => {
                        return Err(ApiError::invalid(
                            "Provide exactly one photo query or saved filter",
                        ));
                    }
                };
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let photos = crate::photo::library::query(&snapshot, &query, filter)
                    .map_err(render_error)?;
                Ok(json_reply(StatusCode::OK, photos))
            }
            Post::PreviewRepair(project) => {
                let request: PreviewRepair = decode(&body, "Invalid repair preview body")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let mut snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let mut metadata = None;
                let bytes = if request.source {
                    if request.areas || request.board.is_some() {
                        return Err(ApiError::invalid(
                            "A source repair crop cannot include area shading or an artboard",
                        ));
                    }
                    if !request.before {
                        crate::photo::repair_preview(&mut snapshot, request.change.clone())
                            .map_err(render_error)?;
                    }
                    let details = snapshot
                        .document
                        .preview_photo_repair_crop(request.change)
                        .map_err(render_error)?;
                    metadata = Some(json!({"context_rect":details.context_rect,
                        "affected_rect":details.affected_rect,"protection":details.protection}));
                    details.png
                } else if request.before {
                    if request.areas || request.change["op"] != "repair" {
                        return Err(ApiError::invalid(
                            "Expected one saved repair artboard preview",
                        ));
                    }
                    snapshot
                        .document
                        .render_png(request.board.as_deref(), 1, None)
                        .map_err(render_error)?
                } else if request.areas {
                    if request.board.is_some() {
                        return Err(ApiError::invalid("Repair area preview uses source pixels"));
                    }
                    let details = snapshot
                        .document
                        .preview_photo_repair_details(request.change)
                        .map_err(render_error)?;
                    if let Some(protection) = details.protection {
                        metadata = Some(json!({"context_rect":details.context_rect,
                            "affected_rect":details.affected_rect,"protection":protection}));
                    }
                    details.png
                } else {
                    crate::photo::repair_preview(&mut snapshot, request.change)
                        .map_err(render_error)?;
                    snapshot
                        .document
                        .render_png(request.board.as_deref(), 1, None)
                        .map_err(render_error)?
                };
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                let mut reply = response(StatusCode::OK, PNG, body);
                if let Some(metadata) = metadata {
                    let header = HeaderValue::from_str(&metadata.to_string())
                        .map_err(ApiError::unavailable)?;
                    reply.headers_mut().insert("x-liris-repair-areas", header);
                }
                Ok(reply)
            }
            Post::PhotoLensPreview(project) => {
                let request: PhotoLensPreview = decode(&body, "Invalid lens preview body")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .preview_photo_radial_png(request.lens)
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                Ok(response(StatusCode::OK, PNG, body))
            }
            Post::PhotoPerspectivePreview(project) => {
                let request: PhotoPerspectivePreview =
                    decode(&body, "Invalid perspective preview body")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if request.revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let bytes = snapshot
                    .document
                    .preview_photo_perspective_png(request.crop)
                    .map_err(render_error)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                Ok(response(StatusCode::OK, PNG, body))
            }
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_sculpt(
        &self,
        action: Post,
        body: Bytes,
        filename: &str,
        cancelled: &AtomicBool,
    ) -> ApiResult<Reply> {
        match action {
            Post::SculptTextureRay(project) => {
                let request: crate::sculpt_cli::texture_ray::StudioRequest =
                    decode(&body, "Invalid projected texture lookup options")?;
                if !request.pick && request.layer.is_some() {
                    return Err(ApiError::invalid("A layer ID requires a pick request."));
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut report = if request.pick {
                    snapshot
                        .document
                        .pick_sculpt_texture_ray(&request.spec, request.layer.as_deref())
                } else {
                    snapshot.document.sculpt_texture_ray(&request.spec)
                }
                .map_err(render_error)?;
                report["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::SculptTextureLayersAt(project) => {
                let request: crate::sculpt_cli::texture_picks::StudioRequest =
                    decode(&body, "Invalid texture layer lookup options")?;
                if !request.pick && request.layer.is_some() {
                    return Err(ApiError::invalid("A layer ID requires a pick request."));
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut report = if request.pick {
                    snapshot
                        .document
                        .pick_texture_layer(&request.spec, request.layer.as_deref())
                } else {
                    snapshot.document.texture_layers_at(&request.spec)
                }
                .map_err(render_error)?;
                report["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::StencilPrintProof { project, png } => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    spec: liris::StencilPrintProofSpec,
                }
                let request: Request = decode(&body, "Invalid stencil print proof request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                if png {
                    let slot = Arc::clone(&self.png_exports)
                        .try_acquire_owned()
                        .map_err(|_| {
                            ApiError::unavailable("Studio is rendering another export. Try again.")
                        })?;
                    let (_, bytes) = snapshot
                        .document
                        .export_stencil_print_proof(&request.spec)
                        .map_err(render_error)?;
                    let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                    return attachment(PNG, body, "stencil-print-proof.png");
                }
                let mut plan = snapshot
                    .document
                    .inspect_stencil_print_proof(&request.spec)
                    .map_err(render_error)?;
                plan["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, plan))
            }
            Post::SetMeshMap(project, request) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit =
                    ProjectEdit::set_mesh_map(&body, &request.material, request.tile, request.map)
                        .map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(request.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"set-mesh-map"}),
                ))
            }
            Post::SculptPhysics(project, revision) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Empty {}
                let _: Empty = decode(&body, "Invalid Sculpt physics bake request")?;
                self.sculpt_physics_bake(project.as_deref(), revision, cancelled)
            }
            Post::SculptPath(project, revision) => {
                use liris::sculpt_lighting::{
                    SculptFrameRange, SculptPathOptions, inspect_sculpt_path_sequence,
                    inspect_sculpt_path_tiles,
                };

                #[derive(Deserialize)]
                #[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
                enum Input {
                    Still {
                        settings: SculptPathOptions,
                        #[serde(default)]
                        checkpoint: Option<String>,
                    },
                    Sequence {
                        settings: SculptPathOptions,
                        range: SculptFrameRange,
                        directory: String,
                    },
                    Inspect {
                        directory: String,
                    },
                    InspectTiles {
                        directory: String,
                    },
                }
                let (info, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(&path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if revision != snapshot.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let target = |name: &str| -> ApiResult<std::path::PathBuf> {
                    if name.is_empty()
                        || name.len() > 80
                        || !name.as_bytes()[0].is_ascii_alphanumeric()
                        || !name
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                    {
                        return Err(ApiError::invalid(
                            "Choose a local render directory name containing letters, digits, hyphens or underscores",
                        ));
                    }
                    Ok(path.with_file_name(name))
                };
                let input = decode::<Input>(&body, "Invalid Sculpt path request")?;
                if let Input::Inspect { directory } = &input {
                    let job =
                        inspect_sculpt_path_sequence(&target(directory)?).map_err(render_error)?;
                    if job.as_ref().is_some_and(|job| job.revision != revision) {
                        return Err(ApiError::invalid(
                            "Sculpt path frame range belongs to another revision",
                        ));
                    }
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"job":job}),
                    ));
                }
                if let Input::InspectTiles { directory } = &input {
                    let job =
                        inspect_sculpt_path_tiles(&target(directory)?).map_err(render_error)?;
                    if job.as_ref().is_some_and(|job| job.revision != revision) {
                        return Err(ApiError::invalid(
                            "Sculpt tile checkpoint belongs to another revision",
                        ));
                    }
                    return Ok(json_reply(
                        StatusCode::OK,
                        json!({"revision":revision,"job":job}),
                    ));
                }
                let slot = Arc::clone(&self.docs_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable(
                            "Studio is already rendering or exporting. Try again.",
                        )
                    })?;
                let stopped = || cancelled.load(Ordering::Relaxed);
                match input {
                    Input::Still {
                        settings,
                        checkpoint,
                    } => {
                        let (bytes, _) = if let Some(directory) = checkpoint {
                            snapshot.resume_sculpt_path_png(
                                &target(&directory)?,
                                &settings,
                                |_, _| {},
                                stopped,
                            )
                        } else {
                            snapshot
                                .document
                                .render_sculpt_path(&settings, |_, _| {}, stopped)
                        }
                        .map_err(render_error)?;
                        let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                        attachment(
                            PNG,
                            body,
                            &export_filename(&info.filename, None, "-final.png"),
                        )
                    }
                    Input::Sequence {
                        settings,
                        range,
                        directory,
                    } => {
                        let report = snapshot
                            .render_sculpt_path_sequence(
                                &target(&directory)?,
                                range,
                                &settings,
                                |_, _| {},
                                stopped,
                            )
                            .map_err(render_error)?;
                        Ok(json_reply(StatusCode::OK, json!(report)))
                    }
                    Input::Inspect { .. } | Input::InspectTiles { .. } => {
                        unreachable!("handled before acquiring a render slot")
                    }
                }
            }
            Post::SculptEnvironment(project, revision, setup) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit =
                    ProjectEdit::set_sculpt_environment(&setup, &body).map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"setups":saved.document.sculpt_lighting()}),
                ))
            }
            Post::SetTexture(project, request) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = ProjectEdit::set_texture(&body, &request.material, request.tile)
                    .map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(request.revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"set-texture"}),
                ))
            }
            Post::SketchOffset(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    revision: u64,
                    request: liris::SketchOffsetRequest,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let input: Input = decode(&body, "Invalid sketch offset request")?;
                let result = if preview {
                    file.preview_sketch_offset(input.revision, &input.request)
                        .map_err(ApiError::edit)?
                } else {
                    let saved = file
                        .update(
                            Some(input.revision),
                            ProjectEdit::SketchOffset(input.request),
                        )
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SketchWindow(project, action) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input<T> {
                    revision: u64,
                    request: T,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let result = match action {
                    SketchWindowAction::Read => {
                        let input: Input<liris::SketchWindowRequest> =
                            decode(&body, "Invalid sketch window request")?;
                        file.read_sketch_window(input.revision, &input.request)
                            .map_err(ApiError::edit)?
                    }
                    SketchWindowAction::PreviewMove | SketchWindowAction::ApplyMove => {
                        let input: Input<liris::SketchWindowMoveRequest> =
                            decode(&body, "Invalid sketch window move request")?;
                        if matches!(action, SketchWindowAction::PreviewMove) {
                            file.preview_sketch_window_move(input.revision, &input.request)
                                .map_err(ApiError::edit)?
                        } else {
                            let saved = file
                                .update(
                                    Some(input.revision),
                                    ProjectEdit::SketchWindowMove(input.request),
                                )
                                .map_err(ApiError::edit)?;
                            json!({"revision":saved.revision})
                        }
                    }
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SketchBoundary(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    revision: u64,
                    request: liris::SketchBoundaryRequest,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let input: Input = decode(&body, "Invalid sketch boundary request")?;
                let result = if preview {
                    file.preview_sketch_boundary(input.revision, &input.request)
                        .map_err(ApiError::edit)?
                } else {
                    let saved = file
                        .update(
                            Some(input.revision),
                            ProjectEdit::SketchBoundary(input.request),
                        )
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SketchCorner(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    revision: u64,
                    request: liris::SketchCornerRequest,
                }
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let input: Input = decode(&body, "Invalid sketch corner request")?;
                let result = if preview {
                    file.preview_sketch_corner(input.revision, &input.request)
                        .map_err(ApiError::edit)?
                } else {
                    let saved = file
                        .update(
                            Some(input.revision),
                            ProjectEdit::SketchCorner(input.request),
                        )
                        .map_err(ApiError::edit)?;
                    json!({"revision":saved.revision})
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SketchDxf {
                dwg,
                project,
                revision,
                preview,
                allow_loss,
            } => {
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                let current = file.read().map_err(ApiError::unavailable)?;
                if current.revision != revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: current.revision,
                    }));
                }
                if current.document.has_sketch() {
                    return Err(ApiError::invalid(
                        "Import the drawing into a project without a Sculpt sketch.",
                    ));
                }
                let imported = if dwg {
                    liris::SketchDxfImport::read_dwg(&body)
                } else {
                    liris::SketchDxfImport::read(&body)
                }
                .map_err(render_error)?;
                let mut report = imported.report();
                if preview {
                    report["revision"] = json!(revision);
                } else {
                    let snapshot = file
                        .update(
                            Some(revision),
                            ProjectEdit::ImportSketchDxf(imported, allow_loss),
                        )
                        .map_err(ApiError::edit)?;
                    report["revision"] = json!(snapshot.revision);
                    report["action"] = json!(if dwg { "import-dwg" } else { "import-dxf" });
                }
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::MaterialSbs {
                project,
                revision,
                preview,
                loss,
            } => self.import_sbs(project.as_deref(), revision, preview, loss, &body),
            Post::ApplyMaterial(project) => self.material_apply(project.as_deref(), &body),
            Post::SculptOrganic(project, revision) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let result = crate::sculpt_cli::organic::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    request,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SculptTextureMix(project, preview) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    spec: Value,
                }
                let request: Request = decode(&body, "Invalid texture channel mix request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let mut report = if preview {
                    let _slot =
                        Arc::clone(&self.png_exports)
                            .try_acquire_owned()
                            .map_err(|_| {
                                ApiError::unavailable(
                                    "Studio is rendering another export. Try again.",
                                )
                            })?;
                    snapshot
                        .document
                        .preview_texture_channel_mix(&request.spec)
                        .map_err(render_error)?
                } else {
                    let target: crate::sculpt_cli::texture_mix::Target =
                        serde_json::from_value(request.spec)
                            .map_err(|_| ApiError::invalid("Invalid texture channel mix target"))?;
                    snapshot
                        .document
                        .texture_channel_mix(&target.material, target.tile, &target.layer)
                        .map_err(render_error)?
                };
                report["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::SculptTextureStackPreview(project) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Request {
                    revision: u64,
                    spec: Value,
                }
                let request: Request = decode(&body, "Invalid texture stack review request")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let snapshot = ProjectFile::new(path)
                    .read()
                    .map_err(ApiError::unavailable)?;
                if snapshot.revision != request.revision {
                    return Err(ApiError::edit(ProjectError::Conflict {
                        current_revision: snapshot.revision,
                    }));
                }
                let _slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let mut report = snapshot
                    .document
                    .preview_texture_stack(&request.spec)
                    .map_err(render_error)?;
                report["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
            Post::SculptDecal(project, revision) => {
                let request: crate::sculpt_cli::decal::StudioPreview =
                    decode(&body, "Invalid Sculpt decal preview")?;
                let (_, path) = self.map_project(project.as_deref())?;
                let slot = Arc::clone(&self.png_exports)
                    .try_acquire_owned()
                    .map_err(|_| {
                        ApiError::unavailable("Studio is rendering another export. Try again.")
                    })?;
                let (bytes, report) = crate::sculpt_cli::decal::preview(
                    &ProjectFile::new(path),
                    revision,
                    request.edit,
                    request.view,
                )
                .map_err(ApiError::edit)?;
                let body = Bytes::from_owner(SlottedBody { bytes, _slot: slot });
                let mut result = response(StatusCode::OK, PNG, body);
                if let Ok(coverage) = HeaderValue::from_str(&report["coverage"].to_string()) {
                    result
                        .headers_mut()
                        .insert("x-liris-decal-coverage", coverage);
                }
                Ok(result)
            }
            Post::SculptModifiers(project, revision) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let result = crate::sculpt_cli::modifiers::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    request,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SculptComponents(project, revision) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request = serde_json::from_slice(&body).map_err(ApiError::invalid)?;
                let result = crate::sculpt_cli::components::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    request,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SculptGeometry(project, revision) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request = decode(&body, "Invalid Sculpt geometry request")?;
                let result = crate::sculpt_cli::geometry::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    request,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SculptRig(project, revision) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let request = decode(&body, "Invalid Sculpt rig request")?;
                let result = crate::sculpt_cli::rigging::execute(
                    &ProjectFile::new(path),
                    Some(revision),
                    request,
                )
                .map_err(ApiError::edit)?;
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::SculptDense {
                project,
                revision,
                memory,
                import,
            } => {
                let (_, path) = self.map_project(project.as_deref())?;
                let file = ProjectFile::new(path);
                crate::sculpt_cli::density::guard(&file, revision).map_err(ApiError::edit)?;
                let mut is_cancelled = || cancelled.load(Ordering::Relaxed);
                let result = match import {
                    Some(options) => crate::sculpt_cli::density::import(
                        &file,
                        revision,
                        &body,
                        memory,
                        options,
                        &mut is_cancelled,
                    )
                    .map_err(ApiError::edit)?,
                    None => {
                        let estimate = liris::sculpt_density::preflight_dense_obj(
                            &body,
                            memory,
                            &mut is_cancelled,
                        )
                        .map_err(ApiError::invalid)?;
                        json!({"revision":revision,"estimate":estimate})
                    }
                };
                Ok(json_reply(StatusCode::OK, result))
            }
            Post::ImportMesh(format) => {
                if let MeshInput::AnimatedSceneGlb(fps) = format {
                    let (document, report) =
                        Document::from_animated_scene_glb(&body, fps).map_err(render_error)?;
                    let info = self
                        .library
                        .create(imported_title(filename, ".glb"), document)?;
                    let mut value = json!(info);
                    value["report"] = json!(report);
                    return Ok(json_reply(StatusCode::CREATED, value));
                }
                let document = format.open(&body).map_err(render_error)?;
                let info = self
                    .library
                    .create(imported_title(filename, format.extension()), document)?;
                Ok(json_reply(StatusCode::CREATED, info))
            }
            Post::SculptDetailSource {
                project,
                revision,
                name,
            } => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = if let Some(name) = name {
                    ProjectEdit::sculpt_detail_source(&body, &name).map_err(ApiError::edit)?
                } else {
                    if !serde_json::from_slice::<serde_json::Map<String, Value>>(&body)
                        .is_ok_and(|object| object.is_empty())
                    {
                        return Err(ApiError::invalid(
                            "Clearing the detail source requires an empty JSON object",
                        ));
                    }
                    ProjectEdit::SculptDetailSource(None)
                };
                let saved = ProjectFile::new(path)
                    .update(Some(revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"source":saved.document.sculpt_detail_source()}),
                ))
            }
            Post::PlaceMesh(format, project, revision) => {
                let (_, path) = self.map_project(project.as_deref())?;
                let edit = format.place(&body).map_err(ApiError::edit)?;
                let saved = ProjectFile::new(path)
                    .update(Some(revision), edit)
                    .map_err(ApiError::edit)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":saved.revision,"action":"place"}),
                ))
            }
            _ => unreachable!("POST endpoint dispatched to the wrong handler"),
        }
    }

    fn post_edit(&self, id: Option<String>, operation: Edit, body: Bytes) -> ApiResult<Reply> {
        let (_, path) = self.map_project(id.as_deref())?;
        let file = ProjectFile::new(path);
        let mut capture = None;
        let (revision, edit, action) = match operation {
            Edit::Apply => {
                let payload: Apply = decode(&body, "Invalid edit body")?;
                capture = payload.capture_action.as_deref().map(|name| {
                    file.prepare_action_capture(payload.revision, name, &payload.changes)
                });
                let batch = EditBatch::try_from(payload.changes).map_err(ApiError::edit)?;
                (payload.revision, ProjectEdit::Batch(batch), "apply")
            }
            Edit::Undo | Edit::Redo => {
                let payload: Revision = decode(&body, "Invalid edit body")?;
                let (edit, name) = match operation {
                    Edit::Undo => (ProjectEdit::Undo, "undo"),
                    Edit::Redo => (ProjectEdit::Redo, "redo"),
                    Edit::Apply => unreachable!(),
                };
                (payload.revision, edit, name)
            }
        };
        let saved = file.update(Some(revision), edit).map_err(ApiError::edit)?;
        let mut result = json!({"revision":saved.revision,"action":action});
        match capture {
            Some(Ok(recipe)) => result["recipe"] = json!(recipe),
            Some(Err(error)) => result["capture_error"] = json!(error.to_string()),
            None => {}
        }
        Ok(json_reply(StatusCode::OK, result))
    }
}
