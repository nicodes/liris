//! Original freestanding stereo gain module for offline-host tests on Linux.
#![no_std]
#![allow(dead_code)]

use core::{
    arch::asm,
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicU8, AtomicU32, Ordering},
};

type Pointer = *mut c_void;
type Id = [u8; 16];
type Release = extern "C" fn(Pointer) -> u32;
type Status = extern "C" fn(Pointer) -> i32;
type Query = unsafe extern "C" fn(Pointer, *const Id, *mut Pointer) -> i32;
type Switch = extern "C" fn(Pointer, u8) -> i32;

static GAIN: AtomicU32 = AtomicU32::new(0.5_f32.to_bits());
static SELECTED: AtomicU8 = AtomicU8::new(0);

fn class(value: u8) -> Id {
    let mut id = [0; 16];
    id[15] = value;
    id
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { asm!("ud2", options(noreturn)) }
}

#[repr(C)]
struct FactoryInfo {
    vendor: [u8; 64],
    url: [u8; 256],
    email: [u8; 128],
    flags: i32,
}

#[repr(C)]
struct ClassInfo {
    id: Id,
    cardinality: i32,
    category: [u8; 32],
    name: [u8; 64],
}

#[repr(C)]
struct Bus {
    media: i32,
    direction: i32,
    channels: i32,
    name: [u16; 128],
    kind: i32,
    flags: u32,
}

#[repr(C)]
struct Setup {
    mode: i32,
    width: i32,
    block: i32,
    rate: f64,
}

#[repr(C)]
struct Audio {
    channels: i32,
    silence: u64,
    data: *mut *mut f32,
}

#[repr(C)]
struct Process {
    mode: i32,
    width: i32,
    frames: i32,
    inputs: i32,
    outputs: i32,
    input: *mut Audio,
    output: *mut Audio,
    in_parameters: Pointer,
    out_parameters: Pointer,
    in_events: Pointer,
    out_events: Pointer,
    context: Pointer,
}

#[repr(C)]
struct Unknown {
    query: Query,
    add: Release,
    release: Release,
}

#[repr(C)]
struct Factory {
    unknown: Unknown,
    info: unsafe extern "C" fn(Pointer, *mut FactoryInfo) -> i32,
    count: Status,
    class: unsafe extern "C" fn(Pointer, i32, *mut ClassInfo) -> i32,
    create: unsafe extern "C" fn(Pointer, *const Id, *const Id, *mut Pointer) -> i32,
}

#[repr(C)]
struct Component {
    unknown: Unknown,
    initialize: extern "C" fn(Pointer, Pointer) -> i32,
    terminate: Status,
    controller_class: extern "C" fn(Pointer, Pointer) -> i32,
    mode: extern "C" fn(Pointer, i32) -> i32,
    bus_count: extern "C" fn(Pointer, i32, i32) -> i32,
    bus_info: unsafe extern "C" fn(Pointer, i32, i32, i32, *mut Bus) -> i32,
    routing: extern "C" fn(Pointer, Pointer, Pointer) -> i32,
    activate: extern "C" fn(Pointer, i32, i32, i32, u8) -> i32,
    active: Switch,
    set_state: extern "C" fn(Pointer, Pointer) -> i32,
    get_state: extern "C" fn(Pointer, Pointer) -> i32,
}

#[repr(C)]
struct Processor {
    unknown: Unknown,
    set_arrangements: unsafe extern "C" fn(Pointer, *mut u64, i32, *mut u64, i32) -> i32,
    get_arrangement: unsafe extern "C" fn(Pointer, i32, i32, *mut u64) -> i32,
    size: extern "C" fn(Pointer, i32) -> i32,
    latency: Release,
    setup: unsafe extern "C" fn(Pointer, *mut Setup) -> i32,
    processing: Switch,
    process: unsafe extern "C" fn(Pointer, *mut Process) -> i32,
    tail: Release,
}

#[repr(C)]
struct Controller {
    unknown: Unknown,
    initialize: extern "C" fn(Pointer, Pointer) -> i32,
    terminate: Status,
    set_component_state: extern "C" fn(Pointer, Pointer) -> i32,
    set_state: extern "C" fn(Pointer, Pointer) -> i32,
    get_state: extern "C" fn(Pointer, Pointer) -> i32,
    count: Status,
    info: unsafe extern "C" fn(Pointer, i32, *mut Parameter) -> i32,
}

#[repr(C)]
struct Parameter {
    id: u32,
    title: [u16; 128],
    short_title: [u16; 128],
    units: [u16; 128],
    steps: i32,
    default: f64,
    unit: i32,
    flags: i32,
}

#[repr(C)]
struct ParameterChanges {
    unknown: Unknown,
    count: Status,
    get: unsafe extern "C" fn(Pointer, i32) -> Pointer,
}

#[repr(C)]
struct ParameterQueue {
    unknown: Unknown,
    parameter: Release,
    count: Status,
    get: unsafe extern "C" fn(Pointer, i32, *mut i32, *mut f64) -> i32,
}

static CONTROLLER_OBJECT: &Controller = &Controller {
    unknown: Unknown {
        query: missing,
        add: reference,
        release: reference,
    },
    initialize: with_pointer,
    terminate: ok,
    set_component_state: not_supported,
    set_state: not_supported,
    get_state: not_supported,
    count: parameter_count,
    info: parameter_info,
};

extern "C" fn parameter_count(_: Pointer) -> i32 {
    1
}

unsafe extern "C" fn parameter_info(_: Pointer, index: i32, output: *mut Parameter) -> i32 {
    if index != 0 {
        return 1;
    }
    let mut title = [0; 128];
    title[..4].copy_from_slice(&[71, 97, 105, 110]);
    let mut units = [0; 128];
    units[..2].copy_from_slice(&[100, 66]);
    unsafe {
        output.write(Parameter {
            id: 7,
            title,
            short_title: [0; 128],
            units,
            steps: 0,
            default: 0.5,
            unit: 0,
            flags: 1,
        })
    };
    0
}

extern "C" fn reference(_: Pointer) -> u32 {
    1
}
extern "C" fn class_count(_: Pointer) -> i32 {
    4
}
extern "C" fn fixture_tail(_: Pointer) -> u32 {
    if SELECTED.load(Ordering::Relaxed) == 5 {
        256
    } else {
        0
    }
}

extern "C" fn zero(_: Pointer) -> u32 {
    0
}
extern "C" fn ok(_: Pointer) -> i32 {
    0
}
extern "C" fn switch(_: Pointer, _: u8) -> i32 {
    0
}
extern "C" fn argument(_: Pointer, _: i32) -> i32 {
    0
}
extern "C" fn with_pointer(_: Pointer, _: Pointer) -> i32 {
    0
}
extern "C" fn not_supported(_: Pointer, _: Pointer) -> i32 {
    3
}
extern "C" fn routing(_: Pointer, _: Pointer, _: Pointer) -> i32 {
    1
}
unsafe extern "C" fn missing(_: Pointer, _: *const Id, output: *mut Pointer) -> i32 {
    unsafe { *output = null_mut() };
    -1
}

static FACTORY: Factory = Factory {
    unknown: Unknown {
        query: missing,
        add: reference,
        release: reference,
    },
    info: factory_info,
    count: class_count,
    class: read_class,
    create: create,
};
static COMPONENT: Component = Component {
    unknown: Unknown {
        query: component_query,
        add: reference,
        release: reference,
    },
    initialize: with_pointer,
    terminate: ok,
    controller_class: not_supported,
    mode: argument,
    bus_count,
    bus_info,
    routing,
    activate,
    active: switch,
    set_state: not_supported,
    get_state: not_supported,
};
static PROCESSOR: Processor = Processor {
    unknown: Unknown {
        query: missing,
        add: reference,
        release: reference,
    },
    set_arrangements,
    get_arrangement,
    size: argument,
    latency: zero,
    setup,
    processing: switch,
    process,
    tail: fixture_tail,
};
static FACTORY_OBJECT: &Factory = &FACTORY;
static COMPONENT_OBJECT: &Component = &COMPONENT;
static PROCESSOR_OBJECT: &Processor = &PROCESSOR;

unsafe extern "C" fn factory_info(_: Pointer, info: *mut FactoryInfo) -> i32 {
    let mut vendor = [0; 64];
    vendor[..13].copy_from_slice(b"Fixture Audio");
    unsafe {
        info.write(FactoryInfo {
            vendor,
            url: [0; 256],
            email: [0; 128],
            flags: 0,
        })
    };
    0
}

unsafe extern "C" fn read_class(_: Pointer, index: i32, info: *mut ClassInfo) -> i32 {
    if !(0..4).contains(&index) {
        return 1;
    }
    let mut category = [0; 32];
    category[..18].copy_from_slice(b"Audio Module Class");
    let mut name = [0; 64];
    name[..12].copy_from_slice(b"Fixture Gain");
    unsafe {
        info.write(ClassInfo {
            id: class(if index == 3 { 5 } else { index as u8 + 1 }),
            cardinality: 1,
            category,
            name,
        });
    }
    0
}

unsafe extern "C" fn create(_: Pointer, id: *const Id, _: *const Id, output: *mut Pointer) -> i32 {
    let id = unsafe { *id };
    let value = id[15];
    if !matches!(value, 1..=3 | 5) || id != class(value) {
        return 1;
    }
    SELECTED.store(value, Ordering::Relaxed);
    unsafe { *output = (&raw const COMPONENT_OBJECT).cast_mut().cast() };
    0
}

unsafe extern "C" fn component_query(_: Pointer, id: *const Id, output: *mut Pointer) -> i32 {
    const AUDIO: Id = [
        0x42, 0x04, 0x3f, 0x99, 0xb7, 0xda, 0x45, 0x3c, 0xa5, 0x69, 0xe7, 0x9d, 0x9a, 0xae, 0xc3,
        0x3d,
    ];
    const CONTROLLER: Id = [
        0xdc, 0xd7, 0xbb, 0xe3, 0x77, 0x42, 0x44, 0x8d, 0xa8, 0x74, 0xaa, 0xcc, 0x97, 0x9c, 0x75,
        0x9e,
    ];
    unsafe {
        *output = match *id {
            AUDIO => (&raw const PROCESSOR_OBJECT).cast_mut().cast(),
            CONTROLLER => (&raw const CONTROLLER_OBJECT).cast_mut().cast(),
            _ => return -1,
        };
    }
    0
}

extern "C" fn bus_count(_: Pointer, media: i32, _: i32) -> i32 {
    i32::from(media == 0)
}

unsafe extern "C" fn bus_info(
    _: Pointer,
    media: i32,
    direction: i32,
    index: i32,
    bus: *mut Bus,
) -> i32 {
    if media != 0 || index != 0 {
        return 1;
    }
    unsafe {
        bus.write(Bus {
            media,
            direction,
            channels: 2,
            name: [0; 128],
            kind: 0,
            flags: 1,
        });
    }
    0
}

extern "C" fn activate(_: Pointer, _: i32, _: i32, _: i32, _: u8) -> i32 {
    0
}

unsafe extern "C" fn set_arrangements(
    _: Pointer,
    input: *mut u64,
    inputs: i32,
    output: *mut u64,
    outputs: i32,
) -> i32 {
    i32::from(inputs != 1 || outputs != 1 || unsafe { *input != 3 || *output != 3 })
}

unsafe extern "C" fn get_arrangement(_: Pointer, _: i32, _: i32, output: *mut u64) -> i32 {
    unsafe { *output = 3 };
    0
}

unsafe extern "C" fn setup(_: Pointer, setup: *mut Setup) -> i32 {
    let setup = unsafe { &*setup };
    i32::from(
        !(0..=2).contains(&setup.mode)
            || setup.width != 0
            || setup.block < 1
            || ![44100.0, 48000.0].contains(&setup.rate),
    )
}

unsafe extern "C" fn process(_: Pointer, process: *mut Process) -> i32 {
    match SELECTED.load(Ordering::Relaxed) {
        2 => unsafe { asm!("ud2", options(noreturn)) },
        3 => loop {
            // Linux x86-64 pause(2); the host must enforce its wall-clock deadline.
            unsafe {
                asm!("syscall", inlateout("rax") 34_usize => _, lateout("rcx") _, lateout("r11") _)
            };
        },
        _ => {}
    }
    let process = unsafe { &*process };
    if process.inputs != 1 || process.outputs != 1 || process.width != 0 || process.frames <= 0 {
        return 1;
    }
    let mut queue = None;
    if !process.in_parameters.is_null() {
        let changes = unsafe { &**process.in_parameters.cast::<*const ParameterChanges>() };
        if (changes.count)(process.in_parameters) != 1 {
            return 1;
        }
        let raw = unsafe { (changes.get)(process.in_parameters, 0) };
        if raw.is_null() {
            return 1;
        }
        let table = unsafe { &**raw.cast::<*const ParameterQueue>() };
        if (table.parameter)(raw) != 7 {
            return 1;
        }
        queue = Some((raw, table));
    }
    let mut gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
    let mut index = 0;
    for frame in 0..process.frames {
        if let Some((raw, queue)) = queue {
            if index < (queue.count)(raw) {
                let (mut offset, mut value) = (0, 0.0);
                if unsafe { (queue.get)(raw, index, &mut offset, &mut value) } != 0
                    || offset < frame
                    || offset >= process.frames
                {
                    return 1;
                }
                if offset == frame {
                    gain = value as f32;
                    index += 1;
                }
            }
        }
        for channel in 0..2 {
            let input = unsafe { *(*process.input).data.add(channel) };
            let output = unsafe { *(*process.output).data.add(channel) };
            unsafe { *output.add(frame as usize) = *input.add(frame as usize) * gain };
        }
    }
    GAIN.store(gain.to_bits(), Ordering::Relaxed);
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ModuleEntry(_: Pointer) -> bool {
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn ModuleExit() -> bool {
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn GetPluginFactory() -> Pointer {
    (&raw const FACTORY_OBJECT).cast_mut().cast()
}
