//! Original freestanding CLAP fixture for parameter discovery.
#![no_std]

use core::{
    arch::asm,
    ffi::{CStr, c_char, c_void},
    ptr::null,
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
    process: Option<extern "C" fn(&Plugin, *const c_void) -> i32>,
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
static DESCRIPTOR: Descriptor = Descriptor {
    version: Version(1, 2, 0),
    id: c"org.liris.fixture.gain".as_ptr(),
    name: c"Fixture Gain".as_ptr(),
    vendor: null(),
    url: null(),
    manual: null(),
    support: null(),
    release: null(),
    description: null(),
    features: &FEATURES,
};

static PLUGIN: Plugin = Plugin {
    descriptor: &DESCRIPTOR,
    data: 0,
    init: Some(init),
    destroy: Some(destroy),
    activate: None,
    deactivate: None,
    start: None,
    stop: None,
    reset: None,
    process: None,
    extension: Some(extension),
    on_main_thread: None,
};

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

unsafe extern "C" fn extension(_: &Plugin, id: *const c_char) -> *const c_void {
    if matches(id, c"clap.audio-ports") {
        (&raw const PORTS).cast()
    } else if matches(id, c"clap.params") {
        (&raw const PARAMS).cast()
    } else {
        null()
    }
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

unsafe extern "C" fn create(_: &Factory, _: *const c_void, id: *const c_char) -> *const Plugin {
    if matches(id, c"org.liris.fixture.gain") {
        &raw const PLUGIN
    } else {
        null()
    }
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
