use super::*;
use serde_json::{Value, json};

fn range(recording: &str, start_us: u64, end_us: u64) -> SourceRange {
    SourceRange {
        recording: recording.into(),
        start_us,
        end_us,
    }
}

fn mutate(doc: &mut Document, revision: u64, edit: Value) -> Result<(), String> {
    doc.edit_episode(
        serde_json::from_value(edit).unwrap(),
        revision,
        revision + 1,
    )
}

fn specimen(protected: bool, dissolve: bool) -> Document {
    let mut doc = Document::new(64, 48).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":20,"frames":20})])
        .unwrap();
    doc.recordings = ["take", "alternate"]
        .map(|name| RecordingSource {
            id: name.into(),
            path: format!("{name}.mov"),
            sha256: "2".repeat(64),
            byte_length: 1024,
            duration_us: 2_000_000,
            width: 64,
            height: 48,
            rotation: 0,
            time_base: RecordingRational {
                numerator: 1,
                denominator: 20,
            },
            fps: RecordingRational {
                numerator: 20,
                denominator: 1,
            },
            video_stream_index: 0,
            audio: None,
            transcript: None,
        })
        .to_vec()
        .into();
    doc.edit_episode(
        EpisodeEdit::Save {
            proposal: EpisodeProposal {
                brief: EpisodeBrief {
                    audience: "Ceramic workshop".into(),
                    target_duration_us: 1_000_000,
                    protected: if protected {
                        vec![ProtectedMoment {
                            id: "keep".into(),
                            // Only arrival covers this span. The detail shot ends at 650 ms.
                            source: range("take", 700_000, 780_000),
                            label: "Keep this label".into(),
                        }]
                    } else {
                        Vec::new()
                    },
                },
                clips: vec![
                    EpisodeClip {
                        id: "arrival".into(),
                        source: range("take", 500_000, 1_000_000),
                        reason: "Open the room".into(),
                        speed: Some(RecordingRational {
                            numerator: 5,
                            denominator: 4,
                        }),
                        transition: if dissolve {
                            EpisodeTransition::CrossDissolve {
                                to: "detail".into(),
                                frames: 4,
                            }
                        } else {
                            EpisodeTransition::Cut
                        },
                    },
                    EpisodeClip {
                        id: "detail".into(),
                        source: range("take", 250_000, 650_000),
                        reason: "Show the tile".into(),
                        speed: None,
                        transition: EpisodeTransition::Cut,
                    },
                ],
            },
        },
        0,
        1,
    )
    .unwrap();
    mutate(
        &mut doc,
        1,
        json!({"action":"decide","id":"arrival","decision":"accepted"}),
    )
    .unwrap();
    mutate(
        &mut doc,
        2,
        json!({"action":"decide","id":"detail","decision":"accepted"}),
    )
    .unwrap();
    mutate(&mut doc, 3, json!({"action":"apply"})).unwrap();
    doc
}

fn replacement(start: u64, end: u64) -> Value {
    json!({"action":"replace_source","id":"arrival","source":range("alternate",start,end)})
}

#[test]
fn replacement_reopens_as_pending_and_keeps_exact_approved_clock_until_reapplied() {
    let mut doc = specimen(false, true);
    let old = doc.episode_program().unwrap().clone();
    let before = doc.resolve_episode_program().unwrap().unwrap();
    mutate(&mut doc, 4, replacement(120_000, 620_000)).unwrap();
    assert_eq!(doc.episode_program().unwrap(), &old);
    let mut doc: Document = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let choice = &doc.episode_draft().unwrap().choices[0];
    assert_eq!(choice.decision, EpisodeDecision::Pending);
    assert!(choice.replacement_pending);
    assert_eq!(choice.clip.id, old.clips[0].id);
    assert_eq!(choice.clip.transition, old.clips[0].transition);
    assert_eq!(choice.clip.reason, old.clips[0].reason);
    assert_eq!(choice.clip.speed, old.clips[0].speed);
    assert!(
        mutate(&mut doc, 5, json!({"action":"apply"}))
            .unwrap_err()
            .contains("Accept")
    );
    assert!(
        mutate(
            &mut doc,
            5,
            json!({"action":"trim","id":"arrival","start_us":0,"end_us":1_000_000})
        )
        .unwrap_err()
        .contains("staged replacement")
    );
    mutate(
        &mut doc,
        5,
        json!({"action":"decide","id":"arrival","decision":"accepted"}),
    )
    .unwrap();
    let checks = doc.episode_media_checks(&EpisodeEdit::Apply).unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].id, "alternate");
    mutate(&mut doc, 6, json!({"action":"apply"})).unwrap();
    let after = doc.resolve_episode_program().unwrap().unwrap();
    assert_eq!(before.frame_count, after.frame_count);
    assert_eq!(before.sample_count, after.sample_count);
    assert_eq!(before.duration_us, after.duration_us);
    for (a, b) in before.clips.iter().zip(&after.clips) {
        assert_eq!(
            (a.start_frame, a.end_frame, a.start_sample, a.end_sample),
            (b.start_frame, b.end_frame, b.start_sample, b.end_sample)
        );
    }
    assert_eq!(
        after.clips[0].clip.source,
        range("alternate", 120_000, 620_000)
    );
    assert_eq!(before.clips[1].clip, after.clips[1].clip);
    assert!(!doc.episode_draft().unwrap().choices[0].replacement_pending);
}

#[test]
fn replacement_refuses_locks_duration_loss_protected_moments_and_missing_handles() {
    let mut doc = specimen(false, true);
    let saved = serde_json::to_vec(&doc).unwrap();
    assert!(
        mutate(&mut doc, 4, replacement(100_000, 550_000))
            .unwrap_err()
            .contains("exact approved")
    );
    assert!(
        mutate(&mut doc, 4, replacement(1_500_000, 2_000_000))
            .unwrap_err()
            .contains("handles")
    );
    assert!(
        mutate(
            &mut doc,
            4,
            json!({
                "action":"replace_source","id":"arrival","source":range("missing",0,500_000)
            })
        )
        .is_err()
    );
    assert_eq!(serde_json::to_vec(&doc).unwrap(), saved);
    mutate(
        &mut doc,
        4,
        json!({"action":"lock","id":"arrival","locked":true}),
    )
    .unwrap();
    assert!(
        mutate(&mut doc, 5, replacement(100_000, 600_000))
            .unwrap_err()
            .contains("locked")
    );
    let mut protected = specimen(true, false);
    assert!(
        mutate(&mut protected, 4, replacement(100_000, 600_000))
            .unwrap_err()
            .contains("protected")
    );
}

#[test]
fn staged_range_reassessment_stays_verified_and_discard_restores_the_original() {
    let mut doc = specimen(false, false);
    let original = doc.episode_program().unwrap().clone();
    mutate(&mut doc, 4, replacement(120_000, 620_000)).unwrap();
    mutate(
        &mut doc,
        5,
        json!({"action":"decide","id":"arrival","decision":"accepted"}),
    )
    .unwrap();
    let refreshed = replacement(130_000, 630_000);
    let edit: EpisodeEdit = serde_json::from_value(refreshed.clone()).unwrap();
    assert_eq!(doc.episode_media_checks(&edit).unwrap()[0].id, "alternate");
    mutate(&mut doc, 6, refreshed).unwrap();
    assert_eq!(
        doc.episode_draft().unwrap().choices[0].decision,
        EpisodeDecision::Pending
    );
    assert_eq!(doc.episode_program().unwrap(), &original);
    assert!(
        mutate(
            &mut doc,
            7,
            json!({"action":"decide","id":"arrival","decision":"rejected"})
        )
        .unwrap_err()
        .contains("Discard")
    );
    mutate(
        &mut doc,
        7,
        json!({"action":"discard_replacement","id":"arrival"}),
    )
    .unwrap();
    let restored = &doc.episode_draft().unwrap().choices[0];
    assert_eq!(restored.decision, EpisodeDecision::Accepted);
    assert_eq!(restored.clip, original.clips[0]);
    assert!(!restored.replacement_pending);
    assert!(
        doc.episode_media_checks(&EpisodeEdit::Apply)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn staged_dissolve_rejects_an_edit_that_would_strand_discard() {
    let mut doc = specimen(false, true);
    let edit = json!({"action":"replace_source","id":"detail","source":range("alternate",600_000,1_000_000)});
    mutate(&mut doc, 4, edit.clone()).unwrap();
    let saved = serde_json::to_vec(&doc).unwrap();
    let error = mutate(
        &mut doc,
        5,
        json!({
            "action":"dissolve","id":"arrival","to":"detail","frames":12
        }),
    )
    .unwrap_err();
    assert!(error.contains("prevent discarding") && error.contains("handles"));
    assert_eq!(serde_json::to_vec(&doc).unwrap(), saved);
    mutate(
        &mut doc,
        5,
        json!({"action":"lock","id":"arrival","locked":true}),
    )
    .unwrap();
    let changed = json!({"action":"replace_source","id":"detail","source":range("alternate",620_000,1_020_000)});
    assert!(
        mutate(&mut doc, 6, changed)
            .unwrap_err()
            .contains("Unlock the other shot")
    );
    mutate(
        &mut doc,
        6,
        json!({"action":"discard_replacement","id":"detail"}),
    )
    .unwrap();
    let draft = doc.episode_draft().unwrap();
    assert!(draft.choices[0].locked);
    assert_eq!(
        draft.choices[1].clip.source,
        range("take", 250_000, 650_000)
    );
}

#[test]
fn discard_all_can_restore_two_replacements_that_jointly_preserve_protected_moments() {
    let mut doc = specimen(false, false);
    let mut proposal = doc.episode_program().unwrap().clone();
    proposal.clips[1].source.recording = "alternate".into();
    proposal.clips.push(EpisodeClip {
        id: "safety".into(),
        reason: "Supplementary take".into(),
        source: range("take", 500_000, 700_000),
        speed: None,
        transition: EpisodeTransition::Cut,
    });
    proposal.brief.protected = vec![
        ProtectedMoment {
            id: "keep-a".into(),
            label: "Keep A".into(),
            source: range("take", 550_000, 600_000),
        },
        ProtectedMoment {
            id: "keep-b".into(),
            label: "Keep B".into(),
            source: range("alternate", 400_000, 450_000),
        },
    ];
    doc.edit_episode(
        EpisodeEdit::Save {
            proposal: EpisodeProposal {
                brief: proposal.brief,
                clips: proposal.clips,
            },
        },
        4,
        5,
    )
    .unwrap();
    for (revision, id) in [(5, "arrival"), (6, "detail"), (7, "safety")] {
        mutate(
            &mut doc,
            revision,
            json!({"action":"decide","id":id,"decision":"accepted"}),
        )
        .unwrap();
    }
    mutate(&mut doc, 8, json!({"action":"apply"})).unwrap();
    mutate(&mut doc, 9, replacement(250_000, 750_000)).unwrap();
    mutate(
        &mut doc,
        10,
        json!({"action":"replace_source","id":"detail","source":range("take",500_000,900_000)}),
    )
    .unwrap();
    mutate(
        &mut doc,
        11,
        json!({"action":"decide","id":"safety","decision":"rejected"}),
    )
    .unwrap();
    let saved = serde_json::to_vec(&doc).unwrap();
    let error = mutate(
        &mut doc,
        12,
        json!({"action":"discard_replacement","id":"arrival"}),
    )
    .unwrap_err();
    assert!(error.contains("Discard all") && error.contains("protected"));
    assert_eq!(serde_json::to_vec(&doc).unwrap(), saved);
    mutate(&mut doc, 12, json!({"action":"discard_all_replacements"})).unwrap();
    let choices = &doc.episode_draft().unwrap().choices;
    assert_eq!(choices[0].clip.source.recording, "take");
    assert_eq!(choices[1].clip.source.recording, "alternate");
    assert!(choices.iter().all(|choice| !choice.replacement_pending));
    assert!(
        doc.resolve_episode_draft()
            .unwrap()
            .unwrap()
            .uncovered_protected
            .is_empty()
    );
}
