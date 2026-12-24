use super::*;
use crate::{ProjectEdit, ProjectError, ProjectFile};

fn spec(version: u32, accent: &str) -> BrandSpec {
    BrandSpec {
        id: "example-channel".into(),
        version,
        palette: BrandPalette {
            foreground: "#ffffff".into(),
            background: "#1c2436".into(),
            accent: accent.into(),
            colors: BTreeMap::from([("highlight".into(), "#ffdc83".into())]),
        },
        layouts: vec![BrandLayout {
            id: "lower-third".into(),
            role: BrandLayoutRole::LowerThird,
            x_bp: 800,
            y_bp: 7700,
            width_bp: 7200,
            height_bp: 1500,
        }],
    }
}

fn logo() -> Vec<u8> {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[60, 100, 240, 255].repeat(4))
            .unwrap();
    }
    png
}

#[test]
fn brand_kit_transfers_approved_assets_and_preserves_an_earlier_episode() {
    let path = std::env::temp_dir().join(format!("liris-brand-kit-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    let first = ProjectFile::new(path.join("episode-one.json"));
    let second = ProjectFile::new(path.join("episode-two.json"));
    let ready_a = first.create(Document::new(64, 64).unwrap()).unwrap();
    let ready_b = second.create(Document::new(64, 64).unwrap()).unwrap();
    let face = include_bytes!("../../docs/slides/fonts/DejaVuSans.ttf").to_vec();
    let image = logo();
    let kit = PreparedBrandKit::create(spec(1, "#da9438"), Some(face.clone()), Some(image.clone()))
        .unwrap();
    let portable = kit.encode().unwrap();
    let initial_revision = ready_a.revision;
    let install = |kit| {
        ProjectEdit::EpisodeBrand(BrandEdit::Apply {
            kit: Box::new(kit),
            replace: false,
        })
    };
    assert!(matches!(
        first.update(None, install(PreparedBrandKit::read(&portable).unwrap())),
        Err(ProjectError::InvalidEdit(_))
    ));
    let first_v1 = first.update(Some(initial_revision), install(kit)).unwrap();
    let reopened = first.read().unwrap();
    let original = reopened.document.resolved_brand_style().unwrap();
    assert_eq!(
        reopened
            .document
            .brand_logo_bytes(original.logo_asset.as_deref().unwrap()),
        Some(image.as_slice())
    );
    reopened
        .document
        .font_assets
        .require_font(original.font_asset.as_deref().unwrap())
        .unwrap();
    assert_eq!(portable, reopened.document.export_brand_kit().unwrap());

    let second_v1 = second
        .update(
            Some(ready_b.revision),
            install(PreparedBrandKit::read(&portable).unwrap()),
        )
        .unwrap();
    let overrides = BrandOverrides {
        foreground: Some("#00c7a1".into()),
        layouts: vec![BrandLayout {
            id: "lower-third".into(),
            role: BrandLayoutRole::LowerThird,
            x_bp: 1000,
            y_bp: 8000,
            width_bp: 6200,
            height_bp: 1100,
        }],
        ..BrandOverrides::default()
    };
    let customized = second
        .update(
            Some(second_v1.revision),
            ProjectEdit::EpisodeBrand(BrandEdit::Overrides(overrides.clone())),
        )
        .unwrap();

    let newer = PreparedBrandKit::create(spec(2, "#aa1144"), Some(face), None).unwrap();
    let before = std::fs::read(path.join("episode-two.json")).unwrap();
    let review = customized.document.preview_brand_kit(&newer, false);
    assert!(review.can_apply && review.preserved_overrides);
    assert_eq!(review.resolved.foreground, "#00c7a1");
    assert_eq!(review.resolved.layouts[0].y_bp, 8000);
    assert_eq!(review.missing_assets, ["logo"]);
    assert_eq!(
        before,
        std::fs::read(path.join("episode-two.json")).unwrap()
    );
    let changed = second
        .update(Some(customized.revision), install(newer))
        .unwrap();
    let reopened_second = second.read().unwrap();
    let current = reopened_second.document.resolved_brand_style().unwrap();
    assert_eq!(current, review.resolved);
    assert_eq!(
        first.read().unwrap().document.resolved_brand_style(),
        Some(original.clone())
    );
    assert_eq!(first.read().unwrap().revision, first_v1.revision);
    let undone = second
        .update(Some(changed.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(undone.document.resolved_brand_style().unwrap().version, 1);
    assert_eq!(undone.document.brand_overrides(), Some(&overrides));
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn brand_kit_rejects_invalid_assets_layouts_and_unreviewed_versions() {
    let mut invalid = spec(1, "rgba(255,0,0)");
    assert!(PreparedBrandKit::create(invalid.clone(), None, None).is_err());
    invalid.palette.accent = "#ff0000".into();
    invalid.layouts[0].height_bp = 8_000;
    assert!(PreparedBrandKit::create(invalid, None, None).is_err());
    assert!(
        PreparedBrandKit::create(spec(1, "#ff0000"), None, Some(b"external logo".to_vec()))
            .is_err()
    );

    let kit = PreparedBrandKit::create(spec(1, "#ff0000"), None, Some(logo())).unwrap();
    let mut data = serde_json::from_slice::<serde_json::Value>(&kit.encode().unwrap()).unwrap();
    data["logo"]["sha256"] = serde_json::json!("0".repeat(64));
    assert!(PreparedBrandKit::read(&serde_json::to_vec(&data).unwrap()).is_err());
    let mut document = Document::new(16, 16).unwrap();
    document
        .edit_brand(BrandEdit::Apply {
            kit: Box::new(kit),
            replace: false,
        })
        .unwrap();
    let stale = PreparedBrandKit::create(spec(1, "#bb0000"), None, None).unwrap();
    assert!(!document.preview_brand_kit(&stale, false).can_apply);
}

#[test]
fn graphic_brand_updates_preserve_local_overrides_fonts_and_pinned_renders() {
    use crate::{
        episode::{EpisodeDecision, EpisodeEdit, graphics::GraphicEdit},
        recordings::{RecordingRational, RecordingSource},
        render_queue::episode::{EpisodeRenderOptions, EpisodeRenderQueue},
        timeline::Timeline,
    };

    let root = std::env::temp_dir().join(format!("liris-styled-episode-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let project = root.join("episode.json");
    let file = ProjectFile::new(&project);
    let mut document = Document::new(320, 180).unwrap();
    document
        .set_timeline(Timeline {
            fps: 30.0,
            frames: 120,
        })
        .unwrap();
    document.recordings = vec![RecordingSource {
        id: "entrance".into(),
        path: "entrance.mov".into(),
        sha256: "ab".repeat(32),
        byte_length: 1,
        duration_us: 3_000_000,
        width: 320,
        height: 180,
        rotation: 0,
        time_base: RecordingRational {
            numerator: 1,
            denominator: 30,
        },
        fps: RecordingRational {
            numerator: 30,
            denominator: 1,
        },
        video_stream_index: 0,
        matrix: None,
        audio: None,
        transcript: None,
        speaker_aliases: Default::default(),
        slate: Default::default(),
    }]
    .into();
    let mut revision = file.create(document).unwrap().revision;
    let mut edit = |edit| {
        let saved = file.update(Some(revision), edit).unwrap();
        revision = saved.revision;
        saved
    };
    let proposal = serde_json::from_value(serde_json::json!({
        "brief":{"audience":"Gallery patrons","target_duration_us":2_000_000},
        "clips":[{"id":"arrival","source":{"recording":"entrance","start_us":0,"end_us":2_000_000},
            "reason":"Show the entrance."}],
    }))
    .unwrap();
    edit(ProjectEdit::Episode(Box::new(EpisodeEdit::Save {
        proposal,
    })));
    edit(ProjectEdit::Episode(Box::new(EpisodeEdit::Decide {
        id: "arrival".into(),
        decision: EpisodeDecision::Accepted,
    })));
    edit(ProjectEdit::Episode(Box::new(EpisodeEdit::Apply)));
    let apply_kit = |kit| {
        ProjectEdit::EpisodeBrand(BrandEdit::Apply {
            kit: Box::new(kit),
            replace: false,
        })
    };
    let font = include_bytes!("../../docs/slides/fonts/DejaVuSans.ttf").to_vec();
    let initial = edit(apply_kit(
        PreparedBrandKit::create(spec(1, "#bb4455"), Some(font), None).unwrap(),
    ));
    let face = initial
        .document
        .resolved_brand_style()
        .unwrap()
        .font_asset
        .unwrap();
    let override_color = "#e3a747";
    let spec = serde_json::from_value(serde_json::json!({
        "id":"place","anchor":{"kind":"output","start_frame":1,"end_frame":45},
        "content":{"kind":"lower_third","name":"West Hall"},
        "brand":{"layout":"lower-third","accent":"highlight","overrides":{"background":override_color,"font":face}},
    })).unwrap();
    let styled = edit(ProjectEdit::EpisodeGraphics(GraphicEdit::Set {
        spec,
        replace: false,
        scene: None,
    }));
    let first = styled
        .document
        .inspect_episode_graphics()
        .unwrap()
        .remove(0);
    assert_eq!(first.placement.y, 770);
    assert_eq!(first.resolved_style.accent, "#ffdc83");
    assert_eq!(first.resolved_style.background, override_color);
    let queue = EpisodeRenderQueue::new(&project).unwrap();
    let queued = queue
        .enqueue(
            styled.revision,
            "approved-first.mp4",
            EpisodeRenderOptions::default(),
        )
        .unwrap();

    let mut newer = self::spec(2, "#112288");
    newer
        .palette
        .colors
        .insert("highlight".into(), "#77bb66".into());
    newer.layouts[0].y_bp = 6500;
    let changed = edit(apply_kit(
        PreparedBrandKit::create(newer, None, None).unwrap(),
    ));
    let current = file.read().unwrap().document;
    assert_eq!(
        changed.document.resolved_brand_style().unwrap().font_asset,
        None
    );
    let current_graphic = current.inspect_episode_graphics().unwrap().remove(0);
    assert_eq!(current_graphic.placement.y, 650);
    assert_eq!(current_graphic.resolved_style.accent, "#77bb66");
    assert_eq!(current_graphic.resolved_style.background, override_color);
    assert_eq!(
        current_graphic.resolved_style.font.as_deref(),
        Some(face.as_str())
    );
    assert_ne!(current_graphic.item.spec.style.background, override_color);
    current.font_assets.require_font(&face).unwrap();

    let pinned_path = root
        .join("episode.json.liris-episodes")
        .join(queued.id)
        .join("snapshot.json");
    let pinned: Document = serde_json::from_slice(&std::fs::read(pinned_path).unwrap()).unwrap();
    let prior_graphic = pinned.inspect_episode_graphics().unwrap().remove(0);
    assert_eq!(prior_graphic.placement, first.placement);
    assert_eq!(
        prior_graphic.resolved_style.accent,
        first.resolved_style.accent
    );
    assert_eq!(prior_graphic.resolved_brand.unwrap().version, 1);

    let cleared = edit(ProjectEdit::EpisodeBrand(BrandEdit::Clear));
    let fallback = cleared
        .document
        .inspect_episode_graphics()
        .unwrap()
        .remove(0);
    assert_eq!(fallback.resolved_style.background, override_color);
    assert!(fallback.resolved_brand.is_none());
    assert!(
        fallback
            .diagnostics
            .iter()
            .any(|text| text.contains("channel kit is missing"))
    );
    cleared.document.font_assets.require_font(&face).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn small_edits_keep_one_font_and_logo_payload_across_history() {
    let temp = crate::project::tests::TestDirectory::new();
    let path = temp.0.join("compact-brand.json");
    let file = ProjectFile::new(&path);
    let initial = file.create(Document::new(64, 64).unwrap()).unwrap();
    let font = include_bytes!("../../docs/slides/fonts/DejaVuSans.ttf").to_vec();
    let kit =
        PreparedBrandKit::create(spec(1, "#da9438"), Some(font.clone()), Some(logo())).unwrap();
    let portable = kit.encode().unwrap();
    let mut saved = file
        .update(
            Some(initial.revision),
            ProjectEdit::EpisodeBrand(BrandEdit::Apply {
                kit: Box::new(kit),
                replace: false,
            }),
        )
        .unwrap();
    let initial_bytes = std::fs::metadata(&path).unwrap().len() as usize;
    for index in 0..30 {
        saved = file
            .update(
                Some(saved.revision),
                ProjectEdit::EpisodeBrand(BrandEdit::Overrides(BrandOverrides {
                    accent: Some(format!("#{index:06x}")),
                    ..BrandOverrides::default()
                })),
            )
            .unwrap();
    }
    let bytes = std::fs::read(&path).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(manifest["brand_logos"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["font_assets"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["past"].as_array().unwrap().len(), 31);
    assert!(
        bytes.len() < initial_bytes + font.len(),
        "30 edits grew the project by {} bytes",
        bytes.len() - initial_bytes
    );
    for state in std::iter::once(&manifest["document"])
        .chain(manifest["past"].as_array().unwrap().iter().skip(1))
    {
        let kit = &state["episode"]["brand"]["kit"];
        assert_eq!(kit["font"]["sha256"], manifest["font_assets"][0]["asset"]);
        assert_eq!(kit["logo"]["sha256"], manifest["brand_logos"][0]["sha256"]);
        assert!(kit["font"].get("bytes").is_none());
        assert!(kit["logo"].get("bytes").is_none());
    }
    assert_eq!(
        file.read().unwrap().document.export_brand_kit().unwrap(),
        portable
    );
    assert_eq!(saved.document.export_brand_kit().unwrap(), portable);
}

#[test]
fn pooled_brand_replacement_and_clear_recover_exact_kits_through_undo_redo() {
    let temp = crate::project::tests::TestDirectory::new();
    let path = temp.0.join("brand-history.json");
    let file = ProjectFile::new(&path);
    let initial = file.create(Document::new(64, 64).unwrap()).unwrap();
    let font = include_bytes!("../../docs/slides/fonts/DejaVuSans.ttf").to_vec();
    let kit_one =
        PreparedBrandKit::create(spec(1, "#da9438"), Some(font.clone()), Some(logo())).unwrap();
    let mut second_spec = spec(1, "#123456");
    second_spec.id = "other-channel".into();
    let logo_two = crate::png_render::encode_png(2, 2, [120, 55, 22, 255].repeat(4)).unwrap();
    let kit_two =
        PreparedBrandKit::create(second_spec, Some(font), Some(logo_two.clone())).unwrap();
    let bytes_one = kit_one.encode().unwrap();
    let bytes_two = kit_two.encode().unwrap();
    let install = |kit, replace| {
        ProjectEdit::EpisodeBrand(BrandEdit::Apply {
            kit: Box::new(kit),
            replace,
        })
    };
    let first = file
        .update(Some(initial.revision), install(kit_one, false))
        .unwrap();
    assert!(!first.document.preview_brand_kit(&kit_two, false).can_apply);
    let preview = first.document.preview_brand_kit(&kit_two, true);
    let second = file
        .update(Some(first.revision), install(kit_two, true))
        .unwrap();
    assert_eq!(
        second.document.resolved_brand_style(),
        Some(preview.resolved.clone())
    );
    assert_eq!(
        second
            .document
            .brand_logo_bytes(preview.resolved.logo_asset.as_deref().unwrap()),
        Some(logo_two.as_slice())
    );
    assert_eq!(second.document.export_brand_kit().unwrap(), bytes_two);
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        file.update(
            Some(first.revision),
            ProjectEdit::EpisodeBrand(BrandEdit::Clear)
        ),
        Err(ProjectError::Conflict { .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let clear = file
        .update(
            Some(second.revision),
            ProjectEdit::EpisodeBrand(BrandEdit::Clear),
        )
        .unwrap();
    assert!(clear.document.resolved_brand_style().is_none());
    let back_two = file
        .update(Some(clear.revision), ProjectEdit::Undo)
        .unwrap();
    let back_one = file
        .update(Some(back_two.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(back_one.document.export_brand_kit().unwrap(), bytes_one);
    assert_eq!(
        file.read().unwrap().document.export_brand_kit().unwrap(),
        bytes_one
    );
    let forward_two = file
        .update(Some(back_one.revision), ProjectEdit::Redo)
        .unwrap();
    assert_eq!(forward_two.document.export_brand_kit().unwrap(), bytes_two);
    let forward_clear = file
        .update(Some(forward_two.revision), ProjectEdit::Redo)
        .unwrap();
    assert!(forward_clear.document.resolved_brand_style().is_none());
    assert!(file.read().unwrap().document.export_brand_kit().is_err());
}

#[test]
fn inline_brand_projects_migrate_and_invalid_project_and_portable_references_fail() {
    let temp = crate::project::tests::TestDirectory::new();
    let path = temp.0.join("legacy-brand.json");
    let file = ProjectFile::new(&path);
    let initial = file.create(Document::new(64, 64).unwrap()).unwrap();
    let kit = PreparedBrandKit::create(
        spec(1, "#da9438"),
        Some(include_bytes!("../../docs/slides/fonts/DejaVuSans.ttf").to_vec()),
        Some(logo()),
    )
    .unwrap();
    let portable = kit.encode().unwrap();
    let installed = file
        .update(
            Some(initial.revision),
            ProjectEdit::EpisodeBrand(BrandEdit::Apply {
                kit: Box::new(kit),
                replace: false,
            }),
        )
        .unwrap();
    let packed: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();

    let mut legacy = packed.clone();
    legacy.as_object_mut().unwrap().remove("brand_logos");
    legacy["document"]["episode"]["brand"]["kit"] = serde_json::from_slice(&portable).unwrap();
    let legacy = serde_json::to_vec(&legacy).unwrap();
    std::fs::write(&path, &legacy).unwrap();
    assert_eq!(
        file.read().unwrap().document.export_brand_kit().unwrap(),
        portable
    );
    assert_eq!(std::fs::read(&path).unwrap(), legacy);
    let migrated = file
        .update(
            Some(installed.revision),
            ProjectEdit::EpisodeBrand(BrandEdit::Clear),
        )
        .unwrap();
    let reloaded = file
        .update(Some(migrated.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(reloaded.document.export_brand_kit().unwrap(), portable);

    let compact = &packed["document"]["episode"]["brand"]["kit"];
    assert!(PreparedBrandKit::read(&serde_json::to_vec(compact).unwrap()).is_err());
    let mut alias: serde_json::Value = serde_json::from_slice(&portable).unwrap();
    alias["font"]["asset"] = alias["font"]["sha256"].clone();
    assert!(PreparedBrandKit::read(&serde_json::to_vec(&alias).unwrap()).is_err());

    let mut missing = packed.clone();
    missing.as_object_mut().unwrap().remove("brand_logos");
    let mut missing_font = packed.clone();
    missing_font.as_object_mut().unwrap().remove("font_assets");
    let mut duplicate = packed.clone();
    duplicate["brand_logos"]
        .as_array_mut()
        .unwrap()
        .push(packed["brand_logos"][0].clone());
    let mut wrong = packed.clone();
    wrong["brand_logos"][0]["sha256"] = serde_json::json!("0".repeat(64));
    let mut unused = packed.clone();
    unused["document"]["episode"]["brand"]["kit"]
        .as_object_mut()
        .unwrap()
        .remove("logo");
    let mut too_many = packed.clone();
    too_many.as_object_mut().unwrap().remove("review");
    too_many["past"] = serde_json::json!(vec![packed["document"].clone(); 117]);
    for corrupt in [missing, missing_font, duplicate, wrong, unused, too_many] {
        std::fs::write(&path, serde_json::to_vec(&corrupt).unwrap()).unwrap();
        assert!(file.read().is_err());
    }
}
