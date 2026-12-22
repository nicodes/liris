//! CLAP 1.x ABI subset used by the isolated, single-threaded offline worker.

mod editor;
pub(super) use editor::EditorCapture;
use std::{
    collections::BTreeMap,
    ffi::{CStr, c_char, c_void},
    ptr::{NonNull, null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
};

use liris::plugin_bounce::{AutomationPoint, PLUGIN_PARAM_MAX_COUNT, PluginParameter};

use super::{
    Task, metadata_text,
    stream::{self, BLOCK},
};

use crate::Result;

#[repr(C)]
#[derive(Clone, Copy)]
struct Version {
    major: u32,
    minor: u32,
    revision: u32,
}

#[repr(C)]
struct Entry {
    version: Version,
    init: Option<unsafe extern "C" fn(*const c_char) -> bool>,
    deinit: Option<unsafe extern "C" fn()>,
    factory: Option<unsafe extern "C" fn(*const c_char) -> *const c_void>,
}

#[repr(C)]
struct Factory {
    count: Option<unsafe extern "C" fn(*const Factory) -> u32>,
    descriptor: Option<unsafe extern "C" fn(*const Factory, u32) -> *const Descriptor>,
    create:
        Option<unsafe extern "C" fn(*const Factory, *const Host, *const c_char) -> *const Plugin>,
}

#[repr(C)]
struct Descriptor {
    version: Version,
    id: *const c_char,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    manual_url: *const c_char,
    support_url: *const c_char,
    plug_in_version: *const c_char,
    description: *const c_char,
    features: *const *const c_char,
}

#[repr(C)]
struct Host {
    version: Version,
    data: *mut c_void,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    host_version: *const c_char,
    extension: extern "C" fn(*const Host, *const c_char) -> *const c_void,
    request_restart: extern "C" fn(*const Host),
    request_process: extern "C" fn(*const Host),
    request_callback: extern "C" fn(*const Host),
}

#[repr(C)]
struct Plugin {
    descriptor: *const Descriptor,
    data: *mut c_void,
    init: Option<unsafe extern "C" fn(*const Plugin) -> bool>,
    destroy: Option<unsafe extern "C" fn(*const Plugin)>,
    activate: Option<unsafe extern "C" fn(*const Plugin, f64, u32, u32) -> bool>,
    deactivate: Option<unsafe extern "C" fn(*const Plugin)>,
    start: Option<unsafe extern "C" fn(*const Plugin) -> bool>,
    stop: Option<unsafe extern "C" fn(*const Plugin)>,
    reset: Option<unsafe extern "C" fn(*const Plugin)>,
    process: Option<unsafe extern "C" fn(*const Plugin, *const Process) -> i32>,
    extension: Option<unsafe extern "C" fn(*const Plugin, *const c_char) -> *const c_void>,
    on_main_thread: Option<unsafe extern "C" fn(*const Plugin)>,
}

#[repr(C)]
struct Ports {
    count: Option<unsafe extern "C" fn(*const Plugin, bool) -> u32>,
    get: Option<unsafe extern "C" fn(*const Plugin, u32, bool, *mut PortInfo) -> bool>,
}

#[repr(C)]
struct PortInfo {
    id: u32,
    name: [c_char; 256],
    flags: u32,
    channels: u32,
    port_type: *const c_char,
    in_place_pair: u32,
}

#[repr(C)]
struct DelayReport {
    get: Option<unsafe extern "C" fn(*const Plugin) -> u32>,
}

#[repr(C)]
struct Params {
    count: Option<unsafe extern "C" fn(*const Plugin) -> u32>,
    get_info: Option<unsafe extern "C" fn(*const Plugin, u32, *mut ParamInfo) -> bool>,
}

#[repr(C)]
struct ParamInfo {
    id: u32,
    flags: u32,
    cookie: *mut c_void,
    name: [c_char; 256],
    module: [c_char; 1024],
    min: f64,
    max: f64,
    default: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventHeader {
    size: u32,
    time: u32,
    space: u16,
    kind: u16,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ParamValue {
    header: EventHeader,
    id: u32,
    cookie: *mut c_void,
    note: i32,
    port: i16,
    channel: i16,
    key: i16,
    value: f64,
}

#[repr(C)]
struct Buffer {
    data32: *mut *mut f32,
    data64: *mut *mut f64,
    channels: u32,
    latency: u32,
    constant_mask: u64,
}

#[repr(C)]
struct Process {
    steady_time: i64,
    frames: u32,
    transport: *const c_void,
    input: *const Buffer,
    output: *mut Buffer,
    inputs: u32,
    outputs: u32,
    input_events: *const InputEvents,
    output_events: *const OutputEvents,
}

#[repr(C)]
struct InputEvents {
    context: *mut c_void,
    size: extern "C" fn(*const InputEvents) -> u32,
    get: extern "C" fn(*const InputEvents, u32) -> *const c_void,
}

#[repr(C)]
struct OutputEvents {
    context: *mut c_void,
    push: extern "C" fn(*const OutputEvents, *const c_void) -> bool,
}

struct Module(NonNull<c_void>);

impl Drop for Module {
    fn drop(&mut self) {
        // The module remains loaded until all CLAP callbacks and cleanup return.
        unsafe { libc::dlclose(self.0.as_ptr()) };
    }
}

pub(super) fn process(effect: &CStr, rate: u32, task: Task<'_>) -> Result<Vec<PluginParameter>> {
    // Only the private worker can reach this call, after verifying its sandbox
    // and setting resource limits. The path is an immutable, digest-pinned mount.
    let module = Module(
        NonNull::new(unsafe {
            libc::dlopen(c"/plugin.clap".as_ptr(), libc::RTLD_LOCAL | libc::RTLD_NOW)
        })
        .ok_or("Expected a loadable CLAP library with the supported runtime dependencies")?,
    );
    let entry = unsafe {
        libc::dlsym(module.0.as_ptr(), c"clap_entry".as_ptr())
            .cast::<Entry>()
            .as_ref()
    }
    .ok_or("CLAP library has no clap_entry symbol")?;
    if entry.version.major != 1 {
        return Err("The worker supports the CLAP 1.x ABI".into());
    }
    let init = entry.init.ok_or("CLAP entry is missing init")?;
    let deinit = entry.deinit.ok_or("CLAP entry is missing deinit")?;
    let factory = entry.factory.ok_or("CLAP entry is missing get_factory")?;
    if !unsafe { init(c"/plugin.clap".as_ptr()) } {
        return Err("CLAP library rejected initialization".into());
    }
    let result = render_effect(factory, effect, rate, task);
    unsafe { deinit() };
    result
}

fn render_effect(
    get_factory: unsafe extern "C" fn(*const c_char) -> *const c_void,
    effect: &CStr,
    rate: u32,
    task: Task<'_>,
) -> Result<Vec<PluginParameter>> {
    extern "C" fn extension(_: *const Host, _: *const c_char) -> *const c_void {
        null()
    }
    extern "C" fn noop(_: *const Host) {}
    extern "C" fn unsupported_request(host: *const Host) {
        // The worker-owned host data stays alive for the plugin's entire lifetime.
        if let Some(requested) = unsafe {
            host.as_ref()
                .and_then(|host| host.data.cast::<AtomicBool>().as_ref())
        } {
            requested.store(true, Ordering::Relaxed);
        }
    }
    let stream_request = AtomicBool::new(false);
    let viewing = matches!(&task, Task::Editor { .. });
    let streaming = matches!(task, Task::Stream { .. });

    let factory = unsafe {
        get_factory(c"clap.plugin-factory".as_ptr())
            .cast::<Factory>()
            .as_ref()
    }
    .ok_or("CLAP library has no plug-in factory")?;
    let host = Host {
        version: Version {
            major: 1,
            minor: 2,
            revision: 0,
        },
        data: if streaming || viewing {
            std::ptr::from_ref(&stream_request).cast_mut().cast()
        } else {
            null_mut()
        },
        name: c"Liris Offline".as_ptr(),
        vendor: c"Liris".as_ptr(),
        url: c"".as_ptr(),
        host_version: c"0.1".as_ptr(),
        extension,
        request_restart: if viewing { noop } else { unsupported_request },
        request_process: noop,
        request_callback: unsupported_request,
    };
    let create = factory
        .create
        .ok_or("CLAP factory is missing create_plugin")?;
    let plug_in = unsafe { create(factory, &host, effect.as_ptr()).as_ref() }
        .ok_or("CLAP factory could not create the selected effect ID")?;
    let destroy = plug_in.destroy.ok_or("CLAP effect is missing destroy")?;
    let result = activate(plug_in, effect, rate, task, &stream_request);
    unsafe { destroy(plug_in) };
    result
}

fn activate(
    plugin: &Plugin,
    effect: &CStr,
    rate: u32,
    task: Task<'_>,
    stream_request: &AtomicBool,
) -> Result<Vec<PluginParameter>> {
    let descriptor =
        unsafe { plugin.descriptor.as_ref() }.ok_or("CLAP effect has no descriptor")?;
    if descriptor.version.major != 1 || !text_is(descriptor.id, effect) || !is_effect(descriptor) {
        return Err("Selected CLAP ID must describe a CLAP 1.x audio effect".into());
    }
    let init = plugin.init.ok_or("CLAP effect is missing init")?;
    let extension = plugin
        .extension
        .ok_or("CLAP effect is missing get_extension")?;
    if !unsafe { init(plugin) } {
        return Err("CLAP effect rejected initialization".into());
    }
    if let Task::Editor { click, output } = task {
        *output = Some(editor::capture(plugin, extension, stream_request, click)?);
        return Ok(Vec::new());
    }
    let ports = unsafe {
        extension(plugin, c"clap.audio-ports".as_ptr())
            .cast::<Ports>()
            .as_ref()
    }
    .ok_or("CLAP effect must declare audio ports")?;
    check_ports(plugin, ports)?;
    let points = match &task {
        Task::Parameters => {
            return Ok(parameter_info_map(plugin, extension)?
                .values()
                .map(parameter_report)
                .collect());
        }
        Task::Render { points, .. } | Task::Stream { points, .. } => *points,
        Task::Editor { .. } => unreachable!("editor review returns before activation"),
    };
    let activate = plugin.activate.ok_or("CLAP effect is missing activate")?;
    let deactivate = plugin
        .deactivate
        .ok_or("CLAP effect is missing deactivate")?;
    let events = automation_events(plugin, extension, points)?;
    if !unsafe { activate(plugin, f64::from(rate), 1, BLOCK as u32) } {
        return Err("CLAP effect rejected the offline sample rate or block range".into());
    }
    let result = (|| {
        let latency = unsafe {
            extension(plugin, c"clap.latency".as_ptr())
                .cast::<DelayReport>()
                .as_ref()
        };
        match task {
            Task::Render { samples, .. } => {
                check_latency(plugin, latency)?;
                with_processing(plugin, |process| {
                    render_blocks(plugin, process, samples, &events)
                })?;
                check_latency(plugin, latency)
            }
            Task::Stream { frames, .. } => {
                let latency =
                    latency.ok_or("CLAP streaming requires an explicit clap.latency report")?;
                let tail = unsafe {
                    extension(plugin, c"clap.tail".as_ptr())
                        .cast::<DelayReport>()
                        .as_ref()
                }
                .ok_or("CLAP streaming requires an explicit clap.tail report")?;
                let check = || -> Result<()> {
                    check_latency(plugin, Some(latency))?;
                    let get = tail.get.ok_or("CLAP tail extension is missing get")?;
                    if unsafe { get(plugin) } != 0 {
                        return Err("CLAP effects reporting a nonzero tail cannot stream".into());
                    }
                    if stream_request.load(Ordering::Relaxed) {
                        return Err(
                            "CLAP streaming does not support restart or host callback requests"
                                .into(),
                        );
                    }
                    Ok(())
                };
                check()?;
                with_processing(plugin, |process| {
                    check()?;
                    let mut pending = events.as_slice();
                    stream::worker_blocks("CLAP", frames, |start, block| {
                        let (current, remaining) = events_for_block(pending, start, block);
                        pending = remaining;
                        render_block(plugin, process, block, current, start)?;
                        check()
                    })
                })?;
                check()
            }
            Task::Parameters | Task::Editor { .. } => {
                unreachable!("review returns before activation")
            }
        }
    })();
    unsafe { deactivate(plugin) };
    result.map(|()| Vec::new())
}

fn text_is(ptr: *const c_char, expected: &CStr) -> bool {
    !ptr.is_null()
        && unsafe { libc::strncmp(ptr, expected.as_ptr(), expected.to_bytes_with_nul().len()) } == 0
}

fn is_effect(descriptor: &Descriptor) -> bool {
    if descriptor.features.is_null() {
        return false;
    }
    for index in 0..32 {
        let feature = unsafe { *descriptor.features.add(index) };
        if feature.is_null() {
            break;
        }
        if text_is(feature, c"audio-effect") {
            return true;
        }
    }
    false
}

fn check_ports(plugin: &Plugin, ports: &Ports) -> Result<()> {
    let count = ports.count.ok_or("CLAP audio ports are missing count")?;
    let get = ports.get.ok_or("CLAP audio ports are missing get")?;
    for input in [true, false] {
        if unsafe { count(plugin, input) } != 1 {
            return Err("CLAP effect must have exactly one stereo input and output".into());
        }
        let mut info = std::mem::MaybeUninit::<PortInfo>::zeroed();
        if !unsafe { get(plugin, 0, input, info.as_mut_ptr()) }
            || unsafe { info.assume_init() }.channels != 2
        {
            return Err("CLAP effect must have exactly one stereo input and output".into());
        }
    }
    Ok(())
}

fn check_latency(plugin: &Plugin, latency: Option<&DelayReport>) -> Result<()> {
    if let Some(latency) = latency {
        let get = latency.get.ok_or("CLAP latency extension is missing get")?;
        if unsafe { get(plugin) } != 0 {
            return Err("CLAP effects reporting nonzero latency are unsupported".into());
        }
    }
    Ok(())
}

fn parameter_info_map(
    plugin: &Plugin,
    extension: unsafe extern "C" fn(*const Plugin, *const c_char) -> *const c_void,
) -> Result<BTreeMap<u32, ParamInfo>> {
    let Some(params) = (unsafe {
        extension(plugin, c"clap.params".as_ptr())
            .cast::<Params>()
            .as_ref()
    }) else {
        return Ok(BTreeMap::new());
    };
    let count = params.count.ok_or("CLAP parameters are missing count")?;
    let get_info = params
        .get_info
        .ok_or("CLAP parameters are missing get_info")?;
    let count = unsafe { count(plugin) };
    if count as usize > PLUGIN_PARAM_MAX_COUNT {
        return Err("CLAP declares more than 4096 parameters".into());
    }
    let mut metadata = BTreeMap::new();
    for index in 0..count {
        let mut info = std::mem::MaybeUninit::<ParamInfo>::zeroed();
        if !unsafe { get_info(plugin, index, info.as_mut_ptr()) } {
            return Err("CLAP could not report parameter metadata".into());
        }
        let info = unsafe { info.assume_init() };
        if metadata.insert(info.id, info).is_some() {
            return Err("CLAP returned duplicate parameter IDs".into());
        }
    }
    Ok(metadata)
}

fn parameter_report(info: &ParamInfo) -> PluginParameter {
    fn text(input: &[c_char], maximum: usize) -> String {
        let bytes: Vec<_> = input
            .iter()
            .take_while(|byte| **byte != 0)
            .map(|byte| *byte as u8)
            .collect();
        metadata_text(String::from_utf8_lossy(&bytes).chars(), maximum)
    }
    PluginParameter {
        id: info.id,
        name: text(&info.name, 160),
        unit: String::new(),
        module: text(&info.module, 160),
        minimum: info.min,
        maximum: info.max,
        default: info.default,
        step: (info.flags & ((1 << 0) | (1 << 16)) != 0).then_some(1.0),
        automatable: info.flags & (1 << 5) != 0,
        read_only: info.flags & (1 << 3) != 0,
        hidden: info.flags & (1 << 2) != 0,
        bypass: info.flags & (1 << 4) != 0,
        native_flags: info.flags,
    }
}

fn automation_events(
    plugin: &Plugin,
    extension: unsafe extern "C" fn(*const Plugin, *const c_char) -> *const c_void,
    points: &[AutomationPoint],
) -> Result<Vec<ParamValue>> {
    if points.is_empty() {
        return Ok(Vec::new());
    }
    let metadata = parameter_info_map(plugin, extension)?;
    points
        .iter()
        .map(|point| {
            // CLAP_PARAM_IS_AUTOMATABLE, IS_READONLY, IS_STEPPED, and IS_ENUM.
            let info = metadata
                .get(&point.parameter)
                .ok_or_else(|| format!("Unknown CLAP parameter {}", point.parameter))?;
            if info.flags & (1 << 5) == 0
                || info.flags & (1 << 3) != 0
                || !(info.min.is_finite()
                    && info.max.is_finite()
                    && (info.min..=info.max).contains(&point.value))
                || (info.flags & ((1 << 0) | (1 << 16)) != 0 && point.value.fract() != 0.0)
            {
                return Err(format!(
                    "CLAP parameter {} does not accept automation value {}",
                    point.parameter, point.value
                ));
            }
            Ok(ParamValue {
                header: EventHeader {
                    size: std::mem::size_of::<ParamValue>() as u32,
                    time: point.sample,
                    space: 0,
                    kind: 5,
                    flags: 0,
                },
                id: point.parameter,
                cookie: info.cookie,
                note: -1,
                port: -1,
                channel: -1,
                key: -1,
                value: point.value,
            })
        })
        .collect()
}

type ProcessFn = unsafe extern "C" fn(*const Plugin, *const Process) -> i32;

fn with_processing(plugin: &Plugin, run: impl FnOnce(ProcessFn) -> Result<()>) -> Result<()> {
    let process = plugin.process.ok_or("CLAP effect is missing process")?;
    let start = plugin
        .start
        .ok_or("CLAP effect is missing start_processing")?;
    let stop = plugin
        .stop
        .ok_or("CLAP effect is missing stop_processing")?;
    if !unsafe { start(plugin) } {
        return Err("CLAP effect could not start offline processing".into());
    }
    let result = run(process);
    unsafe { stop(plugin) };
    result
}

fn render_blocks(
    plugin: &Plugin,
    process: ProcessFn,
    samples: &mut [u8],
    mut events: &[ParamValue],
) -> Result<()> {
    for (index, block) in samples.chunks_mut(BLOCK * 8).enumerate() {
        let start = (index * BLOCK) as u32;
        let (current, remaining) = events_for_block(events, start, block);
        events = remaining;
        render_block(plugin, process, block, current, start)?;
    }
    Ok(())
}

fn events_for_block<'a>(
    events: &'a [ParamValue],
    start: u32,
    pcm: &[u8],
) -> (&'a [ParamValue], &'a [ParamValue]) {
    let end = start + (pcm.len() / 8) as u32;
    events.split_at(events.partition_point(|event| event.header.time < end))
}

fn render_block(
    plugin: &Plugin,
    process: ProcessFn,
    block: &mut [u8],
    events: &[ParamValue],
    start: u32,
) -> Result<()> {
    extern "C" fn event_count(list: *const InputEvents) -> u32 {
        let block = unsafe { &*(*list).context.cast::<&[ParamValue]>() };
        block.len() as u32
    }
    extern "C" fn get_event(list: *const InputEvents, index: u32) -> *const c_void {
        let block = unsafe { &*(*list).context.cast::<&[ParamValue]>() };
        block
            .get(index as usize)
            .map_or(null(), |event| std::ptr::from_ref(event).cast())
    }
    extern "C" fn discard(_: *const OutputEvents, _: *const c_void) -> bool {
        false
    }
    let output_events = OutputEvents {
        context: null_mut(),
        push: discard,
    };
    let mut dry = [[0.0_f32; BLOCK]; 2];
    let mut wet = [[0.0_f32; BLOCK]; 2];
    let frames = block.len() / 8;
    let block_events: Vec<_> = events
        .iter()
        .map(|event| ParamValue {
            header: EventHeader {
                time: event.header.time - start,
                ..event.header
            },
            ..*event
        })
        .collect();
    let block_events = block_events.as_slice();
    let input_events = InputEvents {
        context: std::ptr::from_ref(&block_events).cast_mut().cast(),
        size: event_count,
        get: get_event,
    };
    for (frame, stereo) in block.chunks_exact(8).enumerate() {
        dry[0][frame] = f32::from_le_bytes(stereo[..4].try_into().expect("float sample"));
        dry[1][frame] = f32::from_le_bytes(stereo[4..].try_into().expect("float sample"));
    }
    let mut input_buffers = dry.each_mut().map(|channel| channel.as_mut_ptr());
    let mut output_buffers = wet.each_mut().map(|channel| {
        channel[..frames].fill(f32::NAN);
        channel.as_mut_ptr()
    });
    let input = stereo_buffer(&mut input_buffers);
    let mut output = stereo_buffer(&mut output_buffers);
    let job = Process {
        steady_time: i64::from(start),
        frames: frames as u32,
        transport: null(),
        input: &input,
        output: &mut output,
        inputs: 1,
        outputs: 1,
        input_events: &input_events,
        output_events: &output_events,
    };
    if !matches!(unsafe { process(plugin, &job) }, 1..=4) {
        return Err("CLAP effect returned a processing error".into());
    }
    for (frame, stereo) in block.chunks_exact_mut(8).enumerate() {
        let [left, right] = [wet[0][frame], wet[1][frame]];
        if !left.is_finite() || !right.is_finite() {
            return Err("CLAP effect returned incomplete or non-finite audio".into());
        }
        stereo[..4].copy_from_slice(&left.to_le_bytes());
        stereo[4..].copy_from_slice(&right.to_le_bytes());
    }
    Ok(())
}

fn stereo_buffer(data: &mut [*mut f32; 2]) -> Buffer {
    Buffer {
        data32: data.as_mut_ptr(),
        data64: null_mut(),
        channels: 2,
        latency: 0,
        constant_mask: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn parameter_count(_: *const Plugin) -> u32 {
        1
    }

    unsafe extern "C" fn parameter_info(
        _: *const Plugin,
        index: u32,
        info: *mut ParamInfo,
    ) -> bool {
        if index != 0 {
            return false;
        }
        unsafe {
            info.write(ParamInfo {
                id: 7,
                flags: 1 << 5,
                cookie: null_mut(),
                name: [0; 256],
                module: [0; 1024],
                min: 0.0,
                max: 2.0,
                default: 1.0,
            });
        }
        true
    }

    static PARAMS: Params = Params {
        count: Some(parameter_count),
        get_info: Some(parameter_info),
    };

    unsafe extern "C" fn extension(_: *const Plugin, name: *const c_char) -> *const c_void {
        if text_is(name, c"clap.params") {
            std::ptr::from_ref(&PARAMS).cast()
        } else {
            null()
        }
    }

    unsafe extern "C" fn gain(plugin: *const Plugin, process: *const Process) -> i32 {
        unsafe {
            let gain = &mut *(*plugin).data.cast::<f32>();
            let process = &*process;
            let events = &*process.input_events;
            let count = (events.size)(events);
            let mut index = 0;
            for frame in 0..process.frames {
                while index < count {
                    let event = &*(events.get)(events, index).cast::<ParamValue>();
                    if event.header.time > frame {
                        break;
                    }
                    if event.id != 7
                        || event.header.kind != 5
                        || event.header.space != 0
                        || event.header.time != frame
                        || event.note != -1
                        || event.port != -1
                        || event.channel != -1
                        || event.key != -1
                    {
                        return 0;
                    }
                    *gain = event.value as f32;
                    index += 1;
                }
                for channel in 0..2 {
                    let dry = *(*process.input).data32.add(channel);
                    let wet = *(*process.output).data32.add(channel);
                    *wet.add(frame as usize) = *dry.add(frame as usize) * *gain;
                }
            }
            if index == count && (events.get)(events, count).is_null() {
                1
            } else {
                0
            }
        }
    }

    #[test]
    fn clap_automation_events_use_block_relative_offsets_and_validate_metadata() {
        let mut current_gain = 1.0_f32;
        let plugin = Plugin {
            descriptor: null(),
            data: std::ptr::from_mut(&mut current_gain).cast(),
            init: None,
            destroy: None,
            activate: None,
            deactivate: None,
            start: None,
            stop: None,
            reset: None,
            process: Some(gain),
            extension: Some(extension),
            on_main_thread: None,
        };
        let mut points = [
            AutomationPoint {
                sample: 5,
                parameter: 7,
                value: 0.5,
            },
            AutomationPoint {
                sample: 1023,
                parameter: 7,
                value: 1.5,
            },
            AutomationPoint {
                sample: 1024,
                parameter: 7,
                value: 0.25,
            },
            AutomationPoint {
                sample: 1029,
                parameter: 7,
                value: 2.0,
            },
        ];
        let events = automation_events(&plugin, extension, &points).unwrap();
        let mut samples = 0.25_f32.to_le_bytes().repeat(1030 * 2);
        render_blocks(&plugin, gain, &mut samples, &events).unwrap();
        for (sample, stereo) in samples.chunks_exact(8).enumerate() {
            let gain = match sample {
                0..5 => 1.0,
                5..1023 => 0.5,
                1023 => 1.5,
                1024..1029 => 0.25,
                _ => 2.0,
            };
            let expected = (0.25_f32 * gain).to_le_bytes();
            assert_eq!(stereo[..4], expected, "left sample {sample}");
            assert_eq!(stereo[4..], expected, "right sample {sample}");
        }
        points[0].value = 2.01;
        assert!(
            automation_events(&plugin, extension, &points)
                .err()
                .unwrap()
                .contains("does not accept")
        );
        points[0].parameter = 8;
        assert!(
            automation_events(&plugin, extension, &points)
                .err()
                .unwrap()
                .contains("Unknown CLAP parameter 8")
        );
    }
}
