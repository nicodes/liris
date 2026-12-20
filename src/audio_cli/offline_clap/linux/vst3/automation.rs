use std::{collections::BTreeMap, ptr::from_mut};

use liris::plugin_bounce::{AutomationPoint, PLUGIN_PARAM_MAX_COUNT, PluginParameter};

use super::super::metadata_text;

use super::{
    Component, Factory, Id, Interface, Status, UNKNOWN, Unknown, c_void, check, id, null_mut,
};
use crate::Result;

const CONTROLLER: Id = id([0xdcd7bbe3, 0x7742448d, 0xa874aacc, 0x979c759e]);
const PARAMETER_CHANGES: Id = id([0xa4779663, 0x0bb64a56, 0xb44384a8, 0x466feb9d]);
const PARAMETER_QUEUE: Id = id([0x01263a18, 0xed074f6f, 0x98c9d356, 0x4686f9ba]);

#[repr(C)]
struct Controller {
    unknown: Unknown,
    initialize: unsafe extern "C" fn(*mut c_void, *mut c_void) -> Status,
    terminate: unsafe extern "C" fn(*mut c_void) -> Status,
    set_component_state: unsafe extern "C" fn(*mut c_void, *mut c_void) -> Status,
    set_state: unsafe extern "C" fn(*mut c_void, *mut c_void) -> Status,
    get_state: unsafe extern "C" fn(*mut c_void, *mut c_void) -> Status,
    count: unsafe extern "C" fn(*mut c_void) -> i32,
    info: unsafe extern "C" fn(*mut c_void, i32, *mut ParameterInfo) -> Status,
}

#[repr(C)]
struct ParameterInfo {
    id: u32,
    title: [u16; 128],
    short_title: [u16; 128],
    units: [u16; 128],
    step_count: i32,
    default_normalized: f64,
    unit_id: i32,
    flags: i32,
}

pub(super) fn validate(
    factory: &Interface<Factory>,
    component: &Interface<Component>,
    host: *mut c_void,
    points: &[AutomationPoint],
) -> Result<()> {
    if points.is_empty() {
        return Ok(());
    }
    with_controller(factory, component, host, |controller| {
        validate_points(controller, points)
    })
}

pub(super) fn discover(
    factory: &Interface<Factory>,
    component: &Interface<Component>,
    host: *mut c_void,
) -> Result<Vec<PluginParameter>> {
    with_controller(factory, component, host, |controller| {
        parameter_info_map(controller)?
            .values()
            .map(parameter_report)
            .collect()
    })
}

fn with_controller<T>(
    factory: &Interface<Factory>,
    component: &Interface<Component>,
    host: *mut c_void,
    action: impl FnOnce(&Interface<Controller>) -> Result<T>,
) -> Result<T> {
    let raw = component.raw();
    let table = component.table();
    let mut controller = null_mut();
    if unsafe { (table.unknown.query)(raw, &CONTROLLER, &mut controller) } == 0 {
        return action(&Interface::<Controller>::new(controller)?);
    }

    let mut class = [0; 16];
    check(
        unsafe { (table.controller_id)(raw, &mut class) },
        "find the edit controller for automation",
    )?;
    check(
        unsafe { (factory.table().create)(factory.raw(), &class, &CONTROLLER, &mut controller) },
        "instantiate the edit controller for automation",
    )?;
    let controller = Interface::<Controller>::new(controller)?;
    let raw = controller.raw();
    let table = controller.table();
    check(
        unsafe { (table.initialize)(raw, host) },
        "initialize the edit controller",
    )?;
    let result = action(&controller);
    let terminated = check(
        unsafe { (table.terminate)(raw) },
        "terminate the edit controller",
    );
    let result = result?;
    terminated?;
    Ok(result)
}

fn parameter_info_map(controller: &Interface<Controller>) -> Result<BTreeMap<u32, ParameterInfo>> {
    let raw = controller.raw();
    let table = controller.table();
    let count = unsafe { (table.count)(raw) };
    if !(0..=PLUGIN_PARAM_MAX_COUNT as i32).contains(&count) {
        return Err("VST3 returned an invalid parameter count".into());
    }
    let mut declared = BTreeMap::new();
    for index in 0..count {
        let mut info = std::mem::MaybeUninit::<ParameterInfo>::zeroed();
        check(
            unsafe { (table.info)(raw, index, info.as_mut_ptr()) },
            "read parameter metadata",
        )?;
        let info = unsafe { info.assume_init() };
        if declared.insert(info.id, info).is_some() {
            return Err("VST3 returned duplicate parameter IDs".into());
        }
    }
    Ok(declared)
}

fn parameter_report(info: &ParameterInfo) -> Result<PluginParameter> {
    if info.step_count < 0 {
        return Err(format!("Invalid step count for VST3 parameter {}", info.id));
    }
    let text = |input: &[u16], max| {
        metadata_text(
            char::decode_utf16(input.iter().copied())
                .map(|character| character.unwrap_or(char::REPLACEMENT_CHARACTER)),
            max,
        )
    };
    Ok(PluginParameter {
        id: info.id,
        name: text(&info.title, 160),
        unit: text(&info.units, 80),
        module: String::new(),
        minimum: 0.0,
        maximum: 1.0,
        default: info.default_normalized,
        step: (info.step_count > 0).then(|| 1.0 / f64::from(info.step_count)),
        automatable: info.flags & 1 != 0,
        read_only: info.flags & 2 != 0,
        hidden: info.flags & (1 << 4) != 0,
        bypass: info.flags & (1 << 16) != 0,
        native_flags: info.flags as u32,
    })
}

fn validate_points(controller: &Interface<Controller>, points: &[AutomationPoint]) -> Result<()> {
    let declared = parameter_info_map(controller)?;
    for point in points {
        let info = declared
            .get(&point.parameter)
            .ok_or_else(|| format!("Unknown VST3 parameter {}", point.parameter))?;
        let step = point.value * f64::from(info.step_count);
        if info.flags & 1 == 0
            || info.flags & 2 != 0
            || info.step_count < 0
            || (step - step.round()).abs() > 1e-9
        {
            return Err(format!(
                "VST3 parameter {} does not accept automation value {}",
                point.parameter, point.value
            ));
        }
    }
    Ok(())
}

#[repr(C)]
struct ChangesTable {
    unknown: Unknown,
    count: extern "C" fn(*mut Changes) -> i32,
    data: extern "C" fn(*mut Changes, i32) -> *mut c_void,
    add: extern "C" fn(*mut Changes, *const u32, *mut i32) -> *mut c_void,
}

#[repr(C)]
struct QueueTable {
    unknown: Unknown,
    parameter: extern "C" fn(*mut Queue) -> u32,
    count: extern "C" fn(*mut Queue) -> i32,
    point: extern "C" fn(*mut Queue, i32, *mut i32, *mut f64) -> Status,
    add: extern "C" fn(*mut Queue, i32, f64, *mut i32) -> Status,
}

#[repr(C)]
pub(super) struct Changes {
    table: &'static ChangesTable,
    queues: Vec<Queue>,
}

#[repr(C)]
struct Queue {
    table: &'static QueueTable,
    parameter: u32,
    points: Vec<(i32, f64)>,
}

impl Changes {
    pub(super) fn new(points: &[AutomationPoint], start: u32) -> Self {
        let mut queues = BTreeMap::<u32, Vec<_>>::new();
        for point in points {
            queues
                .entry(point.parameter)
                .or_default()
                .push(((point.sample - start) as i32, point.value));
        }
        let queues = queues
            .into_iter()
            .map(|(parameter, points)| Queue {
                table: &QUEUE,
                parameter,
                points,
            })
            .collect();
        Self {
            table: &CHANGES,
            queues,
        }
    }

    pub(super) fn raw(&mut self) -> *mut c_void {
        if self.queues.is_empty() {
            null_mut()
        } else {
            from_mut(self).cast()
        }
    }
}

// The worker owns these interfaces for one process call. The plug-in borrows
// them and cannot add to host-supplied changes.
fn query(
    this: *mut c_void,
    identity: *const Id,
    output: *mut *mut c_void,
    interface: Id,
) -> Status {
    unsafe {
        *output = null_mut();
        if identity
            .as_ref()
            .is_some_and(|id| *id == UNKNOWN || *id == interface)
        {
            *output = this;
            0
        } else {
            -1
        }
    }
}

unsafe extern "C" fn changes_query(
    this: *mut c_void,
    identity: *const Id,
    output: *mut *mut c_void,
) -> Status {
    query(this, identity, output, PARAMETER_CHANGES)
}

unsafe extern "C" fn queue_query(
    this: *mut c_void,
    identity: *const Id,
    output: *mut *mut c_void,
) -> Status {
    query(this, identity, output, PARAMETER_QUEUE)
}

unsafe extern "C" fn borrowed_ref(_: *mut c_void) -> u32 {
    1
}

static CHANGES: ChangesTable = ChangesTable {
    unknown: Unknown {
        query: changes_query,
        retain: borrowed_ref,
        release: borrowed_ref,
    },
    count: changes_count,
    data: changes_data,
    add: changes_add,
};

static QUEUE: QueueTable = QueueTable {
    unknown: Unknown {
        query: queue_query,
        retain: borrowed_ref,
        release: borrowed_ref,
    },
    parameter: queue_parameter,
    count: queue_count,
    point: queue_point,
    add: queue_add,
};

extern "C" fn changes_count(this: *mut Changes) -> i32 {
    unsafe { (*this).queues.len() as i32 }
}

extern "C" fn changes_data(this: *mut Changes, index: i32) -> *mut c_void {
    let changes = unsafe { &mut *this };
    changes
        .queues
        .get_mut(index as usize)
        .map_or(null_mut(), |queue| from_mut(queue).cast())
}

extern "C" fn changes_add(_: *mut Changes, _: *const u32, _: *mut i32) -> *mut c_void {
    null_mut()
}

extern "C" fn queue_parameter(this: *mut Queue) -> u32 {
    unsafe { (*this).parameter }
}

extern "C" fn queue_count(this: *mut Queue) -> i32 {
    unsafe { (*this).points.len() as i32 }
}

extern "C" fn queue_point(
    this: *mut Queue,
    index: i32,
    sample: *mut i32,
    value: *mut f64,
) -> Status {
    let queue = unsafe { &*this };
    if let Some(&(offset, normalized)) = queue.points.get(index as usize) {
        unsafe {
            *sample = offset;
            *value = normalized;
        }
        0
    } else {
        -1
    }
}

extern "C" fn queue_add(_: *mut Queue, _: i32, _: f64, _: *mut i32) -> Status {
    -1
}
