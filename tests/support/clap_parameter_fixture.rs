//! Original freestanding CLAP fixture for parameter discovery and bounded DSP.
#![no_std]

use core::{
    arch::asm,
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
    sync::atomic::{AtomicPtr, AtomicU32, Ordering},
};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { asm!("ud2", options(noreturn)) }
}

#[repr(C)]
struct Version(u32, u32, u32);

#[repr(C)]
struct Descriptor {
    version: Version,
    id: *const c_char,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    manual: *const c_char,
    support: *const c_char,
    release: *const c_char,
    description: *const c_char,
    features: &'static Features,
}

unsafe impl Sync for Descriptor {}

#[repr(transparent)]
struct Features([*const c_char; 2]);
unsafe impl Sync for Features {}

#[repr(C)]
struct Plugin {
    descriptor: &'static Descriptor,
    data: usize,
    init: Option<extern "C" fn(&Plugin) -> bool>,
    destroy: Option<extern "C" fn(&Plugin)>,
    activate: Option<extern "C" fn(&Plugin, f64, u32, u32) -> bool>,
    deactivate: Option<extern "C" fn(&Plugin)>,
    start: Option<extern "C" fn(&Plugin) -> bool>,
    stop: Option<extern "C" fn(&Plugin)>,
    reset: Option<extern "C" fn(&Plugin)>,
    process: Option<unsafe extern "C" fn(&Plugin, *const Process) -> i32>,
    extension: Option<unsafe extern "C" fn(&Plugin, *const c_char) -> *const c_void>,
    on_main_thread: Option<extern "C" fn(&Plugin)>,
}

#[repr(C)]
struct PortInfo {
    id: u32,
    name: [u8; 256],
    flags: u32,
    channels: u32,
    port_type: *const c_char,
    in_place_pair: u32,
}

#[repr(C)]
struct Ports {
    count: extern "C" fn(&Plugin, bool) -> u32,
    info: unsafe extern "C" fn(&Plugin, u32, bool, *mut PortInfo) -> bool,
}

#[repr(C)]
struct ParameterInfo {
    id: u32,
    flags: u32,
    cookie: *mut c_void,
    name: [u8; 256],
    module: [u8; 1024],
    min: f64,
    max: f64,
    default: f64,
}

#[repr(C)]
struct Params {
    count: extern "C" fn(&Plugin) -> u32,
    info: unsafe extern "C" fn(&Plugin, u32, *mut ParameterInfo) -> bool,
}

extern "C" fn port_count(_: &Plugin, _: bool) -> u32 {
    1
}

unsafe extern "C" fn port_info(_: &Plugin, index: u32, input: bool, result: *mut PortInfo) -> bool {
    if index != 0 {
        return false;
    }
    unsafe {
        result.write(PortInfo {
            id: u32::from(!input),
            name: [0; 256],
            flags: 0,
            channels: 2,
            port_type: c"stereo".as_ptr(),
            in_place_pair: u32::MAX,
        })
    };
    true
}

extern "C" fn parameter_count(_: &Plugin) -> u32 {
    2
}

unsafe extern "C" fn parameter_info(_: &Plugin, index: u32, result: *mut ParameterInfo) -> bool {
    let (id, flags, name, module, max, default) = match index {
        0 => (7, 1 << 5, &b"Gain"[..], &b"Mix"[..], 2.0, 1.0),
        1 => (3, 1 | (1 << 3), &b"Meter"[..], &b""[..], 4.0, 0.0),
        _ => return false,
    };
    let mut info = ParameterInfo {
        id,
        flags,
        cookie: core::ptr::null_mut(),
        name: [0; 256],
        module: [0; 1024],
        min: 0.0,
        max,
        default,
    };
    info.name[..name.len()].copy_from_slice(name);
    info.module[..module.len()].copy_from_slice(module);
    unsafe { result.write(info) };
    true
}

static PORTS: Ports = Ports {
    count: port_count,
    info: port_info,
};
static PARAMS: Params = Params {
    count: parameter_count,
    info: parameter_info,
};
static FEATURES: Features = Features([c"audio-effect".as_ptr(), null()]);
const fn descriptor(id: &'static CStr) -> Descriptor {
    Descriptor {
        version: Version(1, 2, 0),
        id: id.as_ptr(),
        name: c"Fixture Gain".as_ptr(),
        vendor: null(),
        url: null(),
        manual: null(),
        support: null(),
        release: null(),
        description: null(),
        features: &FEATURES,
    }
}

static DESCRIPTORS: [Descriptor; 8] = [
    descriptor(c"org.liris.fixture.gain"),
    descriptor(c"org.liris.fixture.latency"),
    descriptor(c"org.liris.fixture.tail"),
    descriptor(c"org.liris.fixture.unreported-latency"),
    descriptor(c"org.liris.fixture.unreported-tail"),
    descriptor(c"org.liris.fixture.crash"),
    descriptor(c"org.liris.fixture.stall"),
    descriptor(c"org.liris.fixture.restart"),
];

static PLUGINS: [Plugin; 8] = [
    plugin(0),
    plugin(1),
    plugin(2),
    plugin(3),
    plugin(4),
    plugin(5),
    plugin(6),
    plugin(7),
];

const fn plugin(index: usize) -> Plugin {
    Plugin {
        descriptor: &DESCRIPTORS[index],
        data: index,
        init: Some(init),
        destroy: Some(destroy),
        activate: Some(activate),
        deactivate: Some(stop),
        start: Some(start),
        stop: Some(stop),
        reset: None,
        process: Some(process),
        extension: Some(extension),
        on_main_thread: None,
    }
}

extern "C" fn init(_: &Plugin) -> bool {
    true
}
extern "C" fn destroy(_: &Plugin) {}

fn matches(pointer: *const c_char, expected: &CStr) -> bool {
    !pointer.is_null()
        && expected
            .to_bytes_with_nul()
            .iter()
            .enumerate()
            .all(|(index, byte)| {
                // Each preceding iteration verified a non-NUL byte.
                unsafe { pointer.add(index).read() as u8 == *byte }
            })
}

unsafe extern "C" fn extension(plugin: &Plugin, id: *const c_char) -> *const c_void {
    if matches(id, c"clap.audio-ports") {
        (&raw const PORTS).cast()
    } else if matches(id, c"clap.params") {
        (&raw const PARAMS).cast()
    } else if plugin.data != 3 && matches(id, c"clap.latency") {
        (&raw const LATENCY).cast()
    } else if plugin.data != 4 && matches(id, c"clap.tail") {
        (&raw const TAIL).cast()
    } else {
        null()
    }
}

#[repr(C)]
struct Host {
    version: Version,
    data: *const c_void,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    host_version: *const c_char,
    extension: extern "C" fn(*const Host, *const c_char) -> *const c_void,
    request_restart: extern "C" fn(*const Host),
}

#[repr(C)]
struct AudioBuffer {
    samples: *const *mut f32,
    data64: *const *mut f64,
    channels: u32,
    latency: u32,
    constant_mask: u64,
}

#[repr(C)]
struct Process {
    steady_time: i64,
    frames: u32,
    transport: *const c_void,
    input: *const AudioBuffer,
    output: *mut AudioBuffer,
    inputs: u32,
    outputs: u32,
    events: *const InputEvents,
    output_events: *const c_void,
}

#[repr(C)]
struct InputEvents {
    context: *const c_void,
    size: extern "C" fn(*const InputEvents) -> u32,
    get: extern "C" fn(*const InputEvents, u32) -> *const ParameterValue,
}

#[repr(C)]
struct ParameterValue {
    size: u32,
    time: u32,
    space: u16,
    kind: u16,
    flags: u32,
    id: u32,
    cookie: *const c_void,
    note: i32,
    port: i16,
    channel: i16,
    key: i16,
    value: f64,
}

#[repr(C)]
struct DelayReport {
    get: extern "C" fn(&Plugin) -> u32,
}

static GAIN: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
static NEXT: AtomicU32 = AtomicU32::new(0);
static HOST: AtomicPtr<Host> = AtomicPtr::new(null_mut());
static LATENCY: DelayReport = DelayReport { get: latency };
static TAIL: DelayReport = DelayReport { get: tail };

extern "C" fn latency(plugin: &Plugin) -> u32 {
    u32::from(plugin.data == 1)
}
extern "C" fn tail(plugin: &Plugin) -> u32 {
    u32::from(plugin.data == 2)
}

extern "C" fn activate(_: &Plugin, rate: f64, minimum: u32, maximum: u32) -> bool {
    GAIN.store(1.0_f32.to_bits(), Ordering::Relaxed);
    NEXT.store(0, Ordering::Relaxed);
    matches!(rate, 44100.0 | 48000.0) && minimum == 1 && maximum == 1024
}
extern "C" fn start(_: &Plugin) -> bool {
    true
}
extern "C" fn stop(_: &Plugin) {}

unsafe extern "C" fn process(plugin: &Plugin, call: *const Process) -> i32 {
    match plugin.data {
        5 => unsafe { asm!("ud2", options(noreturn)) },
        6 => loop {
            // pause(2), with no I/O or input access. The worker deadline must interrupt this.
            unsafe {
                asm!("syscall", inlateout("rax") 34_usize => _, lateout("rcx") _, lateout("r11") _)
            };
        },
        7 => {
            let host = HOST.load(Ordering::Relaxed);
            if !host.is_null() {
                unsafe { ((*host).request_restart)(host) };
            }
        }
        _ => {}
    }
    let call = unsafe { &*call };
    if call.inputs != 1
        || call.outputs != 1
        || call.frames == 0
        || call.frames > 1024
        || call.steady_time != i64::from(NEXT.load(Ordering::Relaxed))
    {
        return 0;
    }
    let (input, output, events) = unsafe { (&*call.input, &*call.output, &*call.events) };
    if input.channels != 2 || output.channels != 2 {
        return 0;
    }
    let count = (events.size)(events);
    let mut next = 0;
    let mut gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
    for frame in 0..call.frames {
        while next < count {
            let event = unsafe { &*(events.get)(events, next) };
            if event.time < frame || event.time >= call.frames || event.id != 7 || event.kind != 5 {
                return 0;
            }
            if event.time != frame {
                break;
            }
            gain = event.value as f32;
            next += 1;
        }
        for channel in 0..2 {
            let source = unsafe { *input.samples.add(channel) };
            let target = unsafe { *output.samples.add(channel) };
            unsafe { *target.add(frame as usize) = *source.add(frame as usize) * gain };
        }
    }
    GAIN.store(gain.to_bits(), Ordering::Relaxed);
    NEXT.fetch_add(call.frames, Ordering::Relaxed);
    1
}

#[repr(C)]
struct Factory {
    count: Option<extern "C" fn(&Factory) -> u32>,
    descriptor: Option<extern "C" fn(&Factory, u32) -> *const Descriptor>,
    create: unsafe extern "C" fn(&Factory, *const c_void, *const c_char) -> *const Plugin,
}
static FACTORY: Factory = Factory {
    count: None,
    descriptor: None,
    create,
};

unsafe extern "C" fn create(_: &Factory, host: *const c_void, id: *const c_char) -> *const Plugin {
    for plugin in &PLUGINS {
        if matches(id, unsafe { CStr::from_ptr(plugin.descriptor.id) }) {
            HOST.store(host.cast_mut().cast(), Ordering::Relaxed);
            return plugin;
        }
    }
    null()
}

#[repr(C)]
struct Entry {
    version: Version,
    init: extern "C" fn(*const c_char) -> bool,
    deinit: extern "C" fn(),
    factory: extern "C" fn(*const c_char) -> *const c_void,
}

extern "C" fn entry_init(path: *const c_char) -> bool {
    !path.is_null()
}

extern "C" fn entry_deinit() {}

extern "C" fn get_factory(id: *const c_char) -> *const c_void {
    if matches(id, c"clap.plugin-factory") {
        (&raw const FACTORY).cast()
    } else {
        null()
    }
}

#[unsafe(no_mangle)]
static clap_entry: Entry = Entry {
    version: Version(1, 2, 0),
    init: entry_init,
    deinit: entry_deinit,
    factory: get_factory,
};
