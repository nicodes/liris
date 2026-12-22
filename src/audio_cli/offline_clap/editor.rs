//! Reports from explicitly approved embedded native editors.
#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
use {
    base64::{Engine, engine::general_purpose::STANDARD},
    liris::plugin_bounce::{PluginParameter, PluginParameterCatalog},
    serde::{Deserialize, Serialize},
};

use serde_json::{Value, json};

use super::{Format, selection};
use crate::{Result, audio::editor_report::Click, option};

const PLATFORM: &str = "x86-64 GNU/Linux with Bubblewrap, fixed system Xvfb and X11 runtime";
const MAX_WIDTH: u32 = 1024;
const MAX_HEIGHT: u32 = 768;

pub(crate) const REVIEW: &str = "review-clap-editor";
pub(crate) const INTERACT: &str = "interact-clap-editor";

pub(crate) fn describe(interact: bool) -> Value {
    if interact {
        return json!({
            "verb":INTERACT,
            "syntax":"liris audio interact-clap-editor --clap FILE --effect ID --sha256 HEX --execute true --click X,Y --parameter ID",
            "arguments":[],
            "options":[option("clap","local-regular-clap-file",true),option("effect","clap-effect-id",true),
                option("sha256","sha256-hex",true),option("execute","true",true),
                option("click","editor-pixel-x,y",true),option("parameter","clap-parameter-id",true)],
            "examples":["liris audio interact-clap-editor --clap ./gain.clap --effect org.example.gain --sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef --execute true --click 30,20 --parameter 17 > interaction.json"],
            "platform":PLATFORM,
            "result":"Version 1 JSON with two PNGs, changed pixel count and before and after parameter observations. Inspect the JSON in Studio or with inspect-clap-editor-report.",
            "limits":{"width":MAX_WIDTH,"height":MAX_HEIGHT,"worker_seconds":12,"display_start_seconds":3,"snapshot_window_ms":750,"clicks":1},
            "scope":"Delivers one synthetic primary click at zero-based editor-local coordinates to a cooperative embedded X11 window on a disposable private display. The requested visible writable parameter must provide observations at both captures. The plug-in instance is discarded without saving state or processing audio."
        });
    }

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

pub(crate) fn run(args: &[String], interact: bool) -> Result<Value> {
    let mut flags = crate::audio::plugin_bounce::flags(args)?;
    let click = interact
        .then(|| {
            let coordinates = super::required(&mut flags, "--click")?;
            let parameter = super::required(&mut flags, "--parameter")?;
            parse_click(coordinates, parameter)
        })
        .transpose()?;
    let (format, path, effect, digest) = selection(flags)?;
    if format != Format::Clap {
        return Err("Native editor review requires an embedded X11 CLAP effect".into());
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    {
        let cancel = signals::Cancel::listen()?;
        let reply = super::process_cancellable(
            format,
            path,
            digest,
            &effect,
            super::Job::Editor(click),
            &|| cancel.requested(),
        )?;
        if cancel.requested() {
            return Err("Native CLAP editor review cancelled".into());
        }
        let EditorCapture {
            view,
            before,
            after,
        } = unpack(&reply, interact)?;
        let catalog = PluginParameterCatalog {
            version: 1,
            effect: effect.clone(),
            format,
            plugin_sha256: digest.to_owned(),
            parameters: view.parameters,
        };
        catalog.validate()?;
        let parameters = &catalog.parameters;
        crate::audio::editor_report::validate_values(parameters, &view.values)?;
        let observations: Vec<_> = parameters
            .iter()
            .zip(&view.values)
            .map(|(parameter, value)| json!({"parameter":parameter,"current":value}))
            .collect();
        let mut report = json!({
            "version":1,"kind":"clap-editor-review","format":"clap","effect":effect,"plugin_sha256":digest,
            "platform":PLATFORM,"api":"x11","floating":false,
            "image":image(view.width, view.height, before)?,
            "parameters":observations,
            "limitations":["Fresh instance without audio processing or saved plug-in state.",
                "Snapshot only; no pointer/keyboard input, audio device or project edits.",
                "Only self-contained, fixed-size embedded X11 editors. Capture requires one viewable child at the declared dimensions and two matching pixel samples within the capture window."]
        });
        if let (Some(click), Some(values), Some(after)) = (click, view.after_values, after) {
            use crate::audio::editor_report::{changed_pixels, parameter_change, validate_values};
            validate_values(parameters, &values)?;
            let count = changed_pixels(before, after);
            let (prior, current) = parameter_change(
                click,
                (view.width, view.height),
                parameters,
                &view.values,
                &values,
            )?;
            report["kind"] = json!("clap-editor-interaction");
            report["interaction"] = json!({
                "click":click,"image":image(view.width, view.height, after)?,
                "values":values,"changed_pixels":count,"parameter_changed":prior != current,
            });
            report["limitations"] = json!([
                "Fresh instance without audio processing or saved plug-in state.",
                "One synthetic primary click addressed to the same embedded X11 child between stable snapshots.",
                "The plug-in reports its own parameter values. Changes are discarded when the private editor closes."
            ]);
        }
        Ok(report)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
    {
        let _ = (path, effect, digest, click);
        Err(format!(
            "Native CLAP editor review is available only on {PLATFORM}"
        ))
    }
}

pub(super) fn parse_click(coordinates: &str, parameter: &str) -> Result<Click> {
    let bad_coordinates = "--click requires editor-local integer pixels X,Y within 1024×768";
    let (x, y) = coordinates.split_once(',').ok_or(bad_coordinates)?;
    let x = x.parse().map_err(|_| bad_coordinates)?;
    let y = y.parse().map_err(|_| bad_coordinates)?;
    let parameter = parameter
        .parse()
        .ok()
        .filter(|&id| id != u32::MAX)
        .ok_or("--parameter requires a valid CLAP parameter ID")?;
    if x >= MAX_WIDTH || y >= MAX_HEIGHT {
        return Err(bad_coordinates.into());
    }
    Ok(Click { x, y, parameter })
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
fn image(width: u32, height: u32, rgb: &[u8]) -> Result<Value> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(rgb))
        .map_err(|error| error.to_string())?;
    Ok(
        json!({"encoding":"base64","mime":"image/png","width":width,"height":height,"data":STANDARD.encode(png)}),
    )
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) const MAX_METADATA: usize = liris::plugin_bounce::PLUGIN_CATALOG_MAX_BYTES;
#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) fn max_reply(interact: bool) -> usize {
    4 + MAX_METADATA + (MAX_WIDTH * MAX_HEIGHT * 3) as usize * (1 + usize::from(interact))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    pub width: u32,
    pub height: u32,
    pub parameters: Vec<PluginParameter>,
    pub values: Vec<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_values: Option<Vec<Option<f64>>>,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) fn rgb_len(width: u32, height: u32) -> Result<usize> {
    if !(1..=MAX_WIDTH).contains(&width) || !(1..=MAX_HEIGHT).contains(&height) {
        return Err("CLAP editor exceeds the 1024×768 review bounds".into());
    }
    Ok((width * height * 3) as usize)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
struct EditorCapture<'a> {
    view: View,
    before: &'a [u8],
    after: Option<&'a [u8]>,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
fn unpack(reply: &[u8], interact: bool) -> Result<EditorCapture<'_>> {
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
    let len = rgb_len(view.width, view.height)?;
    if view.after_values.is_some() != interact || rgb.len() != len * (1 + usize::from(interact)) {
        return Err("Isolated CLAP editor returned an invalid pixel count".into());
    }
    let (before, after) = rgb.split_at(len);
    Ok(EditorCapture {
        view,
        before,
        after: interact.then_some(after),
    })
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
    fn click_options_bound_coordinates_and_parameter_ids() {
        let click = parse_click("1023,767", "17").unwrap();
        assert_eq!((click.x, click.y, click.parameter), (1023, 767, 17));
        for input in ["1024,0", "0,768", "-1,2", "1,2,3", "0", "0,0.5", "0, 1"] {
            assert!(parse_click(input, "17").is_err(), "{input}");
        }
        for input in ["-1", "4294967295", "1.5", ""] {
            assert!(parse_click("0,0", input).is_err(), "{input}");
        }
    }

    #[test]
    fn verifies_raw_capture_shape_before_png_encoding() {
        let body = br#"{"width":2,"height":1,"parameters":[],"values":[]}"#;
        let mut sample = (body.len() as u32).to_le_bytes().to_vec();
        sample.extend(body);
        assert!(unpack(&sample, false).is_err());
        sample.extend([0, 1, 2, 3, 4, 5]);
        assert_eq!(unpack(&sample, false).unwrap().before, [0, 1, 2, 3, 4, 5]);
        sample[4 + 9] = b'0';
        assert!(unpack(&sample, false).is_err());
        assert!(rgb_len(1025, 1).is_err());
    }
}
