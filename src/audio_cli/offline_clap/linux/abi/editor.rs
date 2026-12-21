//! CLAP embedded X11 editor inspection on the isolated worker's main thread.
use std::{
    ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void},
    io::Write,
    mem::MaybeUninit,
    ptr::{NonNull, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use super::super::display::ADDRESS;
use super::{Module, Params, Plugin, parameter_info_map, parameter_report};
use crate::{
    Result,
    audio::offline_clap::editor::{MAX_METADATA, View, rgb_len},
};

type Extension = unsafe extern "C" fn(*const Plugin, *const c_char) -> *const c_void;
type Window = c_ulong;

#[repr(C)]
struct EditorWindow {
    api: *const c_char,
    xid: Window,
}

#[repr(C)]
struct Gui {
    is_api_supported: Option<unsafe extern "C" fn(*const Plugin, *const c_char, bool) -> bool>,
    get_preferred_api:
        Option<unsafe extern "C" fn(*const Plugin, *mut *const c_char, *mut bool) -> bool>,
    create: Option<unsafe extern "C" fn(*const Plugin, *const c_char, bool) -> bool>,
    destroy: Option<unsafe extern "C" fn(*const Plugin)>,
    set_scale: Option<unsafe extern "C" fn(*const Plugin, f64) -> bool>,
    get_size: Option<unsafe extern "C" fn(*const Plugin, *mut u32, *mut u32) -> bool>,
    can_resize: Option<unsafe extern "C" fn(*const Plugin) -> bool>,
    get_resize_hints: Option<unsafe extern "C" fn(*const Plugin, *mut c_void) -> bool>,
    adjust_size: Option<unsafe extern "C" fn(*const Plugin, *mut u32, *mut u32) -> bool>,
    set_size: Option<unsafe extern "C" fn(*const Plugin, u32, u32) -> bool>,
    set_parent: Option<unsafe extern "C" fn(*const Plugin, *const EditorWindow) -> bool>,
    set_transient: Option<unsafe extern "C" fn(*const Plugin, *const EditorWindow) -> bool>,
    suggest_title: Option<unsafe extern "C" fn(*const Plugin, *const c_char)>,
    show: Option<unsafe extern "C" fn(*const Plugin) -> bool>,
    hide: Option<unsafe extern "C" fn(*const Plugin) -> bool>,
}

#[repr(C)]
struct EditorParams {
    metadata: Params,
    get_value: Option<unsafe extern "C" fn(*const Plugin, u32, *mut f64) -> bool>,
}

pub(in crate::audio_cli::offline_clap::linux) struct EditorCapture {
    view: View,
    rgb: Vec<u8>,
}

impl EditorCapture {
    pub(in crate::audio_cli::offline_clap::linux) fn write(
        self,
        mut out: impl Write,
    ) -> Result<()> {
        let view = serde_json::to_vec(&self.view).map_err(|error| error.to_string())?;
        if view.len() > MAX_METADATA {
            return Err("CLAP editor parameters exceed the report limit".into());
        }
        out.write_all(&(view.len() as u32).to_le_bytes())
            .and_then(|()| out.write_all(&view))
            .and_then(|()| out.write_all(&self.rgb))
            .map_err(|error| error.to_string())
    }
}

pub(super) fn capture(
    plugin: &Plugin,
    extension: Extension,
    callback_requested: &AtomicBool,
) -> Result<EditorCapture> {
    let gui = unsafe {
        extension(plugin, c"clap.gui".as_ptr())
            .cast::<Gui>()
            .as_ref()
    }
    .ok_or("Selected CLAP effect does not provide a native editor")?;
    let supported = gui
        .is_api_supported
        .ok_or("CLAP editor is missing its API check")?;
    if !unsafe { supported(plugin, c"x11".as_ptr(), false) } {
        return Err("Selected CLAP editor does not support embedded X11".into());
    }
    let create = gui.create.ok_or("CLAP editor is missing create")?;
    let destroy = gui.destroy.ok_or("CLAP editor is missing destroy")?;
    let get_size = gui.get_size.ok_or("CLAP editor is missing get_size")?;
    let parent = gui.set_parent.ok_or("CLAP editor is missing set_parent")?;
    let show = gui.show.ok_or("CLAP editor is missing show")?;
    let hide = gui.hide.ok_or("CLAP editor is missing hide")?;
    let x = Xlib::connect()?;
    if !unsafe { create(plugin, c"x11".as_ptr(), false) } {
        return Err("CLAP editor could not create its embedded X11 view".into());
    }
    let result = (|| {
        let (mut width, mut height) = (0, 0);
        if !unsafe { get_size(plugin, &mut width, &mut height) } {
            return Err("CLAP editor could not report its embedded dimensions".into());
        }
        let len = rgb_len(width, height)?;
        let window = x.window(width, height)?;
        let native = EditorWindow {
            api: c"x11".as_ptr(),
            xid: window,
        };
        if !unsafe { parent(plugin, &native) } || !unsafe { show(plugin) } {
            return Err("CLAP editor could not attach and show its embedded X11 view".into());
        }
        let captured = (|| {
            let rgb = x.capture(window, width, height, len, || {
                if callback_requested.swap(false, Ordering::AcqRel) {
                    let callback = plugin
                        .on_main_thread
                        .ok_or("CLAP editor requested a missing main-thread callback")?;
                    unsafe { callback(plugin) };
                }
                Ok(())
            })?;
            let info = parameter_info_map(plugin, extension)?;
            let mut parameters = Vec::with_capacity(info.len());
            let mut values = Vec::with_capacity(info.len());
            let read = unsafe {
                extension(plugin, c"clap.params".as_ptr())
                    .cast::<EditorParams>()
                    .as_ref()
            }
            .and_then(|params| params.get_value);
            for entry in info.values() {
                let mut value = f64::NAN;
                let current = read.and_then(|read| {
                    unsafe { read(plugin, entry.id, &mut value) }.then_some(value)
                });
                if current.is_some_and(|value| {
                    !value.is_finite() || !(entry.min..=entry.max).contains(&value)
                }) {
                    return Err(
                        "CLAP editor reported a parameter value outside its declared finite bounds"
                            .into(),
                    );
                }
                parameters.push(parameter_report(entry));
                values.push(current);
            }
            Ok(EditorCapture {
                view: View {
                    width,
                    height,
                    parameters,
                    values,
                },
                rgb,
            })
        })();
        if !unsafe { hide(plugin) } && captured.is_ok() {
            return Err("CLAP editor failed to close its embedded view".into());
        }
        captured
    })();
    unsafe { destroy(plugin) };
    result
}

struct Xlib {
    library: Module,
    display: NonNull<c_void>,
}

type Open = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void) -> c_int;
type DefaultRoot = unsafe extern "C" fn(*mut c_void) -> Window;
type CreateWindow = unsafe extern "C" fn(
    *mut c_void,
    Window,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_uint,
    c_ulong,
    c_ulong,
) -> Window;
type Map = unsafe extern "C" fn(*mut c_void, Window) -> c_int;
type Sync = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type Children = unsafe extern "C" fn(
    *mut c_void,
    Window,
    *mut Window,
    *mut Window,
    *mut *mut Window,
    *mut c_uint,
) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void) -> c_int;
type GetAttributes = unsafe extern "C" fn(*mut c_void, Window, *mut WindowAttributes) -> c_int;
type GetImage = unsafe extern "C" fn(
    *mut c_void,
    Window,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_ulong,
    c_int,
) -> *mut XImage;
type GetPixel = unsafe extern "C" fn(*mut XImage, c_int, c_int) -> c_ulong;
type FreeImage = unsafe extern "C" fn(*mut XImage) -> c_int;

// XWindowAttributes from Xlib. XGetWindowAttributes writes this entire struct.
#[repr(C)]
struct WindowAttributes {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    depth: c_int,
    visual: *mut c_void,
    root: Window,
    class: c_int,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    colormap: c_ulong,
    map_installed: c_int,
    map_state: c_int,
    all_event_masks: c_long,
    your_event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    screen: *mut c_void,
}

// Prefix of XImage, through the component masks. The remainder is owned by Xlib.
#[repr(C)]
struct XImage {
    width: c_int,
    height: c_int,
    offset: c_int,
    format: c_int,
    data: *mut c_char,
    byte_order: c_int,
    bitmap_unit: c_int,
    bitmap_bit_order: c_int,
    bitmap_pad: c_int,
    depth: c_int,
    bytes_per_line: c_int,
    bits_per_pixel: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
}

fn symbol<T: Copy>(library: &Module, name: &CStr) -> Result<T> {
    let pointer = unsafe { libc::dlsym(library.0.as_ptr(), name.as_ptr()) };
    if pointer.is_null() {
        return Err(format!(
            "Isolated X11 runtime is missing {}",
            name.to_string_lossy()
        ));
    }
    // Each caller declares the exact signature of this verified Xlib symbol.
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

impl Xlib {
    fn connect() -> Result<Self> {
        let library = Module(
            NonNull::new(unsafe {
                libc::dlopen(
                    c"/usr/lib/x86_64-linux-gnu/libX11.so.6".as_ptr(),
                    libc::RTLD_LOCAL | libc::RTLD_NOW,
                )
            })
            .ok_or("Could not load the isolated X11 runtime libraries")?,
        );
        let open: Open = symbol(&library, c"XOpenDisplay")?;
        // Resolve the cleanup symbol before accepting ownership.
        let _: Close = symbol(&library, c"XCloseDisplay")?;
        let timeout = Instant::now() + Duration::from_secs(1);
        loop {
            if let Some(display) = NonNull::new(unsafe { open(ADDRESS.as_ptr()) }) {
                return Ok(Self { library, display });
            }
            if Instant::now() >= timeout {
                return Err("Could not authenticate to the disposable X11 editor display".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn window(&self, width: u32, height: u32) -> Result<Window> {
        let root: DefaultRoot = symbol(&self.library, c"XDefaultRootWindow")?;
        let create: CreateWindow = symbol(&self.library, c"XCreateSimpleWindow")?;
        let map: Map = symbol(&self.library, c"XMapWindow")?;
        let sync: Sync = symbol(&self.library, c"XSync")?;
        let display = self.display.as_ptr();
        let window = unsafe { create(display, root(display), 0, 0, width, height, 0, 0, 0) };
        if window == 0 {
            return Err("Could not create the native editor's disposable X11 parent".into());
        }
        unsafe {
            map(display, window);
            sync(display, 0);
        }
        Ok(window)
    }

    fn capture(
        &self,
        window: Window,
        width: u32,
        height: u32,
        len: usize,
        callback: impl Fn() -> Result<()>,
    ) -> Result<Vec<u8>> {
        let start = Instant::now();
        let settle = start + Duration::from_millis(200);
        let timeout = start + Duration::from_millis(750);
        let mut previous: Option<(Window, Vec<u8>)> = None;
        let mut saw_embedded_window = false;
        while Instant::now() < timeout {
            callback()?;
            if Instant::now() >= settle {
                if let Some(child) = self.viewable_editor(window, width, height)? {
                    saw_embedded_window = true;
                    let rgb = self.read_pixels(child, width, height, len)?;
                    if Instant::now() >= timeout {
                        break;
                    }
                    if previous
                        .as_ref()
                        .is_some_and(|(window, pixels)| *window == child && pixels == &rgb)
                    {
                        return Ok(rgb);
                    }
                    previous = Some((child, rgb));
                } else {
                    previous = None;
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
        if saw_embedded_window {
            Err("The embedded CLAP editor did not produce a stable snapshot within 750 ms".into())
        } else {
            Err(
                "No viewable embedded CLAP editor matched the declared dimensions within 750 ms"
                    .into(),
            )
        }
    }

    fn viewable_editor(&self, window: Window, width: u32, height: u32) -> Result<Option<Window>> {
        const MAX_CHILDREN: u32 = 64;
        const INPUT_OUTPUT: c_int = 1;
        const IS_VIEWABLE: c_int = 2;
        let query: Children = symbol(&self.library, c"XQueryTree")?;
        let free: Free = symbol(&self.library, c"XFree")?;
        let attributes: GetAttributes = symbol(&self.library, c"XGetWindowAttributes")?;
        let display = self.display.as_ptr();
        let (mut root, mut parent, mut children, mut count) = (0, 0, null_mut(), 0);
        let ok = unsafe {
            query(
                display,
                window,
                &mut root,
                &mut parent,
                &mut children,
                &mut count,
            )
        };
        let result = (|| {
            if ok == 0 || count != 0 && children.is_null() {
                return Err("Could not inspect the CLAP editor's embedded X11 window".into());
            }
            if count > MAX_CHILDREN {
                return Err("The CLAP editor exceeded the 64 embedded X11 child limit".into());
            }
            if count == 0 {
                return Ok(None);
            }
            let mut editor = None;
            let children = unsafe { std::slice::from_raw_parts(children, count as usize) };
            for &child in children {
                let mut info = MaybeUninit::uninit();
                if unsafe { attributes(display, child, info.as_mut_ptr()) } == 0 {
                    return Err("Could not read the CLAP editor's X11 child geometry".into());
                }
                let info = unsafe { info.assume_init() };
                if info.class != INPUT_OUTPUT || info.map_state != IS_VIEWABLE {
                    continue;
                }
                if editor.is_some()
                    || info.x != 0
                    || info.y != 0
                    || info.width != width as c_int
                    || info.height != height as c_int
                    || info.border_width != 0
                    || info.depth != 24
                {
                    return Ok(None);
                }
                editor = Some(child);
            }
            Ok(editor)
        })();
        if !children.is_null() {
            unsafe { free(children.cast()) };
        }
        result
    }

    fn read_pixels(&self, window: Window, width: u32, height: u32, len: usize) -> Result<Vec<u8>> {
        let image: GetImage = symbol(&self.library, c"XGetImage")?;
        let pixel: GetPixel = symbol(&self.library, c"XGetPixel")?;
        let destroy: FreeImage = symbol(&self.library, c"XDestroyImage")?;
        let raw = NonNull::new(unsafe {
            image(
                self.display.as_ptr(),
                window,
                0,
                0,
                width,
                height,
                c_ulong::MAX,
                2,
            )
        })
        .ok_or("Could not capture the embedded CLAP editor pixels")?;
        let frame = unsafe { raw.as_ref() };
        if frame.width != width as c_int
            || frame.height != height as c_int
            || [frame.red_mask, frame.green_mask, frame.blue_mask] != [0xff0000, 0xff00, 0xff]
        {
            unsafe { destroy(raw.as_ptr()) };
            return Err("Unsupported native editor capture pixel layout".into());
        }
        let mut rgb = Vec::with_capacity(len);
        for y in 0..height as c_int {
            for x in 0..width as c_int {
                let value = unsafe { pixel(raw.as_ptr(), x, y) };
                rgb.extend([(value >> 16) as u8, (value >> 8) as u8, value as u8]);
            }
        }
        unsafe { destroy(raw.as_ptr()) };
        Ok(rgb)
    }
}

impl Drop for Xlib {
    fn drop(&mut self) {
        if let Ok(close) = symbol::<Close>(&self.library, c"XCloseDisplay") {
            // XCloseDisplay releases the worker's parent window.
            unsafe { close(self.display.as_ptr()) };
        }
    }
}
