//! Minimal Linux VST3 processing ABI for the isolated offline plug-in worker.

use std::{
    ffi::{CStr, c_char, c_void},
    ptr::{NonNull, null_mut},
};

mod automation;

use liris::plugin_bounce::{AutomationPoint, PluginParameter};

use super::Task;

use crate::Result;

type Status = i32;
type Id = [u8; 16];
const COMPONENT: Id = id([0xe831ff31, 0xf2d54301, 0x928ebbee, 0x25697802]);
const PROCESSOR: Id = id([0x42043f99, 0xb7da453c, 0xa569e79d, 0x9aaec33d]);
const HOST_APPLICATION: Id = id([0x58e595cc, 0xdb2d4969, 0x8b6aaf8c, 0x36a664e5]);
const UNKNOWN: Id = id([0x00000000, 0x00000000, 0xc0000000, 0x00000046]);
const STEREO: u64 = 3;
const OFFLINE: i32 = 2;
const SAMPLE32: i32 = 0;
use super::stream::BLOCK;

const fn id(words: [u32; 4]) -> Id {
    let a = words[0].to_be_bytes();
    let b = words[1].to_be_bytes();
    let c = words[2].to_be_bytes();
    let d = words[3].to_be_bytes();
    [
        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1], d[2],
        d[3],
    ]
}

#[repr(C)]
struct Unknown {
    query: unsafe extern "C" fn(*mut c_void, *const Id, *mut *mut c_void) -> Status,
    retain: unsafe extern "C" fn(*mut c_void) -> u32,
    release: unsafe extern "C" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct Factory {
    unknown: Unknown,
    get_info: unsafe extern "C" fn(*mut c_void, *mut c_void) -> Status,
    count: unsafe extern "C" fn(*mut c_void) -> i32,
    class: unsafe extern "C" fn(*mut c_void, i32, *mut ClassInfo) -> Status,
    create: unsafe extern "C" fn(*mut c_void, *const Id, *const Id, *mut *mut c_void) -> Status,
}

#[repr(C)]
struct ClassInfo {
    identity: Id,
    cardinality: i32,
    category: [c_char; 32],
    name: [c_char; 64],
}

#[repr(C)]
struct Component {
    unknown: Unknown,
    initialize: unsafe extern "C" fn(*mut c_void, *mut c_void) -> Status,
    terminate: unsafe extern "C" fn(*mut c_void) -> Status,
    controller_id: unsafe extern "C" fn(*mut c_void, *mut Id) -> Status,
    set_io_mode: unsafe extern "C" fn(*mut c_void, i32) -> Status,
    bus_count: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
    bus_info: unsafe extern "C" fn(*mut c_void, i32, i32, i32, *mut BusInfo) -> Status,
    routing_info: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> Status,
    activate_bus: unsafe extern "C" fn(*mut c_void, i32, i32, i32, u8) -> Status,
    set_active: unsafe extern "C" fn(*mut c_void, u8) -> Status,
}

#[repr(C)]
struct BusInfo {
    media_type: i32,
    direction: i32,
    channels: i32,
    name: [u16; 128],
    bus_type: i32,
    flags: u32,
}

#[repr(C)]
struct Processor {
    unknown: Unknown,
    set_arrangements: unsafe extern "C" fn(*mut c_void, *mut u64, i32, *mut u64, i32) -> Status,
    get_arrangement: unsafe extern "C" fn(*mut c_void, i32, i32, *mut u64) -> Status,
    can_process_size: unsafe extern "C" fn(*mut c_void, i32) -> Status,
    latency: unsafe extern "C" fn(*mut c_void) -> u32,
    setup: unsafe extern "C" fn(*mut c_void, *mut ProcessSetup) -> Status,
    set_processing: unsafe extern "C" fn(*mut c_void, u8) -> Status,
    process: unsafe extern "C" fn(*mut c_void, *mut ProcessData) -> Status,
    tail: unsafe extern "C" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct ProcessSetup {
    mode: i32,
    sample_size: i32,
    maximum_block: i32,
    sample_rate: f64,
}

#[repr(C)]
struct AudioBuffers {
    channels: i32,
    silence: u64,
    planes: *mut *mut f32,
}

#[repr(C)]
struct ProcessData {
    mode: i32,
    sample_size: i32,
    frames: i32,
    input_count: i32,
    output_count: i32,
    input: *mut AudioBuffers,
    output: *mut AudioBuffers,
    input_parameters: *mut c_void,
    output_parameters: *mut c_void,
    input_events: *mut c_void,
    output_events: *mut c_void,
    context: *mut c_void,
}

#[repr(C)]
struct HostApplication {
    unknown: Unknown,
    name: unsafe extern "C" fn(*mut c_void, *mut u16) -> Status,
    create: unsafe extern "C" fn(*mut c_void, *const Id, *const Id, *mut *mut c_void) -> Status,
}

static HOST: HostApplication = HostApplication {
    unknown: Unknown {
        query: host_query,
        retain: host_ref,
        release: host_ref,
    },
    name: host_name,
    create: host_create,
};

unsafe extern "C" fn host_query(
    this: *mut c_void,
    identity: *const Id,
    output: *mut *mut c_void,
) -> Status {
    unsafe {
        *output = null_mut();
        if matches!(identity.as_ref(), Some(&UNKNOWN | &HOST_APPLICATION)) {
            *output = this;
            0
        } else {
            -1
        }
    }
}

unsafe extern "C" fn host_ref(_: *mut c_void) -> u32 {
    1
}

unsafe extern "C" fn host_name(_: *mut c_void, output: *mut u16) -> Status {
    for (i, value) in "Liris Offline"
        .encode_utf16()
        .chain(std::iter::once(0))
        .enumerate()
    {
        unsafe { *output.add(i) = value };
    }
    0
}

unsafe extern "C" fn host_create(
    _: *mut c_void,
    _: *const Id,
    _: *const Id,
    output: *mut *mut c_void,
) -> Status {
    unsafe { *output = null_mut() };
    -1
}

struct Interface<V> {
    raw: NonNull<c_void>,
    table: NonNull<V>,
}

impl<V> Interface<V> {
    fn new(raw: *mut c_void) -> Result<Self> {
        let raw = NonNull::new(raw).ok_or("VST3 returned a null interface")?;
        let table = unsafe { raw.cast::<*mut V>().as_ptr().read() };
        let table = NonNull::new(table).ok_or("VST3 returned a null interface table")?;
        Ok(Self { raw, table })
    }
    fn raw(&self) -> *mut c_void {
        self.raw.as_ptr()
    }
    fn table(&self) -> &V {
        unsafe { self.table.as_ref() }
    }
}

impl<V> Drop for Interface<V> {
    fn drop(&mut self) {
        // VST3 interfaces start with the reference-counted FUnknown ABI.
        let unknown = unsafe { self.table.cast::<Unknown>().as_ref() };
        unsafe { (unknown.release)(self.raw()) };
    }
}

struct Module {
    handle: NonNull<c_void>,
    exit: Option<unsafe extern "C" fn() -> bool>,
}

impl Module {
    fn symbol(&self, name: &CStr) -> Result<NonNull<c_void>> {
        NonNull::new(unsafe { libc::dlsym(self.handle.as_ptr(), name.as_ptr()) })
            .ok_or_else(|| format!("VST3 module is missing {}", name.to_string_lossy()))
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        if let Some(exit) = self.exit {
            unsafe { exit() };
        }
        unsafe { libc::dlclose(self.handle.as_ptr()) };
    }
}

pub(super) fn render(identity: &str, rate: u32, task: Task<'_>) -> Result<Vec<PluginParameter>> {
    if identity.len() != 32 || !identity.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Invalid offline VST3 class ID".into());
    }
    let class = std::array::from_fn(|index| {
        u8::from_str_radix(&identity[index * 2..index * 2 + 2], 16)
            .expect("checked hexadecimal class ID")
    });
    let mut module = Module {
        handle: NonNull::new(unsafe {
            libc::dlopen(c"/plugin.so".as_ptr(), libc::RTLD_LOCAL | libc::RTLD_NOW)
        })
        .ok_or("Expected a loadable VST3 library with the supported worker dependencies")?,
        exit: None,
    };
    let enter: unsafe extern "C" fn(*mut c_void) -> bool =
        unsafe { std::mem::transmute(module.symbol(c"ModuleEntry")?.as_ptr()) };
    let exit: unsafe extern "C" fn() -> bool =
        unsafe { std::mem::transmute(module.symbol(c"ModuleExit")?.as_ptr()) };
    let make_factory: unsafe extern "C" fn() -> *mut c_void =
        unsafe { std::mem::transmute(module.symbol(c"GetPluginFactory")?.as_ptr()) };
    if !unsafe { enter(module.handle.as_ptr()) } {
        return Err("VST3 module rejected entry".into());
    }
    module.exit = Some(exit);
    let result = process_factory(unsafe { make_factory() }, class, rate, task);
    module.exit = None;
    let unloaded = unsafe { exit() };
    let parameters = result?;
    if !unloaded {
        return Err("VST3 module rejected exit".into());
    }
    Ok(parameters)
}

fn process_factory(
    raw: *mut c_void,
    class: Id,
    rate: u32,
    task: Task<'_>,
) -> Result<Vec<PluginParameter>> {
    let factory = Interface::<Factory>::new(raw)?;
    let table = factory.table();
    let class_count = unsafe { (table.count)(factory.raw()) };
    if !(1..=256).contains(&class_count) {
        return Err("VST3 module must have between one and 256 factory classes".into());
    }
    let mut matched = false;
    for index in 0..class_count {
        let mut info = ClassInfo {
            identity: [0; 16],
            cardinality: 0,
            category: [0; 32],
            name: [0; 64],
        };
        check(
            unsafe { (table.class)(factory.raw(), index, &mut info) },
            "read the factory class",
        )?;
        let category = info.category.map(|character| character as u8);
        if info.identity == class && category.starts_with(b"Audio Module Class\0") {
            matched = true;
            break;
        }
    }
    if !matched {
        return Err("The VST3 factory has no audio class with the selected ID".into());
    }
    let mut raw_component = null_mut();
    check(
        unsafe { (table.create)(factory.raw(), &class, &COMPONENT, &mut raw_component) },
        "instantiate the effect class",
    )?;
    let component = Interface::<Component>::new(raw_component)?;
    let table = component.table();
    let mut host = &HOST as *const HostApplication;
    let host = (&mut host as *mut *const HostApplication).cast::<c_void>();
    check(
        unsafe { (table.initialize)(component.raw(), host) },
        "initialize the effect",
    )?;
    let result = match task {
        Task::Editor { .. } => Err("VST3 editor review is unsupported".into()),
        Task::Parameters => automation::discover(&factory, &component, host),
        Task::Render { samples, points } => {
            automation::validate(&factory, &component, host, points)
                .and_then(|()| {
                    setup_component(&component, rate, |processor| {
                        process_blocks(processor, samples, points)
                    })
                })
                .map(|()| Vec::new())
        }
        Task::Stream { frames, points } => automation::validate(&factory, &component, host, points)
            .and_then(|()| {
                setup_component(&component, rate, |processor| {
                    check_live_shape(processor)?;
                    super::stream::worker_blocks("VST3", frames, |start, block| {
                        let first = points.partition_point(|point| point.sample < start);
                        let end = start + (block.len() / 8) as u32;
                        let last = points.partition_point(|point| point.sample < end);
                        process_block(processor, block, start, &points[first..last])?;
                        check_live_shape(processor)
                    })
                })
            })
            .map(|()| Vec::new()),
    };
    let terminated = check(
        unsafe { (table.terminate)(component.raw()) },
        "terminate the effect",
    );
    let result = result?;
    terminated?;
    Ok(result)
}

fn setup_component(
    component: &Interface<Component>,
    rate: u32,
    run: impl FnOnce(&Interface<Processor>) -> Result<()>,
) -> Result<()> {
    let table = component.table();
    let raw = component.raw();
    let mut raw_processor = null_mut();
    check(
        unsafe { (table.unknown.query)(raw, &PROCESSOR, &mut raw_processor) },
        "find the audio processor",
    )?;
    let processor = Interface::<Processor>::new(raw_processor)?;
    let dsp = processor.table();
    let process = processor.raw();
    let mut input = STEREO;
    let mut output = STEREO;
    check(
        unsafe { (dsp.set_arrangements)(process, &mut input, 1, &mut output, 1) },
        "configure stereo buses",
    )?;
    check(
        unsafe { (dsp.can_process_size)(process, SAMPLE32) },
        "accept 32-bit float processing",
    )?;
    for direction in [0, 1] {
        if unsafe { (table.bus_count)(raw, 0, direction) } != 1
            || unsafe { (table.bus_count)(raw, 1, direction) } != 0
        {
            return Err(
                "VST3 effect must have one audio bus per direction and no event buses".into(),
            );
        }
        let mut bus = BusInfo {
            media_type: 0,
            direction,
            channels: 0,
            name: [0; 128],
            bus_type: 0,
            flags: 0,
        };
        let mut layout = 0;
        check(
            unsafe { (table.bus_info)(raw, 0, direction, 0, &mut bus) },
            "report its audio bus",
        )?;
        check(
            unsafe { (dsp.get_arrangement)(process, direction, 0, &mut layout) },
            "report its audio layout",
        )?;
        if bus.channels != 2 || bus.bus_type != 0 || layout != STEREO {
            return Err("VST3 effect must report one main stereo input and output".into());
        }
        check(
            unsafe { (table.activate_bus)(raw, 0, direction, 0, 1) },
            "activate its stereo bus",
        )?;
    }
    let mut setup = ProcessSetup {
        mode: OFFLINE,
        sample_size: SAMPLE32,
        maximum_block: BLOCK as i32,
        sample_rate: f64::from(rate),
    };
    check(
        unsafe { (dsp.setup)(process, &mut setup) },
        "configure offline processing",
    )?;
    check(
        unsafe { (table.set_active)(raw, 1) },
        "activate offline processing",
    )?;
    let result = process_active(&processor, run);
    let deactivated = check(
        unsafe { (table.set_active)(raw, 0) },
        "deactivate offline processing",
    );
    result.and(deactivated)
}

fn process_active(
    processor: &Interface<Processor>,
    run: impl FnOnce(&Interface<Processor>) -> Result<()>,
) -> Result<()> {
    let dsp = processor.table();
    let raw = processor.raw();
    check_live_shape(processor)?;
    check(
        unsafe { (dsp.set_processing)(raw, 1) },
        "start offline processing",
    )?;
    let result = run(processor);
    let stopped = check(
        unsafe { (dsp.set_processing)(raw, 0) },
        "stop offline processing",
    );
    result.and(stopped)
}

fn check_live_shape(processor: &Interface<Processor>) -> Result<()> {
    let dsp = processor.table();
    let raw = processor.raw();
    if unsafe { (dsp.latency)(raw) } != 0 || unsafe { (dsp.tail)(raw) } != 0 {
        return Err("VST3 effect must have no reported latency or tail".into());
    }
    Ok(())
}

fn process_blocks(
    processor: &Interface<Processor>,
    samples: &mut [u8],
    points: &[AutomationPoint],
) -> Result<()> {
    let mut pending = points;
    for (index, block) in samples.chunks_mut(BLOCK * 8).enumerate() {
        let frames = block.len() / 8;
        let start = (index * BLOCK) as u32;
        let count = pending.partition_point(|point| point.sample < start + frames as u32);
        let (block_points, remaining) = pending.split_at(count);
        pending = remaining;
        process_block(processor, block, start, block_points)?;
    }
    Ok(())
}

fn process_block(
    processor: &Interface<Processor>,
    block: &mut [u8],
    start: u32,
    block_points: &[AutomationPoint],
) -> Result<()> {
    let mut dry = [[0.0_f32; BLOCK]; 2];
    let mut wet = [[0.0_f32; BLOCK]; 2];
    let frames = block.len() / 8;
    let mut changes = automation::Changes::new(block_points, start);
    for (frame, stereo) in block.chunks_exact(8).enumerate() {
        dry[0][frame] = f32::from_le_bytes(stereo[..4].try_into().expect("float sample"));
        dry[1][frame] = f32::from_le_bytes(stereo[4..].try_into().expect("float sample"));
    }
    let mut input = dry.each_mut().map(|channel| channel.as_mut_ptr());
    let mut output = wet.each_mut().map(|channel| {
        channel[..frames].fill(f32::NAN);
        channel.as_mut_ptr()
    });
    let mut source = AudioBuffers {
        channels: 2,
        silence: 0,
        planes: input.as_mut_ptr(),
    };
    let mut destination = AudioBuffers {
        channels: 2,
        silence: 0,
        planes: output.as_mut_ptr(),
    };
    let mut data = ProcessData {
        mode: OFFLINE,
        sample_size: SAMPLE32,
        frames: frames as i32,
        input_count: 1,
        output_count: 1,
        input: &mut source,
        output: &mut destination,
        input_parameters: changes.raw(),
        output_parameters: null_mut(),
        input_events: null_mut(),
        output_events: null_mut(),
        context: null_mut(),
    };
    check(
        unsafe { (processor.table().process)(processor.raw(), &mut data) },
        "render an audio block",
    )?;
    for (frame, stereo) in block.chunks_exact_mut(8).enumerate() {
        for (channel, bytes) in stereo.chunks_exact_mut(4).enumerate() {
            let sample = if destination.silence & (1 << channel) != 0 {
                0.0
            } else {
                wet[channel][frame]
            };
            if !sample.is_finite() {
                return Err("VST3 effect returned incomplete or non-finite audio".into());
            }
            bytes.copy_from_slice(&sample.to_le_bytes());
        }
    }
    Ok(())
}

fn check(status: Status, operation: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("VST3 could not {operation} (status {status})"))
    }
}
