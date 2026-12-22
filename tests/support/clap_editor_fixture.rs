//! Authored CLAP editor fixture with clickable X11 swatches, no devices and no DSP.
#![no_std]

use core::{
    arch::asm,
    ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void},
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering::Relaxed},
};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { asm!("ud2", options(noreturn)) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Version(u32, u32, u32);

const VERSION: Version = Version(1, 2, 0);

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
    features: *const *const c_char,
}

unsafe impl Sync for Descriptor {}

struct Features([*const c_char; 2]);
unsafe impl Sync for Features {}
static FEATURES: Features = Features([c"audio-effect".as_ptr(), null()]);

const fn descriptor(id: &'static CStr) -> Descriptor {
    Descriptor {
        version: VERSION,
        id: id.as_ptr(),
        name: c"Editor swatches".as_ptr(),
        vendor: null(),
        url: null(),
        manual: null(),
        support: null(),
        release: null(),
        description: null(),
        features: FEATURES.0.as_ptr(),
    }
}

static DESCRIPTORS: [Descriptor; 11] = [
    descriptor(c"org.liris.editor.amber"),
    descriptor(c"org.liris.editor.cyan"),
    descriptor(c"org.liris.editor.violet"),
    descriptor(c"org.liris.editor.no-gui"),
    descriptor(c"org.liris.editor.oversize"),
    descriptor(c"org.liris.editor.crash"),
    descriptor(c"org.liris.editor.stall"),
    descriptor(c"org.liris.editor.bad-value"),
    descriptor(c"org.liris.editor.dark"),
    descriptor(c"org.liris.editor.geometry-mismatch"),
    descriptor(c"org.liris.editor.missing-value"),
];

#[repr(C)]
struct Host {
    version: Version,
    data: *mut c_void,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    host_version: *const c_char,
    extension: usize,
    restart: usize,
    process: usize,
    callback: extern "C" fn(*const Host),
}

#[repr(C)]
struct Plugin {
    descriptor: &'static Descriptor,
    index: usize,
    init: extern "C" fn(&Plugin) -> bool,
    destroy: extern "C" fn(&Plugin),
    activate: usize,
    deactivate: usize,
    start: usize,
    stop: usize,
    reset: usize,
    process: usize,
    extension: unsafe extern "C" fn(&Plugin, *const c_char) -> *const c_void,
    callback: unsafe extern "C" fn(&Plugin),
}

const fn plugin(index: usize) -> Plugin {
    Plugin {
        descriptor: &DESCRIPTORS[index],
        index,
        init,
        destroy: noop,
        activate: 0,
        deactivate: 0,
        start: 0,
        stop: 0,
        reset: 0,
        process: 0,
        extension,
        callback: update,
    }
}

static PLUGINS: [Plugin; 11] = [
    plugin(0),
    plugin(1),
    plugin(2),
    plugin(3),
    plugin(4),
    plugin(5),
    plugin(6),
    plugin(7),
    plugin(8),
    plugin(9),
    plugin(10),
];

static HOST: AtomicPtr<Host> = AtomicPtr::new(null_mut());
static DISPLAY: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static CONNECTION: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WINDOW: AtomicU64 = AtomicU64::new(0);
static OBSERVED: AtomicU64 = AtomicU64::new(0);
static PAINTED: AtomicBool = AtomicBool::new(false);
static PRESSED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);

extern "C" fn init(_: &Plugin) -> bool {
    true
}
extern "C" fn noop(_: &Plugin) {}
extern "C" fn hide(_: &Plugin) -> bool {
    true
}

fn equal(raw: *const c_char, expected: &CStr) -> bool {
    !raw.is_null()
        && expected
            .to_bytes_with_nul()
            .iter()
            .enumerate()
            .all(|(i, byte)| unsafe { raw.add(i).read() as u8 == *byte })
}

unsafe extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
}

unsafe fn symbol<T: Copy>(name: &CStr) -> T {
    let pointer = unsafe { dlsym(DISPLAY.load(Relaxed), name.as_ptr()) };
    assert!(!pointer.is_null());
    unsafe { core::mem::transmute_copy(&pointer) }
}

#[repr(C)]
struct Parent {
    api: *const c_char,
    window: c_ulong,
}

#[repr(C)]
struct Gui {
    supported: extern "C" fn(&Plugin, *const c_char, bool) -> bool,
    preferred: usize,
    create: unsafe extern "C" fn(&Plugin, *const c_char, bool) -> bool,
    destroy: unsafe extern "C" fn(&Plugin),
    scale: usize,
    size: unsafe extern "C" fn(&Plugin, *mut u32, *mut u32) -> bool,
    resize: usize,
    resize_hints: usize,
    adjust_size: usize,
    set_size: usize,
    parent: unsafe extern "C" fn(&Plugin, *const Parent) -> bool,
    transient: usize,
    title: usize,
    show: unsafe extern "C" fn(&Plugin) -> bool,
    hide: extern "C" fn(&Plugin) -> bool,
}

static GUI: Gui = Gui {
    supported,
    preferred: 0,
    create,
    destroy,
    scale: 0,
    size,
    resize: 0,
    resize_hints: 0,
    adjust_size: 0,
    set_size: 0,
    parent,
    transient: 0,
    title: 0,
    show,
    hide,
};

extern "C" fn supported(_: &Plugin, api: *const c_char, floating: bool) -> bool {
    !floating && equal(api, c"x11")
}

unsafe extern "C" fn create(plugin: &Plugin, api: *const c_char, floating: bool) -> bool {
    if !supported(plugin, api, floating) {
        return false;
    }
    let library = unsafe { dlopen(c"/usr/lib/x86_64-linux-gnu/libX11.so.6".as_ptr(), 2) };
    if library.is_null() {
        return false;
    }
    DISPLAY.store(library, Relaxed);
    let open: unsafe extern "C" fn(*const c_char) -> *mut c_void =
        unsafe { symbol(c"XOpenDisplay") };
    let connection = unsafe { open(null()) };
    if connection.is_null() {
        unsafe { dlclose(library) };
        return false;
    }
    CONNECTION.store(connection, Relaxed);
    OBSERVED.store(0.5_f64.to_bits(), Relaxed);
    PAINTED.store(false, Relaxed);
    PRESSED.store(false, Relaxed);
    ACTIVE.store(false, Relaxed);
    true
}

unsafe extern "C" fn destroy(_: &Plugin) {
    let close: unsafe extern "C" fn(*mut c_void) -> c_int = unsafe { symbol(c"XCloseDisplay") };
    unsafe {
        close(CONNECTION.swap(null_mut(), Relaxed));
        dlclose(DISPLAY.swap(null_mut(), Relaxed));
    }
}

unsafe extern "C" fn size(plugin: &Plugin, width: *mut u32, height: *mut u32) -> bool {
    unsafe {
        width.write(if plugin.index == 4 { 1025 } else { 160 });
        height.write(96);
    }
    true
}

unsafe extern "C" fn parent(plugin: &Plugin, parent: *const Parent) -> bool {
    let parent = unsafe { &*parent };
    if !equal(parent.api, c"x11") {
        return false;
    }
    let create: unsafe extern "C" fn(
        *mut c_void,
        c_ulong,
        c_int,
        c_int,
        c_uint,
        c_uint,
        c_uint,
        c_ulong,
        c_ulong,
    ) -> c_ulong = unsafe { symbol(c"XCreateSimpleWindow") };
    let window = unsafe {
        create(
            CONNECTION.load(Relaxed),
            parent.window,
            0,
            0,
            if plugin.index == 9 { 80 } else { 160 },
            96,
            0,
            0,
            if plugin.index == 8 { 0 } else { 0x152035 },
        )
    };
    WINDOW.store(window, Relaxed);
    if window != 0 && plugin.index < 3 {
        let select: unsafe extern "C" fn(*mut c_void, c_ulong, c_long) -> c_int =
            unsafe { symbol(c"XSelectInput") };
        unsafe { select(CONNECTION.load(Relaxed), window, BUTTON_EVENTS) };
    }
    window != 0
}

unsafe extern "C" fn show(plugin: &Plugin) -> bool {
    if plugin.index == 5 {
        unsafe { asm!("ud2", options(noreturn)) }
    }
    if plugin.index == 6 {
        loop {
            core::hint::spin_loop()
        }
    }
    let map: unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int = unsafe { symbol(c"XMapWindow") };
    unsafe { map(CONNECTION.load(Relaxed), WINDOW.load(Relaxed)) };
    // Leave the server waiting on the worker's real CLAP main-thread callback.
    let host = HOST.load(Relaxed);
    unsafe { ((*host).callback)(host) };
    true
}

const BUTTON_EVENTS: c_long = (1 << 2) | (1 << 3);

#[repr(C)]
#[derive(Clone, Copy)]
struct ButtonEvent {
    kind: c_int,
    serial: c_ulong,
    synthetic: c_int,
    display: *mut c_void,
    window: c_ulong,
    root: c_ulong,
    subwindow: c_ulong,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    button: c_uint,
    same_screen: c_int,
}

#[repr(C)]
union Event {
    button: ButtonEvent,
    padding: [c_long; 24],
}

unsafe extern "C" fn update(plugin: &Plugin) {
    let mut repaint = !PAINTED.swap(true, Relaxed);
    if plugin.index < 3 {
        let check: unsafe extern "C" fn(*mut c_void, c_ulong, c_long, *mut Event) -> c_int =
            unsafe { symbol(c"XCheckWindowEvent") };
        let display = CONNECTION.load(Relaxed);
        let window = WINDOW.load(Relaxed);
        let mut event = Event { padding: [0; 24] };
        while unsafe { check(display, window, BUTTON_EVENTS, &mut event) } != 0 {
            let event = unsafe { event.button };
            if event.synthetic == 0 || event.window != window || event.button != 1 {
                continue;
            }
            let on_swatch = (12..108).contains(&event.x) && (18..42).contains(&event.y);
            match (event.kind, event.state) {
                (4, 0) => PRESSED.store(on_swatch, Relaxed),
                (5, 256) if PRESSED.swap(false, Relaxed) && on_swatch => {
                    ACTIVE.fetch_xor(true, Relaxed);
                    repaint = true;
                }
                _ => {}
            }
        }
        let host = HOST.load(Relaxed);
        unsafe { ((*host).callback)(host) };
    }
    if repaint {
        unsafe { paint(plugin) };
    }
}

unsafe extern "C" fn paint(plugin: &Plugin) {
    let active = ACTIVE.load(Relaxed);
    let color = if active {
        [0x3dd68b, 0x5f81ec, 0xef6976][plugin.index.min(2)]
    } else {
        [0xd9912b, 0x27c4d3, 0xc974e8][plugin.index.min(2)]
    };
    let display = CONNECTION.load(Relaxed);
    let window = WINDOW.load(Relaxed);
    let context: unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong, *mut c_void) -> *mut c_void =
        unsafe { symbol(c"XCreateGC") };
    let foreground: unsafe extern "C" fn(*mut c_void, *mut c_void, c_ulong) -> c_int =
        unsafe { symbol(c"XSetForeground") };
    let fill: unsafe extern "C" fn(
        *mut c_void,
        c_ulong,
        *mut c_void,
        c_int,
        c_int,
        c_uint,
        c_uint,
    ) -> c_int = unsafe { symbol(c"XFillRectangle") };
    let release: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int =
        unsafe { symbol(c"XFreeGC") };
    let sync: unsafe extern "C" fn(*mut c_void, c_int) -> c_int = unsafe { symbol(c"XSync") };
    let context = unsafe { context(display, window, 0, null_mut()) };
    unsafe {
        foreground(display, context, if plugin.index == 8 { 0 } else { color });
        fill(display, window, context, 12, 18, 96, 24);
        foreground(
            display,
            context,
            if plugin.index == 8 { 0 } else { 0xe5edf4 },
        );
        fill(display, window, context, 12, 58, 132, 12);
        release(display, context);
        sync(display, 0);
    }
    let value = match plugin.index {
        0 => 0.75,
        1 => 0.25,
        7 => 5.0,
        8 => 0.375,
        _ => 0.625,
    };
    OBSERVED.store(
        f64::to_bits(if active { 1.0 - value } else { value }),
        Relaxed,
    );
}

#[repr(C)]
struct Parameter {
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
    info: unsafe extern "C" fn(&Plugin, u32, *mut Parameter) -> bool,
    current: unsafe extern "C" fn(&Plugin, u32, *mut f64) -> bool,
}

static PARAMS: Params = Params {
    count: parameter_count,
    info,
    current,
};
extern "C" fn parameter_count(_: &Plugin) -> u32 {
    1
}

unsafe extern "C" fn info(_: &Plugin, index: u32, out: *mut Parameter) -> bool {
    if index != 0 {
        return false;
    }
    let parameter = unsafe { &mut *out };
    parameter.id = 17;
    parameter.flags = 1 << 5;
    parameter.name[..9].copy_from_slice(b"Indicator");
    parameter.module[..5].copy_from_slice(b"Panel");
    parameter.min = 0.;
    parameter.max = 1.;
    parameter.default = 0.5;
    true
}

unsafe extern "C" fn current(plugin: &Plugin, id: u32, out: *mut f64) -> bool {
    if id != 17 {
        return false;
    }
    if plugin.index != 10 {
        unsafe { out.write(f64::from_bits(OBSERVED.load(Relaxed))) };
    }
    true
}

unsafe extern "C" fn extension(plugin: &Plugin, id: *const c_char) -> *const c_void {
    if equal(id, c"clap.gui") && plugin.index != 3 {
        (&raw const GUI).cast()
    } else if equal(id, c"clap.params") {
        (&raw const PARAMS).cast()
    } else {
        null()
    }
}

#[repr(C)]
struct Factory {
    count: extern "C" fn(*const Factory) -> u32,
    descriptor: extern "C" fn(*const Factory, u32) -> *const Descriptor,
    create: extern "C" fn(*const Factory, *const Host, *const c_char) -> *const Plugin,
}

static FACTORY: Factory = Factory {
    count,
    descriptor: describe,
    create: instantiate,
};
extern "C" fn count(_: *const Factory) -> u32 {
    DESCRIPTORS.len() as u32
}
extern "C" fn describe(_: *const Factory, index: u32) -> *const Descriptor {
    DESCRIPTORS
        .get(index as usize)
        .map_or(null(), core::ptr::from_ref)
}
extern "C" fn instantiate(
    _: *const Factory,
    host: *const Host,
    id: *const c_char,
) -> *const Plugin {
    HOST.store(host.cast_mut(), Relaxed);
    PLUGINS
        .iter()
        .find(|plugin| equal(id, unsafe { CStr::from_ptr(plugin.descriptor.id) }))
        .map_or(null(), core::ptr::from_ref)
}

#[repr(C)]
pub struct Entry {
    version: Version,
    init: extern "C" fn(*const c_char) -> bool,
    deinit: extern "C" fn(),
    factory: extern "C" fn(*const c_char) -> *const c_void,
}

extern "C" fn entry_init(_: *const c_char) -> bool {
    // An editor can inspect its display before the host creates the GUI.
    equal(unsafe { getenv(c"DISPLAY".as_ptr()) }, c":91")
        && equal(unsafe { getenv(c"XAUTHORITY".as_ptr()) }, c"/session.xauth")
}
extern "C" fn entry_deinit() {}
extern "C" fn factory(id: *const c_char) -> *const c_void {
    if equal(id, c"clap.plugin-factory") {
        (&raw const FACTORY).cast()
    } else {
        null()
    }
}

#[unsafe(no_mangle)]
pub static clap_entry: Entry = Entry {
    version: VERSION,
    init: entry_init,
    deinit: entry_deinit,
    factory,
};

// The freestanding fixture never unwinds. This satisfies the ELF loader's
// personality symbol without linking the Rust standard library.
#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}
