use super::*;
use crate::{
    Document, ProjectEdit, ProjectFile,
    audio::WavPlacement,
    episode::{EpisodeBrief, EpisodeClip, EpisodeTransition, SourceRange},
    recordings::RecordingRational,
};

fn program(samples: u64) -> EpisodeResolution {
    let clip = |id: &str, start, end| ResolvedEpisodeClip {
        clip: EpisodeClip {
            id: id.into(),
            source: SourceRange {
                recording: "speech".into(),
                start_us: 0,
                end_us: 1_000_000,
            },
            reason: "Audio fixture".into(),
            speed: None,
            picture_hold: None,
            transition: EpisodeTransition::Cut,
        },
        start_frame: 0,
        end_frame: 1,
        start_sample: start,
        end_sample: end,
    };
    EpisodeResolution {
        brief: EpisodeBrief {
            audience: "Audio fixture".into(),
            target_duration_us: 1_000_000,
            protected: Vec::new(),
        },
        clock: RecordingRational {
            numerator: 24,
            denominator: 1,
        },
        duration_us: samples * 1_000_000 / u64::from(EPISODE_SAMPLE_RATE),
        frame_count: 2,
        sample_count: samples,
        clips: vec![
            clip("first", 0, samples / 2),
            clip("second", samples / 2, samples),
        ],
        dissolves: Vec::new(),
        kept: Vec::new(),
        omitted: Vec::new(),
        uncovered_protected: Vec::new(),
    }
}

#[test]
fn neutral_episode_audio_preserves_every_pcm_value_and_advances_exactly() {
    let document = Document::new(32, 32).unwrap();
    let mut samples = vec![[i16::MIN, i16::MAX], [-1, 1], [0, 0], [1234, -4321]];
    let unchanged = samples.clone();
    let program = program(samples.len() as u64);
    assert!(
        prepare_episode_pcm_mix(&document, &program)
            .unwrap()
            .is_none()
    );
    let mut processor =
        EpisodeAudioProcessor::new(&document, &program, &EpisodeAudioSettings::default(), 0)
            .unwrap();
    assert!(processor.mix(1, &mut samples).is_err());
    processor.mix(0, &mut samples).unwrap();
    assert_eq!(samples, unchanged);
    assert_eq!(processor.report().clipped_samples, 0);
    assert_eq!(processor.report().original_full_scale_samples, 2);
}

#[test]
fn noise_gate_respects_the_floor_knee_and_unity() {
    let response = |relative: f64, reduction_db| {
        let mut gate = Gate::new(&NoiseReduction {
            threshold_db: -40.0,
            reduction_db,
        });
        let input = relative * gate.threshold;
        for _ in 0..4_800 {
            gate.gain(input);
        }
        gate.gain(input)
    };
    assert!((response(0.45, 20.0) - 0.1).abs() < 1e-6);
    assert!((response(0.75, 20.0) - 0.55).abs() < 1e-6);
    assert!((response(1.1, 20.0) - 1.0).abs() < 1e-6);
    assert_eq!(response(0.0, 0.0), 1.0);
}

#[test]
fn dialogue_filters_and_fades_are_invariant_to_chunk_boundaries() {
    let document = Document::new(32, 32).unwrap();
    let mut first = vec![[140, -140]; 4_000];
    first[1_250..2_750].fill([10_000, -10_000]);
    let mut second = first.clone();
    let program = program(first.len() as u64);
    let settings = EpisodeAudioSettings {
        dialogue: DialogueSettings {
            noise: Some(NoiseReduction {
                threshold_db: -40.0,
                reduction_db: 20.0,
            }),
            leveling: Some(SpeechLeveling {
                dynamics: DynamicsSettings {
                    threshold_db: -18.0,
                    ratio: 4.0,
                    attack_ms: 8.0,
                    release_ms: 120.0,
                },
                makeup_db: 2.0,
            }),
            fade_ms: Some(10),
        },
        ..EpisodeAudioSettings::default()
    };
    let mut whole = EpisodeAudioProcessor::new(&document, &program, &settings, 0).unwrap();
    let mut chunked = EpisodeAudioProcessor::new(&document, &program, &settings, 0).unwrap();
    whole.mix(0, &mut first).unwrap();
    let mut first_sample = 0;
    for block in second.chunks_mut(333) {
        chunked.mix(first_sample, block).unwrap();
        first_sample += block.len() as u64;
    }
    assert_eq!(first, second);
    assert_eq!(first[0], [0; 2]);
    assert_eq!(first[1_999], [0; 2]);
    assert_eq!(first[2_000], [0; 2]);
    assert!(first[900][0].abs() < 50);
    assert!(first[1_800][0] > 4_000);
    assert_eq!(
        whole.report().true_peak_dbtp,
        chunked.report().true_peak_dbtp
    );
}

#[test]
fn mixer_ducks_music_but_keeps_effects_and_recovers_in_music_only_sections() {
    let mut document = Document::new(32, 32).unwrap();
    let frames = 90_000u32;
    for (id, amplitude) in [("music", 6_000i16), ("effect", 1_000i16)] {
        let pcm = amplitude.to_le_bytes().repeat(frames as usize * 2);
        let wave = crate::audio::recording_pcm16_wav(48_000, 2, frames, &pcm).unwrap();
        document
            .apply_wav(WavPlacement::new(&wave, id, 0).unwrap())
            .unwrap();
    }
    let routes = document.audio_mix_routes().unwrap();
    let music = routes
        .iter()
        .find(|route| route.members.contains(&"music"))
        .unwrap()
        .id
        .clone();
    let effects = routes
        .iter()
        .find(|route| route.members.contains(&"effect"))
        .unwrap()
        .id
        .clone();
    let mut settings = EpisodeAudioSettings::default();
    settings.mix.music = Some(BedSettings {
        track: music,
        gain_db: 0.0,
    });
    settings.mix.effects = Some(BedSettings {
        track: effects,
        gain_db: 0.0,
    });
    let mut input = vec![[0; 2]; frames as usize];
    input[5_000..30_000].fill([14_000; 2]);
    let mut ducked = input.clone();
    let program = program(u64::from(frames));
    let mut flat = EpisodeAudioProcessor::new(&document, &program, &settings, 0).unwrap();
    flat.mix(0, &mut input).unwrap();
    settings.mix.ducking = Some(DynamicsSettings {
        threshold_db: -24.0,
        ratio: 4.0,
        attack_ms: 10.0,
        release_ms: 150.0,
    });
    let mut processor = EpisodeAudioProcessor::new(&document, &program, &settings, 0).unwrap();
    for (index, block) in ducked.chunks_mut(1_333).enumerate() {
        processor.mix(index as u64 * 1_333, block).unwrap();
    }
    assert_eq!(ducked[1_000], input[1_000]);
    assert!(ducked[25_000][0] < input[25_000][0] - 3_000);
    assert!(ducked[25_000][0] >= 15_000);
    assert_eq!(ducked[89_000], input[89_000]);
    assert_eq!(processor.report().samples, u64::from(frames));
    assert!(processor.report().integrated_lufs.is_some());
}

#[test]
fn sound_on_the_timeline_is_in_the_film_without_settings() {
    let mut document = Document::new(32, 32).unwrap();
    for (id, level) in [("music", 3_000i16), ("bell", 1_000)] {
        let pcm = level.to_le_bytes().repeat(9_600);
        let wave = crate::audio::recording_pcm16_wav(48_000, 2, 4_800, &pcm).unwrap();
        document
            .apply_wav(WavPlacement::new(&wave, id, 0).unwrap())
            .unwrap();
    }
    let program = program(4_800);
    let film = |document: &Document| {
        let mut samples = vec![[100, 100]; 4_800];
        prepare_episode_pcm_mix(document, &program)
            .unwrap()
            .expect("a project with sound has a mix")
            .mix(0, &mut samples)
            .unwrap();
        samples[2_000]
    };
    assert_eq!(film(&document), [4_100; 2]);

    // A role changes the level of its own track only.
    let track = document
        .audio_mix_routes()
        .unwrap()
        .iter()
        .find(|route| route.members.contains(&"music"))
        .unwrap()
        .id
        .clone();
    let mut settings = EpisodeAudioSettings::default();
    settings.mix.music = Some(BedSettings {
        track,
        gain_db: -60.0,
    });
    document.edit_episode_audio(Some(settings)).unwrap();
    assert_eq!(film(&document), [1_103; 2]);
}

#[test]
fn broadcast_loudness_reflects_a_reference_tone_and_true_peak_detects_intersample_gain() {
    let mut meter = meter::Meter::default();
    for frame in 0..48_000 {
        let phase = f64::from(frame) * 997.0 * std::f64::consts::TAU / 48_000.0;
        meter.frame([phase.sin(), 0.0], 0);
    }
    let report = meter.report(-14.0, -1.0);
    assert!(
        (report.integrated_lufs.unwrap() + 3.01).abs() < 0.08,
        "{report:?}"
    );
    assert!(report.true_peak_above_target);

    let mut meter = meter::Meter::default();
    for _ in 0..200 {
        for sample in [0.65, 0.65, -0.65, -0.65] {
            meter.frame([sample; 2], 0);
        }
    }
    let report = meter.report(-14.0, -1.0);
    assert!(report.true_peak_dbtp.unwrap() > report.sample_peak_dbfs.unwrap() + 1.0);
}

#[test]
fn episode_audio_is_guarded_and_undoes_with_the_project_snapshot() {
    let root = std::env::temp_dir().join(format!("liris-episode-audio-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let project = ProjectFile::new(root.join("episode.json"));
    let saved = project.create(Document::new(32, 32).unwrap()).unwrap();
    let mut settings = EpisodeAudioSettings::default();
    settings.dialogue.fade_ms = Some(16);
    settings.mix.dialogue_gain_db = 2.0;
    let edit = || ProjectEdit::EpisodeAudio(Some(Box::new(settings.clone())));
    assert!(project.update(None, edit()).is_err());
    let next = project.update(Some(saved.revision), edit()).unwrap();
    assert_eq!(
        project.read().unwrap().document.episode_audio(),
        Some(&settings)
    );
    assert!(project.update(Some(saved.revision), edit()).is_err());
    let undone = project
        .update(Some(next.revision), ProjectEdit::Undo)
        .unwrap();
    assert!(undone.document.episode_audio().is_none());
    let redone = project
        .update(Some(undone.revision), ProjectEdit::Redo)
        .unwrap();
    assert_eq!(redone.document.episode_audio(), Some(&settings));
    std::fs::remove_dir_all(root).unwrap();
}
