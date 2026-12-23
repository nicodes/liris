use std::collections::BTreeMap;

use super::*;
use crate::episode::{DissolveBlend, ResolvedEpisodeDissolve};

const LEG_LIMIT: u64 = 128 * 1024 * 1024;

pub(crate) struct DissolveChunk<'a> {
    pub dissolve: &'a ResolvedEpisodeDissolve,
    pub clips: &'a [ResolvedEpisodeClip],
    pub clock: RecordingRational,
    pub frames: Range<u32>,
    pub size: [u32; 2],
}

fn frame_bytes([width, height]: [u32; 2]) -> u64 {
    u64::from(width) * u64::from(height) * 3 / 2
}

pub(crate) fn dissolve_chunk_limit(size: [u32; 2]) -> u32 {
    (LEG_LIMIT / frame_bytes(size).max(1)).max(1) as u32
}

pub(crate) fn validate_dissolve_pair<'a>(
    sources: &'a BTreeMap<String, EpisodeSource>,
    dissolve: &ResolvedEpisodeDissolve,
    clips: &[ResolvedEpisodeClip],
    clock: RecordingRational,
) -> Result<&'a EpisodeSource, String> {
    let left = &clips[dissolve.outgoing_index];
    let right = &clips[dissolve.outgoing_index + 1];
    let left_id = &left.clip.source.recording;
    let right_id = &right.clip.source.recording;
    let left_source = sources
        .get(left_id)
        .ok_or("Dissolve outgoing recording is missing")?;
    let right_source = sources
        .get(right_id)
        .ok_or("Dissolve incoming recording is missing")?;
    if left_id != right_id && !left_source.color.compatible_sdr(&right_source.color) {
        return Err("A dissolve between different recordings requires matching tagged SDR color and square pixels".into());
    }
    if dissolve.blend == DissolveBlend::LinearLight
        && !left_source.color.compatible_sdr(&right_source.color)
    {
        return Err("Linear-light dissolve needs matching tagged square-pixel SDR recordings with BT.709 primaries and sRGB or BT.709 transfer. Choose Encoded for compatible untagged footage from one recording, or normalize the inputs first.".into());
    }
    for (clip, source) in [(left, left_source), (right, right_source)] {
        source.verify_dissolve_handle(clip, clock, dissolve.start_frame..dissolve.end_frame)?;
    }
    left_source.color.normalized_tags()?;
    Ok(left_source)
}

impl CodecTools {
    pub(crate) fn render_episode_dissolve(
        &self,
        sources: &mut BTreeMap<String, EpisodeSource>,
        chunk: DissolveChunk<'_>,
        overlay: Option<&Path>,
        output: &Path,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let scratch = Scratch::new()?;
        let length = chunk.frames.end - chunk.frames.start;
        let mut command = self.dissolve_command(sources, &chunk, overlay, &scratch, cancelled)?;
        episode_video_output(&mut command, length, chunk.clock, output);
        let rendered = scratch
            .run(
                &mut command,
                None,
                Some((output, MAX_CHUNK_BYTES)),
                cancelled,
            )
            .and_then(|()| self.verify_video_chunk(output, length, chunk.size))
            .and_then(|()| {
                if cancelled() {
                    Err("Episode dissolve cancelled".into())
                } else {
                    Ok(())
                }
            });
        if rendered.is_err() {
            let _ = fs::remove_file(output);
        }
        rendered
    }

    pub(crate) fn preview_episode_dissolve(
        &self,
        sources: &mut BTreeMap<String, EpisodeSource>,
        chunk: DissolveChunk<'_>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let scratch = Scratch::new()?;
        let output = scratch.path("dissolve.png");
        let mut command = self.dissolve_command(sources, &chunk, None, &scratch, cancelled)?;
        command
            .args([
                "-frames:v",
                "1",
                "-c:v",
                "png",
                "-pix_fmt",
                "rgb24",
                "-threads:v",
                "1",
            ])
            .arg(&output);
        scratch.run(
            &mut command,
            None,
            Some((&output, crate::PNG_IMPORT_MAX_BYTES as u64)),
            cancelled,
        )?;
        super::movie_pixels(&fs::read(output).map_err(io_error)?)
    }

    fn dissolve_command(
        &self,
        sources: &mut BTreeMap<String, EpisodeSource>,
        chunk: &DissolveChunk<'_>,
        overlay: Option<&Path>,
        scratch: &Scratch,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Command, String> {
        let [width, height] = chunk.size;
        let dissolve = chunk.dissolve;
        let length = chunk.frames.end.saturating_sub(chunk.frames.start);
        let expected = frame_bytes(chunk.size)
            .checked_mul(u64::from(length))
            .ok_or("Dissolve decode size overflow")?;
        if length == 0
            || expected == 0
            || expected > LEG_LIMIT
            || chunk.frames.start < dissolve.start_frame
            || chunk.frames.end > dissolve.end_frame
        {
            return Err(
                "Dissolve picture range exceeds its verified interval or decode budget".into(),
            );
        }
        let left = &chunk.clips[dissolve.outgoing_index];
        let right = &chunk.clips[dissolve.outgoing_index + 1];
        let (primaries, transfer) =
            validate_dissolve_pair(sources, dissolve, chunk.clips, chunk.clock)?
                .color
                .normalized_tags()?;
        let paths = [scratch.path("outgoing.yuv"), scratch.path("incoming.yuv")];
        for (clip, path) in [(left, &paths[0]), (right, &paths[1])] {
            let source = sources
                .get_mut(&clip.clip.source.recording)
                .ok_or("Dissolve recording is missing")?;
            self.decode_dissolve_leg(source, clip, chunk, path, scratch, cancelled)?;
        }

        let mut command = self.ffmpeg();
        let size = format!("{width}x{height}");
        let rate = format!("{}/{}", chunk.clock.numerator, chunk.clock.denominator);
        for path in &paths {
            command
                .args([
                    "-protocol_whitelist",
                    "file",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "yuv420p",
                    "-video_size",
                    &size,
                    "-framerate",
                    &rate,
                    "-i",
                ])
                .arg(path);
        }
        let offset = chunk.frames.start - dissolve.start_frame;
        let denominator = dissolve
            .blend
            .denominator(dissolve.end_frame - dissolve.start_frame);
        // FFmpeg numbers blend frames from one. Keep the weight anchored to
        // the program, not the current preview or cache chunk.
        let weight = format!("(N-1+{offset})/{denominator}");
        let mut graph = match dissolve.blend {
            DissolveBlend::Encoded => {
                format!("[0:v][1:v]blend=all_expr='A+(B-A)*{weight}':shortest=1")
            }
            DissolveBlend::LinearLight => linear_blend_graph(transfer, &weight)?,
        };
        graph.push_str(&format!(
            ",setparams=range=limited:colorspace=bt709:color_primaries={primaries}:color_trc={transfer}"
        ));
        if let Some(path) = overlay {
            command
                .args([
                    "-protocol_whitelist",
                    "file",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "rgba",
                    "-video_size",
                    &size,
                    "-framerate",
                    &rate,
                    "-i",
                ])
                .arg(path);
            graph.push_str(&format!(
                "[picture];[2:v]scale={EPISODE_COLOR_SCALE},format=yuva420p,setparams=range=limited:colorspace=bt709[graphics];[picture][graphics]overlay=x=0:y=0:shortest=1:format=yuv420:alpha=straight"
            ));
        }
        graph.push_str("[episode]");
        command.args([
            "-filter_complex_threads",
            "1",
            "-filter_complex",
            &graph,
            "-map",
            "[episode]",
        ]);
        Ok(command)
    }

    fn decode_dissolve_leg(
        &self,
        source: &mut EpisodeSource,
        clip: &ResolvedEpisodeClip,
        chunk: &DissolveChunk<'_>,
        path: &Path,
        scratch: &Scratch,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let [width, height] = chunk.size;
        let length = chunk.frames.end - chunk.frames.start;
        let expected = frame_bytes(chunk.size) * u64::from(length);
        let (target, base) =
            picture_source_phase(clip, chunk.clock, chunk.frames.start, source.origin_us)?;
        let seek = source.seek(target.div_euclid(base))?;
        let phase = video_phase(
            source.saved.time_base,
            chunk.clock,
            speed(clip),
            target,
            base,
        )?;
        let rate = format!("{}/{}", chunk.clock.numerator, chunk.clock.denominator);
        let picture = episode_picture_filter(width, height);
        let filter = format!("{phase},fps=fps={rate}:start_time=0:round=near,{picture}");
        let mut command = self.recording_decoder(seek);
        command
            .args([
                "-map",
                &format!("0:{}", source.saved.video_stream_index),
                "-vf",
                &filter,
                "-frames:v",
                &length.to_string(),
                "-an",
                "-c:v",
                "rawvideo",
                "-threads:v",
                "1",
                "-f",
                "rawvideo",
            ])
            .arg(path);
        scratch.run_with_input(
            &mut command,
            None,
            Some((path, expected)),
            source.input()?,
            cancelled,
        )?;
        source.check()?;
        if fs::metadata(path).map_err(io_error)?.len() != expected {
            return Err("Dissolve source did not decode every picture in its handle".into());
        }
        Ok(())
    }
}

fn linear_blend_graph(transfer: u16, weight: &str) -> Result<String, String> {
    // Work on 16-bit RGB so transfer-curve rounding does not accumulate at
    // the input or at the blend. Source decoding and episode output retain
    // their existing constrained, opaque 8-bit video formats.
    let (decode, encode) = match transfer {
        // IEC 61966-2-1 (sRGB).
        13 => (
            "if(lte(clipval/maxval,0.04045),clipval/maxval/12.92,pow((clipval/maxval+0.055)/1.055,2.4))",
            "if(lte(clipval/maxval,0.0031308),12.92*clipval/maxval,1.055*pow(clipval/maxval,1/2.4)-0.055)",
        ),
        // BT.709 encoding transfer. Its inverse is not display gamma 2.2.
        1 => (
            "if(lt(clipval/maxval,0.081),clipval/maxval/4.5,pow((clipval/maxval+0.099)/1.099,1/0.45))",
            "if(lt(clipval/maxval,0.018),4.5*clipval/maxval,1.099*pow(clipval/maxval,0.45)-0.099)",
        ),
        _ => return Err("Linear-light dissolve cannot apply this color transfer".into()),
    };
    let lut = |expression: &str| {
        let channel = format!("'floor(maxval*{expression}+0.5)'");
        format!("lutrgb=r={channel}:g={channel}:b={channel}")
    };
    let rgb = "scale=flags=bicubic+accurate_rnd+full_chroma_int:in_color_matrix=bt709:in_range=tv:out_range=pc,format=gbrp16le";
    let yuv = "scale=flags=bicubic+accurate_rnd+full_chroma_int:in_range=pc:out_color_matrix=bt709:out_range=tv,format=yuv420p";
    let decode = lut(decode);
    let encode = lut(encode);
    Ok(format!(
        "[0:v]{rgb},{decode}[linear_a];[1:v]{rgb},{decode}[linear_b];[linear_a][linear_b]blend=all_expr='floor(A+(B-A)*{weight}+0.5)':shortest=1,{encode},{yuv}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_dissolve_uses_tagged_transfer_and_exclusive_endpoint_weights() {
        assert_eq!(DissolveBlend::Encoded.denominator(8), 7);
        assert_eq!(DissolveBlend::LinearLight.denominator(8), 8);
        let srgb = linear_blend_graph(13, "(N-1+3)/8").unwrap();
        assert!(srgb.contains("0.04045") && srgb.contains("0.0031308"));
        assert!(srgb.contains("floor(A+(B-A)*(N-1+3)/8+0.5)"));
        let bt709 = linear_blend_graph(1, "(N-1)/8").unwrap();
        assert!(bt709.contains("0.081") && bt709.contains("0.018"));
        assert!(linear_blend_graph(2, "1/2").is_err());
        assert!(linear_blend_graph(16, "1/2").is_err());
    }
}
