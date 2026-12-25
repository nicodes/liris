use std::{fs, path::PathBuf};

use super::*;

struct TemporaryDirectory(PathBuf);

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    root: RecordingRoot,
    cache: ProxyCache,
    source: RecordingSource,
    bytes: Vec<u8>,
    base: TemporaryDirectory,
}

impl Fixture {
    fn new() -> Self {
        let base = fs::canonicalize(env::temp_dir())
            .unwrap()
            .join(format!("liris-proxy-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&base).unwrap();
        let media = base.join("original");
        let cache = base.join("cache");
        fs::create_dir(&media).unwrap();
        fs::create_dir(&cache).unwrap();
        let bytes = local_mp4();
        fs::write(media.join("take.mp4"), &bytes).unwrap();
        let root = RecordingRoot::new(&media).unwrap();
        let mut file = root.open_movie("take.mp4").unwrap();
        let (sha256, byte_length) = super::super::fingerprint(&mut file).unwrap();
        let source = RecordingSource {
            id: "test-recording".into(),
            path: "take.mp4".into(),
            sha256,
            byte_length,
            duration_us: 10_000_000,
            width: 1280,
            height: 720,
            rotation: 0,
            time_base: RecordingRational {
                numerator: 1,
                denominator: 24_000,
            },
            fps: RecordingRational {
                numerator: 24_000,
                denominator: 1001,
            },
            video_stream_index: 0,
            matrix: None,
            audio: None,
            transcript: None,
            speaker_aliases: Default::default(),
            slate: Default::default(),
        };
        let cache = ProxyCache::new(cache).unwrap();
        Self {
            root,
            cache,
            source,
            bytes,
            base: TemporaryDirectory(base),
        }
    }

    fn install(&self) -> String {
        self.install_for(&self.source)
    }

    fn install_for(&self, source: &RecordingSource) -> String {
        let key = source_key(source).unwrap();
        let generation = uuid::Uuid::new_v4().simple().to_string();
        let name = media_name(&key, &generation);
        let mut temp = TempFile::create(&self.cache).unwrap();
        temp.file.as_mut().unwrap().write_all(&self.bytes).unwrap();
        temp.install(&name).unwrap();
        let proxy = ProxyMetadata {
            source_sha256: source.sha256.clone(),
            source_video_stream_index: source.video_stream_index,
            source_time_base: source.time_base,
            source_origin_us: 400,
            source_rotation: source.rotation,
            sha256: source.sha256.clone(),
            byte_length: source.byte_length,
            duration_us: source.duration_us,
            origin_us: 0,
            width: 960,
            height: 540,
            rotation: 0,
            time_base: source.time_base,
            fps: source.fps,
            video_stream_index: 0,
            audio: source.audio.as_ref().map(|_| RecordingAudio {
                stream_index: 1,
                sample_rate: 48_000,
                channels: 2,
            }),
            audio_end_sample: None,
        };
        self.cache
            .write_json(
                &format!("{key}.json"),
                &Entry::new(generation, source, proxy),
            )
            .unwrap();
        name
    }
}

fn local_mp4() -> Vec<u8> {
    fn atom(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [&(data.len() as u32 + 8).to_be_bytes()[..], kind, data].concat()
    }
    let entry = atom(b"avc1", &[0, 0, 0, 0, 0, 0, 0, 1]);
    let dref = atom(
        b"dref",
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            atom(b"url ", &[0, 0, 0, 1]).as_slice(),
        ]
        .concat(),
    );
    let stsd = atom(
        b"stsd",
        &[&[0, 0, 0, 0, 0, 0, 0, 1], entry.as_slice()].concat(),
    );
    let media = atom(
        b"minf",
        &[atom(b"dinf", &dref), atom(b"stbl", &stsd)].concat(),
    );
    let track = atom(b"trak", &atom(b"mdia", &media));
    [
        atom(b"ftyp", b"isom\0\0\0\0"),
        atom(b"moov", &track),
        atom(b"mdat", b"pixels"),
    ]
    .concat()
}

#[test]
fn proxy_verifies_cache_bytes_while_original_is_offline() {
    let fixture = Fixture::new();
    let cache = &fixture.cache;
    let source = &fixture.source;
    assert!(matches!(cache.open(source), ProxyResolution::Missing));
    let name = fixture.install();
    fs::remove_file(fixture.base.0.join("original/take.mp4")).unwrap();
    assert_eq!(
        ProxyCache::original_presence(Some(&fixture.root), source),
        OriginalPresence::Missing
    );
    let ProxyResolution::Ready(mut proxy) = cache.open(source) else {
        panic!("Expected offline proxy")
    };
    let mut bytes = Vec::new();
    proxy.file().read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, fixture.bytes);
    assert_eq!(proxy.metadata().source_origin_us, 400);
    assert!(proxy.check_unchanged().is_ok());
    drop(proxy);

    let mut stale = source.clone();
    stale.rotation = 90;
    assert!(matches!(cache.open(&stale), ProxyResolution::Stale));
    // The generation remains reusable after an identical recording has been relinked.
    let mut relinked = source.clone();
    relinked.path = "another-take.mov".into();
    assert!(matches!(cache.open(&relinked), ProxyResolution::Ready(_)));

    let mut tampered = fixture.bytes.clone();
    *tampered.last_mut().unwrap() ^= 1;
    let mut replacement = TempFile::create(cache).unwrap();
    replacement
        .file
        .as_mut()
        .unwrap()
        .write_all(&tampered)
        .unwrap();
    replacement.install(&name).unwrap();
    assert!(
        matches!(cache.open(source), ProxyResolution::Invalid(detail) if detail.contains("digest"))
    );
    assert!(cache.remove(source).unwrap());
    assert!(matches!(cache.open(source), ProxyResolution::Missing));
}

#[test]
fn cancelled_rebuild_keeps_existing_cache_generation_and_cleans_job() {
    let fixture = Fixture::new();
    fixture.install();
    let mut updates = Vec::new();
    let result = fixture.cache.build(
        &fixture.root,
        &fixture.source,
        true,
        || true,
        |progress| updates.push(progress.stage),
    );
    assert!(result.unwrap_err().contains("cancelled"));
    assert_eq!(updates, [ProxyStage::VerifyOriginal]);
    assert!(fixture.cache.progress(&fixture.source).unwrap().is_none());
    assert!(matches!(
        fixture.cache.open(&fixture.source),
        ProxyResolution::Ready(_)
    ));
    assert!(fixture.base.0.join("original/take.mp4").is_file());
}

#[test]
fn proxy_cache_refuses_to_generate_inside_media_root() {
    let fixture = Fixture::new();
    let overlapping = ProxyCache::new(fixture.root.selected()).unwrap();
    let result = overlapping.build(&fixture.root, &fixture.source, false, || false, |_| {});
    assert!(result.unwrap_err().contains("separate"));
    assert!(
        !fixture
            .root
            .selected()
            .join("liris-recording-proxies-v1")
            .exists()
    );
}

#[test]
fn imported_transcript_is_absent_from_proxy_identity_and_cache_metadata() {
    use crate::recordings::{PreparedRecording, RecordingEdit, transcript::Transcript};
    use crate::{Document, ProjectEdit, ProjectFile};

    let mut fixture = Fixture::new();
    fixture.source.audio = Some(RecordingAudio {
        stream_index: 1,
        sample_rate: 48_000,
        channels: 2,
    });
    let project = ProjectFile::new(fixture.base.0.join("recording.json"));
    let initial = project.create(Document::new(32, 32).unwrap()).unwrap();
    let linked = project
        .update(
            Some(initial.revision),
            ProjectEdit::Recording(RecordingEdit::Attach(PreparedRecording::known(
                fixture.source.clone(),
            ))),
        )
        .unwrap();
    let source = linked.document.recording(&fixture.source.id).unwrap();
    fixture.install_for(source);

    let private_text = "A transcript marker stays in the project. ".repeat(140);
    let input = serde_json::to_vec(&serde_json::json!({
        "language": "en",
        "segments":(0..3).map(|i| serde_json::json!({
            "start": i, "end": i + 1, "text": private_text,
        })).collect::<Vec<_>>(),
    }))
    .unwrap();
    assert!(input.len() > MAX_ENTRY_BYTES as usize);
    let imported = Transcript::import(source, &input).unwrap();
    let updated = project
        .update(
            Some(linked.revision),
            ProjectEdit::Recording(RecordingEdit::SetTranscript {
                id: source.id.clone(),
                transcript: imported,
                replace: false,
            }),
        )
        .unwrap();
    let updated = updated.document.recording(&source.id).unwrap();
    let ProxyResolution::Ready(proxy) = fixture.cache.open(updated) else {
        panic!("Importing a transcript must preserve a ready cached proxy");
    };
    assert!((*proxy).into_recording(updated).is_ok());

    fixture.install_for(updated);
    assert!(matches!(
        fixture.cache.open(updated),
        ProxyResolution::Ready(_)
    ));
    let key = source_key(updated).unwrap();
    let mut manifest = String::new();
    fixture
        .cache
        .directory()
        .unwrap()
        .open(&format!("{key}.json"))
        .unwrap()
        .read_to_string(&mut manifest)
        .unwrap();
    assert!(manifest.len() < MAX_ENTRY_BYTES as usize);
    assert!(!manifest.contains("transcript"));
    assert!(!manifest.contains("A transcript marker"));

    let mut changed = updated.clone();
    changed.width += 1;
    assert!(matches!(
        fixture.cache.open(&changed),
        ProxyResolution::Stale
    ));
}
