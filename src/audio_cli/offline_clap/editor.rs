//! Public read-only report for an explicitly approved embedded native editor.
#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
use {
    base64::{Engine, engine::general_purpose::STANDARD},
    liris::plugin_bounce::{PluginParameter, PluginParameterCatalog},
    serde::{Deserialize, Serialize},
};

use serde_json::{Value, json};

use super::{Format, selection};
use crate::{Result, option};

const PLATFORM: &str = "x86-64 GNU/Linux with Bubblewrap, fixed system Xvfb and X11 runtime";
const MAX_WIDTH: u32 = 1024;
const MAX_HEIGHT: u32 = 768;

pub(crate) fn describe() -> Value {
    json!({
        "verb":"review-clap-editor",
        "syntax":"liris audio review-clap-editor --clap FILE --effect ID --sha256 HEX --execute true",
        "arguments":[],
        "options":[option("clap","local-regular-clap-file",true),option("effect","clap-effect-id",true),
            option("sha256","sha256-hex",true),option("execute","true",true)],
        "examples":["liris audio review-clap-editor --clap ./gain.clap --effect org.example.gain --sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef --execute true > review.json"],
        "platform":PLATFORM,
        "result":"Version 1 JSON with the opened CLAP effect ID, module digest, embedded X11 editor dimensions, captured PNG (base64) and parameter metadata with optional observed current values.",
        "limits":{"width":MAX_WIDTH,"height":MAX_HEIGHT,"worker_seconds":12,"display_start_seconds":3,"snapshot_window_ms":750},
        "scope":"Opens one self-contained embedded editor on a disposable private display. Review only. No interaction, processing, audio devices, project changes, or editor on the desktop."
    })
}

pub(crate) fn run(args: &[String]) -> Result<Value> {
    let flags = crate::audio::plugin_bounce::flags(args)?;
    let (format, path, effect, digest) = selection(flags)?;
    if format != Format::Clap {
        return Err("Native editor review requires an embedded X11 CLAP effect".into());
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    {
        let cancel = signals::Cancel::listen()?;
        let reply =
            super::process_cancellable(format, path, digest, &effect, super::Job::Editor, &|| {
                cancel.requested()
            })?;
        if cancel.requested() {
            return Err("Native CLAP editor review cancelled".into());
        }
        let (view, rgb) = unpack(&reply)?;
        let catalog = PluginParameterCatalog {
            version: 1,
            effect: effect.clone(),
            format,
            plugin_sha256: digest.to_owned(),
            parameters: view.parameters,
        };
        catalog.validate()?;
        if view.values.len() != catalog.parameters.len()
            || view
                .values
                .iter()
                .zip(&catalog.parameters)
                .any(|(value, parameter)| {
                    value.is_some_and(|value| {
                        !value.is_finite()
                            || !(parameter.minimum..=parameter.maximum).contains(&value)
                    })
                })
        {
            return Err("Isolated CLAP editor returned invalid parameter observations".into());
        }
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, view.width, view.height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .and_then(|mut writer| writer.write_image_data(rgb))
                .map_err(|error| error.to_string())?;
        }
        let observations: Vec<_> = catalog
            .parameters
            .iter()
            .zip(view.values)
            .map(|(parameter, value)| json!({"parameter":parameter,"current":value}))
            .collect();
        Ok(json!({
            "version":1,"kind":"clap-editor-review","format":"clap","effect":effect,"plugin_sha256":digest,
            "platform":PLATFORM,"api":"x11","floating":false,
            "image":{"encoding":"base64","mime":"image/png","width":view.width,"height":view.height,"data":STANDARD.encode(png)},
            "parameters":observations,
            "limitations":["Fresh instance without audio processing or saved plug-in state.",
                "Snapshot only; no pointer/keyboard input, audio device or project edits.",
                "Only self-contained, fixed-size embedded X11 editors. Capture requires one viewable child at the declared dimensions and two matching pixel samples within the capture window."]
        }))
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
    {
        let _ = (path, effect, digest);
        Err(format!(
            "Native CLAP editor review is available only on {PLATFORM}"
        ))
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) const MAX_METADATA: usize = liris::plugin_bounce::PLUGIN_CATALOG_MAX_BYTES;
#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) const MAX_REPLY: usize = 4 + MAX_METADATA + (MAX_WIDTH * MAX_HEIGHT * 3) as usize;

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    pub width: u32,
    pub height: u32,
    pub parameters: Vec<PluginParameter>,
    pub values: Vec<Option<f64>>,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) fn rgb_len(width: u32, height: u32) -> Result<usize> {
    if !(1..=MAX_WIDTH).contains(&width) || !(1..=MAX_HEIGHT).contains(&height) {
        return Err("CLAP editor exceeds the 1024×768 review bounds".into());
    }
    Ok((width * height * 3) as usize)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
fn unpack(reply: &[u8]) -> Result<(View, &[u8])> {
    let count = reply
        .get(..4)
        .map(|length| u32::from_le_bytes(length.try_into().unwrap()) as usize)
        .filter(|&count| count <= MAX_METADATA)
        .ok_or("Invalid isolated CLAP editor response length")?;
    let metadata = reply
        .get(4..4 + count)
        .ok_or("Truncated CLAP editor metadata")?;
    let view: View = serde_json::from_slice(metadata)
        .map_err(|error| format!("Invalid CLAP editor metadata: {error}"))?;
    let rgb = &reply[4 + count..];
    if rgb.len() != rgb_len(view.width, view.height)? {
        return Err("Isolated CLAP editor returned an invalid pixel count".into());
    }
    Ok((view, rgb))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
mod signals {
    use crate::Result;
    use std::{
        io,
        mem::MaybeUninit,
        sync::atomic::{AtomicBool, Ordering},
    };

    static REQUESTED: AtomicBool = AtomicBool::new(false);

    extern "C" fn request(_: libc::c_int) {
        REQUESTED.store(true, Ordering::Relaxed);
    }

    pub(super) struct Cancel {
        saved: Vec<(libc::c_int, libc::sigaction)>,
    }

    impl Cancel {
        pub(super) fn listen() -> Result<Self> {
            REQUESTED.store(false, Ordering::Relaxed);
            let mut guard = Self {
                saved: Vec::with_capacity(2),
            };
            for signal in [libc::SIGINT, libc::SIGTERM] {
                let mut previous = MaybeUninit::uninit();
                let mut handler: libc::sigaction = unsafe { std::mem::zeroed() };
                handler.sa_sigaction = request as *const () as usize;
                if unsafe { libc::sigaction(signal, &handler, previous.as_mut_ptr()) } != 0 {
                    return Err(format!(
                        "Cannot set up native editor cancellation: {}",
                        io::Error::last_os_error()
                    ));
                }
                guard
                    .saved
                    .push((signal, unsafe { previous.assume_init() }));
            }
            Ok(guard)
        }

        pub(super) fn requested(&self) -> bool {
            REQUESTED.load(Ordering::Relaxed)
        }
    }

    impl Drop for Cancel {
        fn drop(&mut self) {
            for (signal, handler) in &self.saved {
                unsafe { libc::sigaction(*signal, handler, std::ptr::null_mut()) };
            }
        }
    }
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
mod tests {
    use super::*;

    #[test]
    fn verifies_raw_capture_shape_before_png_encoding() {
        let body = br#"{"width":2,"height":1,"parameters":[],"values":[]}"#;
        let mut sample = (body.len() as u32).to_le_bytes().to_vec();
        sample.extend(body);
        assert!(unpack(&sample).is_err());
        sample.extend([0, 1, 2, 3, 4, 5]);
        assert_eq!(unpack(&sample).unwrap().1, [0, 1, 2, 3, 4, 5]);
        sample[4 + 9] = b'0';
        assert!(unpack(&sample).is_err());
        assert!(rgb_len(1025, 1).is_err());
    }
}
