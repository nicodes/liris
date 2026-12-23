//! Bounded audio interchange with a separately operated plug-in host.
use std::{
    io::{Cursor, Read},
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zip::{CompressionMethod, ZipArchive, unstable::read::ZipIterable};

use super::{
    BounceContainer, Document, WavDepth, WavPlacement, digest,
    stems::StemSource,
    wav::{Format, header},
};
use crate::interchange::PackageWriter;
mod transfer;
pub use transfer::PluginAutomationTransfer;

pub const PLUGIN_BOUNCE_MAX_WAV: usize = 8 * 1024 * 1024;
pub const PLUGIN_BOUNCE_MAX_PACKAGE: usize = PLUGIN_BOUNCE_MAX_WAV + 128 * 1024;
const MAX_FRAMES: u32 = 1_000_000;
const OFFLINE_MAX_AMPLITUDE: f32 = 64.0;
pub const PLUGIN_AUTOMATION_MAX_BYTES: usize = 64 * 1024;
const MAX_MANIFEST: usize = PLUGIN_AUTOMATION_MAX_BYTES + 4096;
const MAX_POINTS: usize = 512;
pub const PLUGIN_PARAM_MAX_COUNT: usize = 4096;
pub const PLUGIN_CATALOG_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginFormat {
    Clap,
    Vst3,
}

impl PluginFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Clap => "CLAP",
            Self::Vst3 => "VST3",
        }
    }
    fn valid_effect(self, effect: &str) -> bool {
        match self {
            PluginFormat::Clap => {
                !effect.is_empty()
                    && effect.len() <= 128
                    && effect.bytes().all(|byte| byte.is_ascii_graphic())
            }
            PluginFormat::Vst3 => {
                effect.len() == 32
                    && effect
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte))
            }
        }
    }
}

/// A versioned metadata report for one digest-pinned offline effect.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PluginParameterCatalog {
    pub version: u32,
    pub format: PluginFormat,
    pub effect: String,
    pub plugin_sha256: String,
    pub parameters: Vec<PluginParameter>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PluginParameter {
    pub id: u32,
    pub name: String,
    pub unit: String,
    pub module: String,
    pub minimum: f64,
    pub maximum: f64,
    pub default: f64,
    pub step: Option<f64>,
    pub automatable: bool,
    pub read_only: bool,
    pub hidden: bool,
    pub bypass: bool,
    pub native_flags: u32,
}

impl PluginParameterCatalog {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || !self.format.valid_effect(&self.effect)
            || !valid_digest(&self.plugin_sha256)
            || self.parameters.len() > PLUGIN_PARAM_MAX_COUNT
        {
            return Err("Invalid offline plug-in parameter catalog identity or count".into());
        }
        let mut previous = None;
        for parameter in &self.parameters {
            let text = [
                (parameter.name.as_str(), 160),
                (&parameter.unit, 80),
                (&parameter.module, 160),
            ];
            if parameter.id == u32::MAX
                || previous.is_some_and(|last| last >= parameter.id)
                || text.into_iter().any(|(value, limit)| {
                    value.chars().count() > limit || value.chars().any(char::is_control)
                })
                || !parameter.minimum.is_finite()
                || !parameter.maximum.is_finite()
                || !(parameter.minimum..=parameter.maximum).contains(&parameter.default)
                || parameter
                    .step
                    .is_some_and(|step| !step.is_finite() || step <= 0.0)
                || (self.format == PluginFormat::Vst3
                    && (parameter.minimum, parameter.maximum) != (0.0, 1.0))
            {
                return Err(format!(
                    "Invalid metadata for offline plug-in parameter {}",
                    parameter.id
                ));
            }
            previous = Some(parameter.id);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PluginAutomation {
    pub version: u32,
    pub format: PluginFormat,
    pub effect: String,
    pub plugin_sha256: String,
    pub points: Vec<AutomationPoint>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationPoint {
    pub sample: u32,
    pub parameter: u32,
    pub value: f64,
}

impl PluginAutomation {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > PLUGIN_AUTOMATION_MAX_BYTES {
            return Err("Plug-in automation exceeds 64 KiB".into());
        }
        serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid plug-in automation: {error}"))
    }

    pub fn validate(&self, frames: u32) -> Result<(), String> {
        if self.version != 1
            || !self.format.valid_effect(&self.effect)
            || !valid_digest(&self.plugin_sha256)
            || self.points.is_empty()
            || self.points.len() > MAX_POINTS
        {
            return Err("Use a version 1 automation document with a valid plug-in identity and 1–512 points".into());
        }
        let mut previous = None;
        for point in &self.points {
            let key = (point.sample, point.parameter);
            if point.sample >= frames
                || point.parameter == u32::MAX
                || !point.value.is_finite()
                || previous.is_some_and(|last| last >= key)
                || (self.format == PluginFormat::Vst3 && !(0.0..=1.0).contains(&point.value))
            {
                return Err("Automation points must have finite values and unique sample/parameter pairs in ascending order within the bounce range. VST3 values must be normalized to 0–1".into());
            }
            previous = Some(key);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u32,
    revision: u64,
    track: String,
    start: u32,
    end: u32,
    sample_rate: u32,
    input_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automation: Option<PluginAutomation>,
}

impl Request {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || !crate::valid_layer_id(&self.track)
            || self.start >= self.end
            || self.end > super::AUDIO_MAX_END
            || self.frames() > MAX_FRAMES
            || !matches!(self.sample_rate, 44_100 | 48_000)
            || !valid_digest(&self.input_sha256)
        {
            return Err("Invalid external plug-in bounce manifest".into());
        }
        if let Some(automation) = &self.automation {
            automation.validate(self.frames())?;
        }
        Ok(())
    }

    fn frames(&self) -> u32 {
        self.end - self.start
    }

    fn check(&self, document: &Document, revision: u64) -> Result<(), String> {
        revision_is(revision, self.revision)?;
        let (rate, current) = document.plugin_bounce_input(&self.track, self.start, self.end)?;
        if rate != self.sample_rate || digest(&current) != self.input_sha256 {
            return Err(
                "External bounce request does not match the saved source track and range".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExternalBounceOrigin {
    request: Request,
    plug_in: String,
}

impl ExternalBounceOrigin {
    pub(super) fn validate(&self) -> Result<(), String> {
        self.request.validate()?;
        label(&self.plug_in)
    }
}

/// A normalized external WAV and the saved source that it was prepared for.
pub struct PreparedPluginBounce {
    origin: ExternalBounceOrigin,
    placement: WavPlacement,
}

impl PreparedPluginBounce {
    pub fn read(
        packet: &[u8],
        take: &[u8],
        id: &str,
        plug_in: &str,
        revision: u64,
    ) -> Result<Self, String> {
        let (request, _) = read_package(packet)?;
        revision_is(revision, request.revision)?;
        label(plug_in)?;
        if take.len() > PLUGIN_BOUNCE_MAX_WAV {
            return Err("External plug-in take exceeds 8 MiB".into());
        }
        let mut placement = WavPlacement::new(take, id, request.start)?;
        let format = placement.wave.format;
        if format.channels != 2
            || format.sample_rate != request.sample_rate
            || format.frames != request.frames()
        {
            return Err(format!(
                "External take must be stereo at {} Hz and exactly {} sample frames",
                request.sample_rate,
                request.frames()
            ));
        }
        let origin = ExternalBounceOrigin {
            request,
            plug_in: plug_in.into(),
        };
        placement.clip.muted = true;
        placement.clip.bwf = None;
        placement.clip.external_bounce = Some(origin.clone());
        Ok(Self { origin, placement })
    }

    pub fn inspect(&self, document: &Document, revision: u64) -> Result<Value, String> {
        self.check(document, revision)?;
        if document.audio.as_ref().is_some_and(|audio| {
            audio
                .clips
                .iter()
                .any(|clip| clip.id == self.placement.clip.id)
        }) {
            return Err(format!(
                "Duplicate audio clip ID {:?}",
                self.placement.clip.id
            ));
        }
        Ok(json!({
            "revision": revision, "source":self.origin.request, "plugin":self.origin.plug_in,
            "clip":self.placement.clip.id, "new_clip_muted":true,
            "take":{"frames":self.placement.clip.source_frames,"channels":2,
                "sample_rate":self.placement.wave.format.sample_rate,"bit_depth":self.placement.clip.bit_depth,
                "sha256":self.placement.clip.asset},
        }))
    }

    pub(crate) fn apply(self, document: &mut Document, revision: u64) -> Result<(), String> {
        self.check(document, revision)?;
        document.place_audio_clip(self.placement)
    }

    fn check(&self, document: &Document, revision: u64) -> Result<(), String> {
        self.origin.request.check(document, revision)
    }
}

/// A request checked against a saved document, with its canonical stereo float audio.
pub struct ReviewedPluginBounce {
    request: Request,
    input: Vec<u8>,
}

impl ReviewedPluginBounce {
    pub fn read(packet: &[u8], document: &Document, revision: u64) -> Result<Self, String> {
        let (request, input) = read_package(packet)?;
        request.check(document, revision)?;
        validate_offline_wav(&input, request.sample_rate, request.frames())?;
        Ok(Self { request, input })
    }

    /// Rechecks the saved source before releasing an offline result.
    pub fn check_source(&self, document: &Document, revision: u64) -> Result<(), String> {
        self.request.check(document, revision)
    }

    pub fn audio(&self) -> (&[u8], u32, u32) {
        (&self.input, self.request.sample_rate, self.request.frames())
    }

    pub fn range(&self) -> (&str, u32, u32) {
        (&self.request.track, self.request.start, self.request.end)
    }

    pub fn automation(&self) -> Option<&PluginAutomation> {
        self.request.automation.as_ref()
    }

    pub fn check_audition_window(&self, from: u32, to: Option<u32>) -> Result<(), String> {
        let (_, rate, frames) = self.audio();
        audition_end(rate, frames, from, to).map(|_| ())
    }

    /// Takes a listening window after full-length offline processing.
    pub fn audition(
        &self,
        full_return: &[u8],
        from: u32,
        to: Option<u32>,
    ) -> Result<PluginBounceAudition, String> {
        let (dry, sample_rate, frames) = self.audio();
        audition_window(
            dry,
            full_return,
            sample_rate,
            frames,
            self.request.start,
            from,
            to,
        )
    }

    pub fn with_automation(
        mut self,
        automation: Option<PluginAutomation>,
    ) -> Result<Vec<u8>, String> {
        self.request.automation = automation;
        self.request.validate()?;
        package(&self.request, &self.input)
    }

    /// Rechecks the source and writes a new WAV without modifying its project.
    pub fn write_return(
        &self,
        document: &Document,
        revision: u64,
        path: &Path,
        output: &[u8],
    ) -> Result<(), String> {
        self.request.check(document, revision)?;
        validate_offline_wav(output, self.request.sample_rate, self.request.frames())?;
        crate::project::store(path, output, false).map_err(|error| error.to_string())
    }
}

/// Matched sample windows from one verified request and its completed return.
pub struct PluginBounceAudition {
    pub dry: Vec<u8>,
    pub processed: Vec<u8>,
    sample_rate: u32,
    request_frames: u32,
    request_start: u32,
    from: u32,
    to: u32,
}

impl PluginBounceAudition {
    pub fn report(&self, revision: u64) -> Value {
        json!({
            "kind":"offline-plugin-bounce-audition",
            "revision":revision,
            "sample_rate":self.sample_rate,"channels":2,"frames":self.to-self.from,
            "from":self.from,"to":self.to,"request_frames":self.request_frames,
            "project_start":self.request_start+self.from,"project_end":self.request_start+self.to,
        })
    }
}

fn audition_end(
    sample_rate: u32,
    request_frames: u32,
    from: u32,
    to: Option<u32>,
) -> Result<u32, String> {
    let max_to = from.saturating_add(sample_rate * 4).min(request_frames);
    let to = to.unwrap_or(max_to);
    if to <= from || to > max_to {
        return Err(
            "Audition needs a nonempty window within the request and at most four seconds".into(),
        );
    }
    Ok(to)
}

fn audition_window(
    dry: &[u8],
    full_return: &[u8],
    sample_rate: u32,
    request_frames: u32,
    request_start: u32,
    from: u32,
    to: Option<u32>,
) -> Result<PluginBounceAudition, String> {
    let to = audition_end(sample_rate, request_frames, from, to)?;
    // Validate the entire return, including samples beyond the listening window.
    let offset = validate_offline_wav(full_return, sample_rate, request_frames)?;
    let output_header = header(Format {
        sample_rate,
        channels: 2,
        frames: to - from,
        depth: WavDepth::Float32,
    });
    let slice = |wav: &[u8]| {
        let mut output = output_header.clone();
        output.extend_from_slice(&wav[offset + from as usize * 8..offset + to as usize * 8]);
        output
    };
    Ok(PluginBounceAudition {
        dry: slice(dry),
        processed: slice(full_return),
        sample_rate,
        request_frames,
        request_start,
        from,
        to,
    })
}

/// Validates the exact WAV format used by the offline worker and returns the sample offset.
pub fn validate_offline_wav(wav: &[u8], sample_rate: u32, frames: u32) -> Result<usize, String> {
    if !matches!(sample_rate, 44_100 | 48_000) || !(1..=MAX_FRAMES).contains(&frames) {
        return Err(
            "Offline plug-in audio requires 44.1 or 48 kHz and 1–1,000,000 sample frames".into(),
        );
    }
    let expected = header(Format {
        sample_rate,
        channels: 2,
        frames,
        depth: WavDepth::Float32,
    });
    if wav.len() != expected.len() + frames as usize * 8 || !wav.starts_with(&expected) {
        return Err("Offline plug-in audio must be canonical stereo float WAV with the requested sample rate and length".into());
    }
    validate_offline_pcm(&wav[expected.len()..])?;
    Ok(expected.len())
}

/// Validate stereo little-endian float PCM for an isolated native effect.
pub fn validate_offline_pcm(samples: &[u8]) -> Result<(), String> {
    if !samples.len().is_multiple_of(8) {
        return Err("Offline plug-in audio requires complete stereo f32le frames".into());
    }
    if samples.chunks_exact(4).any(|sample| {
        let sample = f32::from_le_bytes(sample.try_into().expect("32-bit sample"));
        !sample.is_finite() || sample.abs() > OFFLINE_MAX_AMPLITUDE
    }) {
        return Err(
            "Offline plug-in audio contains a non-finite sample or exceeds 64 times full scale"
                .into(),
        );
    }
    Ok(())
}

impl Document {
    /// Lists audio lanes eligible to supply a stereo external render.
    pub fn plugin_bounce_tracks(&self) -> Result<Value, String> {
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let tracks = self
            .audio_mix_routes()?
            .into_iter()
            .filter(|track| !track.members.is_empty())
            .map(|track| json!({"id":track.id,"name":track.name}))
            .collect::<Vec<_>>();
        let final_frame = audio.clips.iter().map(super::Clip::end).max().unwrap_or(0);
        Ok(
            json!({"tracks":tracks,"sample_rate":audio.sample_rate,"end":final_frame,"max_frames":MAX_FRAMES}),
        )
    }

    /// Packages one isolated stereo route for processing in an external host.
    pub fn export_plugin_bounce(
        &self,
        revision: u64,
        track: &str,
        start: u32,
        end: u32,
    ) -> Result<Vec<u8>, String> {
        self.export_plugin_bounce_with_automation(revision, track, start, end, None)
    }

    pub fn export_plugin_bounce_with_automation(
        &self,
        revision: u64,
        track: &str,
        start: u32,
        end: u32,
        automation: Option<PluginAutomation>,
    ) -> Result<Vec<u8>, String> {
        if let Some(automation) = &automation {
            automation.validate(end.saturating_sub(start))?;
        }
        let (sample_rate, wav) = self.plugin_bounce_input(track, start, end)?;
        let manifest = Request {
            version: 1,
            revision,
            track: track.into(),
            start,
            end,
            sample_rate,
            input_sha256: digest(&wav),
            automation,
        };
        package(&manifest, &wav)
    }

    fn plugin_bounce_input(
        &self,
        track: &str,
        start: u32,
        end: u32,
    ) -> Result<(u32, Vec<u8>), String> {
        if !crate::valid_layer_id(track)
            || start >= end
            || end > super::AUDIO_MAX_END
            || end - start > MAX_FRAMES
        {
            return Err("Use a valid audio track and a half-open range of at most one million sample frames".into());
        }
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let routes = self.audio_mix_routes()?;
        let route = routes
            .iter()
            .find(|route| route.id == track)
            .ok_or("Unknown audio track for external bounce")?;
        if !audio.clips.iter().any(|clip| {
            route.members.contains(&clip.id.as_str())
                && clip.start < end
                && clip.end() > start
                && !clip.muted
        }) {
            return Err("Selected audio route has no audible clips in this range".into());
        }
        let wav = self.bounce_audio_checked(
            Some(start),
            Some(end),
            WavDepth::Float32,
            BounceContainer::Wav,
            Some(StemSource::AudioTrack(track)),
            None,
            || Ok(()),
        )?;
        if wav.len() > PLUGIN_BOUNCE_MAX_WAV {
            return Err("External bounce input exceeds 8 MiB".into());
        }
        Ok((audio.sample_rate, wav))
    }
}

pub fn write_plugin_bounce_package(path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::project::store(path, bytes, false).map_err(|error| error.to_string())
}

fn package(manifest: &Request, wav: &[u8]) -> Result<Vec<u8>, String> {
    let mut package = PackageWriter::new("external plug-in bounce");
    package.file(
        "request.json",
        &serde_json::to_vec_pretty(manifest).map_err(|error| error.to_string())?,
    )?;
    package.file("input.wav", wav)?;
    let packet = package.finish()?;
    if packet.len() > PLUGIN_BOUNCE_MAX_PACKAGE {
        return Err("External bounce package exceeds its size limit".into());
    }
    Ok(packet)
}

fn read_package(bytes: &[u8]) -> Result<(Request, Vec<u8>), String> {
    if bytes.len() > PLUGIN_BOUNCE_MAX_PACKAGE {
        return Err("External bounce package exceeds its size limit".into());
    }
    let physical =
        ZipIterable::try_new(Cursor::new(bytes), Default::default()).map_err(zip_error)?;
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
    if zip.len() != 2 || physical.len() != 2 {
        return Err(
            "External bounce package must contain exactly request.json and input.wav".into(),
        );
    }
    zip.validate_header_consistency().map_err(zip_error)?;
    let request: Request =
        serde_json::from_slice(&read_part(&mut zip, "request.json", MAX_MANIFEST)?)
            .map_err(|error| format!("Invalid external bounce manifest: {error}"))?;
    request.validate()?;
    let input = read_part(&mut zip, "input.wav", PLUGIN_BOUNCE_MAX_WAV)?;
    if digest(&input) != request.input_sha256 {
        return Err("External bounce input fails its SHA-256 integrity check".into());
    }
    Ok((request, input))
}

fn read_part(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    maximum: usize,
) -> Result<Vec<u8>, String> {
    let entry = zip.by_name(name).map_err(zip_error)?;
    let size = entry.size();
    if !entry.is_file()
        || entry.is_symlink()
        || entry.encrypted()
        || entry.name_raw() != name.as_bytes()
        || size > maximum as u64
        || !matches!(
            entry.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        )
    {
        return Err(format!("Invalid external bounce package member {name}"));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    entry
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(zip_error)?;
    if bytes.len() as u64 != size {
        return Err(format!("Incomplete external bounce member {name}"));
    }
    Ok(bytes)
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("Invalid external bounce ZIP: {error}")
}
fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn label(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.len() > 120
        || name.chars().any(char::is_control)
        || name.contains(['/', '\\', ':'])
    {
        return Err("Enter an external plug-in name of at most 120 bytes".into());
    }
    Ok(())
}
fn revision_is(current: u64, requested: u64) -> Result<(), String> {
    if current != requested {
        return Err(format!(
            "External bounce expects revision {requested}; current revision is {current}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tests::tone;

    fn fixture() -> (Document, String, Vec<u8>) {
        let doc = Document::from_wav(&tone(2, 48000, 64), "lead").unwrap();
        let track = doc.audio_mix_routes().unwrap()[0].id.clone();
        let packet = doc.export_plugin_bounce(7, &track, 4, 36).unwrap();
        (doc, track, packet)
    }

    fn part(bytes: &[u8], name: &str) -> Vec<u8> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        read_part(&mut zip, name, PLUGIN_BOUNCE_MAX_WAV).unwrap()
    }

    #[test]
    fn plugin_bounce_offline_validates_canonical_finite_exact_length_audio() {
        let (doc, _, packet) = fixture();
        assert!(ReviewedPluginBounce::read(&packet, &doc, 8).is_err());
        let reviewed = ReviewedPluginBounce::read(&packet, &doc, 7).unwrap();
        let (input, rate, frames) = reviewed.audio();
        assert_eq!(input, part(&packet, "input.wav"));
        assert_eq!((rate, frames), (48_000, 32));
        assert!(validate_offline_wav(input, 44_100, frames).is_err());
        assert!(validate_offline_wav(input, rate, frames + 1).is_err());
        let sample_offset = validate_offline_wav(input, rate, frames).unwrap();
        let mut invalid = input.to_vec();
        invalid.push(0);
        assert!(validate_offline_wav(&invalid, rate, frames).is_err());
        invalid.pop();
        for sample in [f32::INFINITY, f32::NAN, 64.01] {
            invalid[sample_offset..sample_offset + 4].copy_from_slice(&sample.to_le_bytes());
            assert!(validate_offline_wav(&invalid, rate, frames).is_err());
        }
    }

    #[test]
    fn audition_window_preserves_exact_stereo_samples_and_bounds() {
        for rate in [44_100, 48_000] {
            let frames = rate * 5 + 17;
            let from = 4_193;
            let start = 731;
            let mut dry = header(Format {
                sample_rate: rate,
                channels: 2,
                frames,
                depth: WavDepth::Float32,
            });
            let offset = dry.len();
            for index in 0..frames {
                let sample = index as f32 / frames as f32;
                dry.extend_from_slice(&sample.to_le_bytes());
                dry.extend_from_slice(&(-sample).to_le_bytes());
            }
            let mut wet = dry.clone();
            // A delayed return has sample history from before the audition window.
            wet.copy_within(offset..offset + (frames as usize - 1) * 8, offset + 8);
            let audition = audition_window(&dry, &wet, rate, frames, start, from, None).unwrap();
            let count = rate * 4;
            let to = from + count;
            assert_eq!(
                audition.report(7),
                json!({
                    "kind":"offline-plugin-bounce-audition",
                    "revision":7,"sample_rate":rate,"channels":2,"frames":count,
                    "from":from,"to":to,"request_frames":frames,
                    "project_start":start+from,"project_end":start+to,
                })
            );
            for (trimmed, full) in [(&audition.dry, &dry), (&audition.processed, &wet)] {
                let header = validate_offline_wav(trimmed, rate, count).unwrap();
                assert_eq!(
                    &trimmed[header..],
                    &full[offset + from as usize * 8..offset + to as usize * 8]
                );
            }
            let terminal =
                audition_window(&dry, &wet, rate, frames, start, frames - 2, None).unwrap();
            assert_eq!((terminal.from, terminal.to), (frames - 2, frames));
            for window in [
                (from, Some(to + 1)),
                (from, Some(from)),
                (frames, None),
                (0, Some(frames + 1)),
            ] {
                assert!(
                    audition_window(&dry, &wet, rate, frames, start, window.0, window.1).is_err()
                );
            }
            assert!(
                audition_window(
                    &dry,
                    &wet[..wet.len() - 8],
                    rate,
                    frames,
                    start,
                    from,
                    Some(from + 1)
                )
                .is_err()
            );
            wet[offset..offset + 4].copy_from_slice(&f32::NAN.to_le_bytes());
            assert!(
                audition_window(&dry, &wet, rate, frames, start, from, Some(from + 1)).is_err()
            );
        }
    }

    #[test]
    fn plugin_bounce_audition_checks_saved_source_before_listening() {
        let (mut doc, _, packet) = fixture();
        let wav = part(&packet, "input.wav");
        let reviewed = ReviewedPluginBounce::read(&packet, &doc, 7).unwrap();
        let audition = reviewed.audition(&wav, 9, Some(17)).unwrap();
        assert_eq!(audition.dry, audition.processed);
        assert_eq!(audition.report(7)["project_start"], 13);
        assert_eq!(audition.report(7)["project_end"], 21);
        doc.edit(&[json!({"op":"set_clip","id":"lead","gain_db":-3})])
            .unwrap();
        assert!(ReviewedPluginBounce::read(&packet, &doc, 7).is_err());
        assert!(ReviewedPluginBounce::read(&packet, &doc, 8).is_err());
    }

    #[test]
    fn plugin_bounce_checks_source_hash_and_rejects_bad_takes() {
        let (doc, track, packet) = fixture();
        let wav = part(&packet, "input.wav");
        let take = PreparedPluginBounce::read(&packet, &wav, "processed", "Local gain", 7).unwrap();
        assert_eq!(take.inspect(&doc, 7).unwrap()["take"]["frames"], 32);
        assert!(take.inspect(&doc, 8).unwrap_err().contains("revision"));
        for wrong in [tone(1, 48000, 32), tone(2, 44100, 32), tone(2, 48000, 31)] {
            assert!(
                PreparedPluginBounce::read(&packet, &wrong, "wet", "Local gain", 7)
                    .err()
                    .unwrap()
                    .contains("stereo")
            );
        }
        assert!(PreparedPluginBounce::read(&packet, &wav, "wet", "/local/gain.clap", 7).is_err());
        assert!(
            doc.export_plugin_bounce(7, &track, 0, MAX_FRAMES + 1)
                .is_err()
        );
        let mut corrupt = wav.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        let mut writer = PackageWriter::new("tampered fixture");
        writer
            .file("request.json", &part(&packet, "request.json"))
            .unwrap();
        writer.file("input.wav", &corrupt).unwrap();
        let changed = writer.finish().unwrap();
        assert!(
            PreparedPluginBounce::read(&changed, &wav, "wet", "Local gain", 7)
                .err()
                .unwrap()
                .contains("SHA-256")
        );
        let mut different = Document::from_wav(&tone(2, 48000, 64), "lead").unwrap();
        different
            .edit(&[json!({"op":"set_clip","id":"lead","gain_db":-3})])
            .unwrap();
        assert!(
            take.inspect(&different, 7)
                .unwrap_err()
                .contains("does not match")
        );
    }
}
