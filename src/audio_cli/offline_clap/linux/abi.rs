//! CLAP 1.x ABI subset used by the isolated, single-threaded offline worker.
use std::{
    ffi::{CStr, c_char, c_void},
    ptr::{NonNull, null, null_mut},
};

use crate::Result;

const BLOCK: usize = 1024;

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
struct Latency {
    get: Option<unsafe extern "C" fn(*const Plugin) -> u32>,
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

pub(super) fn process(effect: &CStr, rate: u32, samples: &mut [u8]) -> Result<()> {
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
    let result = render_effect(factory, effect, rate, samples);
    unsafe { deinit() };
    result
}

fn render_effect(
    get_factory: unsafe extern "C" fn(*const c_char) -> *const c_void,
    effect: &CStr,
    rate: u32,
    samples: &mut [u8],
) -> Result<()> {
    extern "C" fn extension(_: *const Host, _: *const c_char) -> *const c_void {
        null()
    }
    extern "C" fn noop(_: *const Host) {}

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
        data: null_mut(),
        name: c"Liris Offline".as_ptr(),
        vendor: c"Liris".as_ptr(),
        url: c"".as_ptr(),
        host_version: c"0.1".as_ptr(),
        extension,
        request_restart: noop,
        request_process: noop,
        request_callback: noop,
    };
    let create = factory
        .create
        .ok_or("CLAP factory is missing create_plugin")?;
    let plug_in = unsafe { create(factory, &host, effect.as_ptr()).as_ref() }
        .ok_or("CLAP factory could not create the selected effect ID")?;
    let destroy = plug_in.destroy.ok_or("CLAP effect is missing destroy")?;
    let result = activate(plug_in, effect, rate, samples);
    unsafe { destroy(plug_in) };
    result
}

fn activate(plugin: &Plugin, effect: &CStr, rate: u32, samples: &mut [u8]) -> Result<()> {
    let descriptor =
        unsafe { plugin.descriptor.as_ref() }.ok_or("CLAP effect has no descriptor")?;
    if descriptor.version.major != 1 || !text_is(descriptor.id, effect) || !is_effect(descriptor) {
        return Err("Selected CLAP ID must describe a CLAP 1.x audio effect".into());
    }
    let init = plugin.init.ok_or("CLAP effect is missing init")?;
    let activate = plugin.activate.ok_or("CLAP effect is missing activate")?;
    let deactivate = plugin
        .deactivate
        .ok_or("CLAP effect is missing deactivate")?;
    let extension = plugin
        .extension
        .ok_or("CLAP effect is missing get_extension")?;
    if !unsafe { init(plugin) } {
        return Err("CLAP effect rejected initialization".into());
    }
    let ports = unsafe {
        extension(plugin, c"clap.audio-ports".as_ptr())
            .cast::<Ports>()
            .as_ref()
    }
    .ok_or("CLAP effect must declare audio ports")?;
    check_ports(plugin, ports)?;
    if !unsafe { activate(plugin, f64::from(rate), 1, BLOCK as u32) } {
        return Err("CLAP effect rejected the offline sample rate or block range".into());
    }
    let result = (|| {
        let latency = unsafe {
            extension(plugin, c"clap.latency".as_ptr())
                .cast::<Latency>()
                .as_ref()
        };
        check_latency(plugin, latency)?;
        render(plugin, samples)?;
        check_latency(plugin, latency)
    })();
    unsafe { deactivate(plugin) };
    result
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

fn check_latency(plugin: &Plugin, latency: Option<&Latency>) -> Result<()> {
    if let Some(latency) = latency {
        let get = latency.get.ok_or("CLAP latency extension is missing get")?;
        if unsafe { get(plugin) } != 0 {
            return Err("CLAP effects reporting nonzero latency are unsupported".into());
        }
    }
    Ok(())
}

fn render(plugin: &Plugin, samples: &mut [u8]) -> Result<()> {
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
    let result = render_blocks(plugin, process, samples);
    unsafe { stop(plugin) };
    result
}

fn render_blocks(
    plugin: &Plugin,
    process: unsafe extern "C" fn(*const Plugin, *const Process) -> i32,
    samples: &mut [u8],
) -> Result<()> {
    extern "C" fn no_events(_: *const InputEvents) -> u32 {
        0
    }
    extern "C" fn no_event(_: *const InputEvents, _: u32) -> *const c_void {
        null()
    }
    extern "C" fn discard(_: *const OutputEvents, _: *const c_void) -> bool {
        false
    }
    let input_events = InputEvents {
        context: null_mut(),
        size: no_events,
        get: no_event,
    };
    let output_events = OutputEvents {
        context: null_mut(),
        push: discard,
    };
    let mut dry = [[0.0_f32; BLOCK]; 2];
    let mut wet = [[0.0_f32; BLOCK]; 2];
    for (index, block) in samples.chunks_mut(BLOCK * 8).enumerate() {
        let frames = block.len() / 8;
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
            steady_time: (index * BLOCK) as i64,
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
