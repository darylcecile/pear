//! `runtime/ui/pear_ui.h`. The C caller supplies readable input buffers and
//! writable output buffers for this call. Opaque handles are never dereferenced.
use crate::a11y::{self, Issue};
use crate::model::*;
use crate::scene::{Rect, Rgba};
use crate::session::{MAX_PAINT, MAX_TEXT, Result, Session, validate_rows};
use crate::window::{Window, key_input};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

type Handle = *mut c_void;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Text {
    data: *const u8,
    length: usize,
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Self {
            data: s.as_ptr(),
            length: s.len(),
        }
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct CLook {
    background: u64,
    color: u64,
    border_color: u64,
    opacity: f32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct CStyle {
    set: u32,
    padding_x: f32,
    padding_y: f32,
    gap: f32,
    width: f32,
    height: f32,
    min_width: f32,
    max_width: f32,
    min_height: f32,
    max_height: f32,
    grow: f32,
    radius: f32,
    border: f32,
    shadow: f32,
    opacity: f32,
    text_size: f32,
    align: u32,
    justify: u32,
    weight: u32,
    animate_ms: u32,
    background: u64,
    color: u64,
    border_color: u64,
    hover: CLook,
    press: CLook,
    focus: CLook,
}

// C enum discriminants must be checked before they can become Rust enums.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct CNode {
    kind: u32,
    role: u32,
    flags: u32,
    level: u32,
    text: Text,
    label: Text,
    description: Text,
    hint: Text,
    style: *const CStyle,
    content: u64,
    value: f64,
    minimum: f64,
    maximum: f64,
    step: f64,
}

#[derive(Default)]
#[repr(C)]
struct CEvent {
    kind: u32,
    text: Text,
    value: f64,
    x: f32,
    y: f32,
    pressed: u32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct CPaint {
    kind: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke: f32,
    size: f32,
    color: u64,
    text: Text,
}

#[repr(C)]
struct CAccessible {
    id: u64,
    depth: u32,
    role: u32,
    flags: u32,
    level: u32,
    focused: u32,
    name: Text,
    description: Text,
    value: Text,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[repr(C)]
struct CIssue {
    id: u64,
    code: Text,
    message: Text,
    name: Text,
}

fn check<T>(p: *const T) -> Result<()> {
    if p.is_null() || !p.is_aligned() {
        return Err("null or misaligned UI pointer".into());
    }
    Ok(())
}

unsafe fn slice<'a, T>(p: *const T, n: usize, limit: usize) -> Result<&'a [T]> {
    if n == 0 {
        return Ok(&[]);
    }
    if n > limit || n > isize::MAX as usize / std::mem::size_of::<T>().max(1) {
        return Err(format!("UI input length exceeds {limit}"));
    }
    check(p)?;
    // SAFETY: caller provides n initialized elements for this call.
    Ok(unsafe { std::slice::from_raw_parts(p, n) })
}

unsafe fn read<T: Copy>(p: *const T) -> Result<T> {
    check(p)?;
    // SAFETY: caller provides an initialized C value; T has no invalid tags.
    Ok(unsafe { p.read() })
}

unsafe fn write<T>(p: *mut T, value: T) -> Result<()> {
    check(p)?;
    // SAFETY: caller provides space for one T.
    unsafe { p.write(value) };
    Ok(())
}

impl Text {
    unsafe fn copy<T: for<'a> From<&'a str>>(self) -> Result<T> {
        // SAFETY: the C caller supplies this readable byte range; slice checks its length.
        let bytes = unsafe { slice(self.data, self.length, MAX_TEXT)? };
        std::str::from_utf8(bytes)
            .map(T::from)
            .map_err(|_| "UI text must be UTF-8".into())
    }

    unsafe fn shared(self) -> Result<Arc<str>> {
        static EMPTY: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));
        if self.length == 0 {
            return Ok(EMPTY.clone());
        }
        // SAFETY: the input text follows the same readable-buffer contract as copy.
        unsafe { self.copy() }
    }
}

fn color(raw: u64) -> Result<Option<Color>> {
    use Token::*;
    const TOKENS: [Token; 12] = [
        Background, Surface, Raised, Text, Muted, Accent, OnAccent, Danger, OnDanger, Border,
        Focus, Track,
    ];
    if raw == 0 {
        return Ok(None);
    }
    if raw >> 40 == 1 && (1..=12).contains(&(raw ^ (1 << 40))) {
        return Ok(Some(Color::Theme(TOKENS[(raw as u32 - 1) as usize])));
    }
    if raw >> 32 == 2 << 8 {
        return Ok(Some(Color::Fixed(Rgba(
            (raw as u32).to_be_bytes().map(|b| f32::from(b) / 255.),
        ))));
    }
    Err("invalid UI color or theme token".into())
}

fn align(raw: u32) -> Result<Align> {
    [
        Align::Start,
        Align::Center,
        Align::End,
        Align::Stretch,
        Align::Between,
    ]
    .get(raw as usize)
    .copied()
    .ok_or_else(|| "invalid UI alignment".into())
}

impl CLook {
    fn convert(self) -> Result<Look> {
        if !self.opacity.is_finite() || self.opacity > 1. {
            return Err("invalid UI look opacity".into());
        }
        Ok(Look {
            background: color(self.background)?,
            color: color(self.color)?,
            border_color: color(self.border_color)?,
            opacity: (self.opacity >= 0.).then_some(self.opacity),
        })
    }
}

impl CStyle {
    fn convert(self) -> Result<Style> {
        let set = |bit: u32| self.set & (1 << bit) != 0;
        let sizes = [
            self.padding_x,
            self.padding_y,
            self.gap,
            self.width,
            self.height,
            self.min_width,
            self.max_width,
            self.min_height,
            self.max_height,
            self.grow,
            self.radius,
            self.border,
            self.shadow,
        ];
        if self.set >> 19 != 0
            || sizes.iter().any(|x| !(0.0..=1_000_000.).contains(x))
            || !(0.0..=1.).contains(&self.opacity)
            || !(0.0..=512.).contains(&self.text_size)
            || (set(16) && self.text_size < 1.)
            || (set(17) && !(1..=1000).contains(&self.weight))
            || (set(5) && set(6) && self.min_width > self.max_width)
            || (set(7) && set(8) && self.min_height > self.max_height)
            || self.animate_ms > 60_000
        {
            return Err(
                "invalid UI style: check dimensions, opacity, text size, weight and duration"
                    .into(),
            );
        }
        Ok(Style {
            padding_x: set(0).then_some(self.padding_x),
            padding_y: set(1).then_some(self.padding_y),
            gap: set(2).then_some(self.gap),
            width: set(3).then_some(self.width),
            height: set(4).then_some(self.height),
            min_width: set(5).then_some(self.min_width),
            max_width: set(6).then_some(self.max_width),
            min_height: set(7).then_some(self.min_height),
            max_height: set(8).then_some(self.max_height),
            grow: set(9).then_some(self.grow),
            align: set(10).then_some(align(self.align)?),
            justify: set(11).then_some(align(self.justify)?),
            radius: set(12).then_some(self.radius),
            border: set(13).then_some(self.border),
            shadow: set(14).then_some(self.shadow),
            text_size: set(16).then_some(self.text_size),
            weight: set(17).then_some(self.weight),
            animate_ms: set(18).then_some(self.animate_ms),
            look: Look {
                background: color(self.background)?,
                color: color(self.color)?,
                border_color: color(self.border_color)?,
                opacity: set(15).then_some(self.opacity),
            },
            hover: self.hover.convert()?,
            press: self.press.convert()?,
            focus: self.focus.convert()?,
        })
    }
}

impl CNode {
    unsafe fn convert(self) -> Result<NodeSpec> {
        let kind = [
            Kind::Column,
            Kind::Row,
            Kind::Stack,
            Kind::Scroll,
            Kind::Lazy,
            Kind::Text,
            Kind::Input,
            Kind::Canvas,
        ]
        .get(self.kind as usize)
        .copied()
        .ok_or("invalid UI node kind")?;
        let role = [
            Role::None,
            Role::Group,
            Role::Text,
            Role::Heading,
            Role::Button,
            Role::Checkbox,
            Role::Switch,
            Role::TextInput,
            Role::Slider,
            Role::List,
            Role::ListItem,
            Role::Image,
            Role::Link,
            Role::Progress,
            Role::Status,
            Role::Alert,
        ]
        .get(self.role as usize)
        .copied()
        .ok_or("invalid UI role")?;
        if self.flags > 255 || self.level > 6 || (role == Role::Heading && self.level == 0) {
            return Err("invalid UI flags or heading level".into());
        }
        let flag = |bit: u32| self.flags & bit != 0;
        let range = Range {
            value: self.value,
            minimum: self.minimum,
            maximum: self.maximum,
            step: self.step,
        };
        if ![self.value, self.minimum, self.maximum, self.step]
            .iter()
            .all(|x| x.is_finite())
        {
            return Err("UI node values must be finite".into());
        }
        if kind == Kind::Lazy {
            validate_rows(self.value as u64, self.step)?;
            if [self.value, self.minimum, self.maximum]
                .iter()
                .any(|x| x.fract() != 0.)
                || self.minimum < 0.
                || self.maximum < self.minimum
                || self.maximum > self.value
            {
                return Err("invalid lazy list row range".into());
            }
        } else if matches!(role, Role::Slider | Role::Progress) {
            let span = self.maximum - self.minimum;
            if !span.is_finite()
                || span <= 0.
                || !(self.minimum..=self.maximum).contains(&self.value)
                || self.step < 0.
                || (role == Role::Slider && !(span / self.step).is_finite())
            {
                return Err("invalid slider or progress range, value or step".into());
            }
        }
        let style = if self.style.is_null() {
            static DEFAULT: LazyLock<Arc<Style>> = LazyLock::new(Arc::default);
            DEFAULT.clone()
        } else {
            // SAFETY: the optional C style points to an initialized CStyle for this call.
            Arc::new(unsafe { read(self.style)? }.convert()?)
        };
        Ok(NodeSpec {
            id: 0,
            kind,
            role,
            level: self.level,
            flags: Flags {
                focus: flag(1),
                click: flag(2),
                checked: flag(4),
                disabled: flag(8),
                drag: flag(16),
                multiline: flag(32),
                password: flag(64),
                decorative: flag(128),
            },
            // SAFETY: all four caller-owned strings are readable for this call and copied.
            text: unsafe { self.text.shared()? },
            // SAFETY: same caller-owned string contract as text.
            label: unsafe { self.label.shared()? },
            // SAFETY: same caller-owned string contract as text.
            description: unsafe { self.description.shared()? },
            // SAFETY: same caller-owned string contract as text.
            hint: unsafe { self.hint.shared()? },
            style,
            range,
            paint: Arc::default(),
            children: Vec::new(),
        })
    }
}

mod vector;

impl CPaint {
    unsafe fn gpu(self, pending: &mut Option<crate::scene::GpuDraw>) -> Result<Option<Paint>> {
        let values = [self.x, self.y, self.w, self.h];
        if values
            .iter()
            .any(|v| !(-1_000_000.0..=1_000_000.).contains(v))
        {
            return Err("invalid GPU input".into());
        }
        // SAFETY: the paint buffer remains readable for this call.
        let source = unsafe { self.text.shared()? };
        let draw = pending.get_or_insert_default();
        match self.kind {
            20 => draw.vertices.push(values),
            21 => draw.params = values,
            22 => {
                let [w, h] = [self.x, self.y].map(|v| v as u32);
                if w == 0
                    || h == 0
                    || w > 8192
                    || h > 8192
                    || self.x != w as f32
                    || self.y != h as f32
                    || source.len() != (w * h * 8) as usize
                    || !source.is_ascii()
                {
                    return Err("expected eight hex digits per GPU texture pixel".into());
                }
                let bytes = (0..source.len())
                    .step_by(2)
                    .map(|i| {
                        u8::from_str_radix(&source[i..i + 2], 16)
                            .map_err(|_| "invalid GPU texture hex".to_string())
                    })
                    .collect::<Result<Vec<_>>>()?;
                draw.texture = Some(([w, h], bytes.into()));
            }
            23 | 24 => {
                if source.trim().is_empty()
                    || !matches!(self.x, 0. | 1.)
                    || !draw.vertices.len().is_multiple_of(3)
                {
                    return Err("GPU drawing needs a source and complete triangles".into());
                }
                draw.native = self.kind == 24;
                if draw.native
                    && (!draw.vertices.is_empty()
                        || draw.texture.is_some()
                        || draw.params != [0.; 4])
                {
                    return Err("native GPU callbacks do not accept shader inputs".into());
                }
                draw.source = source;
                draw.animated = self.x != 0.;
                return Ok(Some(Paint::Gpu(Arc::new(pending.take().unwrap()))));
            }
            _ => return Err("invalid GPU command".into()),
        }
        Ok(None)
    }

    unsafe fn convert(self) -> Result<Paint> {
        let Self {
            kind,
            x,
            y,
            w,
            h,
            radius,
            stroke,
            size,
            color: raw,
            text,
        } = self;
        if kind > 3 {
            return Err("invalid UI paint kind".into());
        }
        let color = color(raw)?.ok_or("paint requires a UI color")?;
        if [x, y, w, h]
            .iter()
            .any(|n| !(-1_000_000.0..=1_000_000.).contains(n))
            || [radius, stroke]
                .iter()
                .any(|n| !(0.0..=1_000_000.).contains(n))
            || !(0.0..=512.).contains(&size)
        {
            return Err("invalid UI paint dimensions".into());
        }
        // SAFETY: the caller supplies the paint text buffer for this call.
        let text = unsafe { text.shared()? };
        Ok(match kind {
            0 if w >= 0. && h >= 0. => Paint::Rect {
                rect: Rect { x, y, w, h },
                radius,
                stroke,
                color,
            },
            1 => Paint::Circle {
                center: [x, y],
                radius,
                stroke,
                color,
            },
            2 => Paint::Line {
                from: [x, y],
                to: [w, h],
                width: stroke,
                color,
            },
            3 if size >= 1. => Paint::Text {
                at: [x, y],
                size,
                color,
                text,
            },
            _ => return Err("invalid UI paint kind, rectangle or text size".into()),
        })
    }
}

#[derive(Default)]
struct Snapshots {
    accessible: Vec<Accessible>,
    list: Vec<CAccessible>,
    issues: Vec<Issue>,
    audit: Vec<CIssue>,
}

struct Host {
    session: Session,
    snapshots: Snapshots,
    error: String,
    poisoned: bool,
}

#[derive(Default)]
struct Registry {
    windows: HashMap<usize, Box<Host>>,
    error: String,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::default();
}

const BAD_HANDLE: &str = "null or stale UI handle, or window used from the wrong thread";

#[cfg(target_os = "linux")]
pub(crate) fn is_main_thread() -> bool {
    // SAFETY: these libc functions have no preconditions and do not access caller memory.
    unsafe { libc::gettid() == libc::getpid() }
}

#[cfg(windows)]
pub(crate) fn is_main_thread() -> bool {
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;

    // Match winit's startup thread check before it tries to create the one event loop.
    static STARTUP_THREAD: AtomicU32 = AtomicU32::new(0);
    #[used]
    // SAFETY: the Windows CRT initializer table expects a void C function with no arguments.
    #[unsafe(link_section = ".CRT$XCU")]
    static INIT: extern "C" fn() = {
        extern "C" fn record_thread() {
            // SAFETY: GetCurrentThreadId takes no arguments and cannot fail.
            STARTUP_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
        }
        record_thread
    };
    // SAFETY: the thread ID remains valid for this call.
    unsafe { GetCurrentThreadId() == STARTUP_THREAD.load(Ordering::Relaxed) }
}

/// Process CPU consumed by all threads, for the release example and idle probe.
#[cfg(unix)]
pub fn process_cpu_time() -> Result<std::time::Duration> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage initializes the caller-owned rusage output on success.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // SAFETY: the successful getrusage call initialized all fields.
    let usage = unsafe { usage.assume_init() };
    let micros = (usage.ru_utime.tv_sec as u64 + usage.ru_stime.tv_sec as u64) * 1_000_000
        + usage.ru_utime.tv_usec as u64
        + usage.ru_stime.tv_usec as u64;
    Ok(std::time::Duration::from_micros(micros))
}

#[cfg(windows)]
pub fn process_cpu_time() -> Result<std::time::Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    let [mut start, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the pseudo-handle is valid for this process and all outputs are writable.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut start,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Ok(std::time::Duration::from_micros(
        (ticks(kernel) + ticks(user)) / 10,
    ))
}

#[cfg(not(any(unix, windows)))]
pub fn process_cpu_time() -> Result<std::time::Duration> {
    Err("this CPU measurement driver requires a Unix or Windows host".into())
}

#[cfg(all(feature = "native-check", windows))]
pub(crate) fn native_request_close(window: &winit::window::Window) -> Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("expected a Win32 window".into());
    };
    // SAFETY: winit owns this live HWND. WM_CLOSE has no payload.
    if unsafe { PostMessageW(handle.hwnd.get() as _, WM_CLOSE, 0, 0) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[cfg(all(feature = "native-check", target_os = "macos"))]
pub(crate) fn native_accessibility_children(window: &winit::window::Window) -> Result<usize> {
    use objc2::{msg_send, rc::Retained, runtime::AnyObject};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window".into());
    };
    // SAFETY: winit owns a live NSView on this main thread. accesskit_winit installs
    // its accessibilityChildren implementation before the window becomes visible.
    let children: Option<Retained<AnyObject>> = unsafe {
        msg_send![
            handle.ns_view.as_ptr().cast::<AnyObject>(),
            accessibilityChildren
        ]
    };
    let Some(children) = children else {
        return Ok(0);
    };
    // SAFETY: accessibilityChildren returns an NSArray; count returns NSUInteger.
    Ok(unsafe { msg_send![&*children, count] })
}

#[cfg(all(feature = "native-check", target_os = "macos"))]
pub(crate) fn native_request_close(window: &winit::window::Window) -> Result<()> {
    use objc2::{msg_send, rc::Retained, runtime::AnyObject};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window".into());
    };
    // SAFETY: this is our live winit NSView, queried on its owning main thread.
    let native: Option<Retained<AnyObject>> =
        unsafe { msg_send![handle.ns_view.as_ptr().cast::<AnyObject>(), window] };
    let native = native.ok_or("probe view has no NSWindow")?;
    // SAFETY: performClose: is the NSWindow close-button action; nil is a valid sender.
    unsafe { msg_send![&*native, performClose: ptr::null::<AnyObject>()] }
    Ok(())
}

fn guard<T: Copy>(ui: Handle, failure: T, f: impl FnOnce(&mut Registry) -> Result<T>) -> T {
    let result = catch_unwind(AssertUnwindSafe(|| {
        REGISTRY.with_borrow_mut(|registry| match f(registry) {
            Ok(value) => value,
            Err(message) => {
                if let Some(host) = registry.windows.get_mut(&ui.addr()) {
                    host.error = message;
                } else {
                    registry.error = message;
                }
                failure
            }
        })
    }));
    match result {
        Ok(value) => value,
        Err(payload) => {
            // A panic payload may itself have a panicking destructor.
            std::mem::forget(payload);
            let _ = REGISTRY.try_with(|cell| {
                if let Ok(mut registry) = cell.try_borrow_mut() {
                    if let Some(host) = registry.windows.get_mut(&ui.addr()) {
                        host.poisoned = true;
                        host.error = "UI host panicked; close this window".into();
                    } else {
                        registry.error = "UI host panicked".into();
                    }
                }
            });
            failure
        }
    }
}

fn call<T: Copy>(ui: Handle, failure: T, f: impl FnOnce(&mut Host) -> Result<T>) -> T {
    guard(ui, failure, |r| {
        let host = r.windows.get_mut(&ui.addr()).ok_or(BAD_HANDLE)?;
        if host.poisoned {
            return Err("UI host panicked; close this window".into());
        }
        f(host)
    })
}

fn command(ui: Handle, f: impl FnOnce(&mut Session) -> Result<()>) -> i32 {
    call(ui, -1, |host| f(&mut host.session).map(|()| 1))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_abi() -> u32 {
    guard(ptr::null_mut(), 0, |_| Ok(1))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_open(title: Text, width: f32, height: f32, flags: u32) -> Handle {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    guard(ptr::null_mut(), ptr::null_mut(), |r| {
        if flags > 1 {
            return Err("invalid UI window flags".into());
        }
        // SAFETY: the caller supplies readable title bytes; copy validates length and UTF-8.
        let title: String = unsafe { title.copy()? };
        if title.contains('\0') {
            return Err("window title cannot contain NUL".into());
        }
        let window = Window::new(title, width, height, flags == 1)?;
        let session = Session::new(window)?;
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| "UI handle space exhausted")?;
        r.windows.insert(
            id,
            Box::new(Host {
                session,
                snapshots: Snapshots::default(),
                error: String::new(),
                poisoned: false,
            }),
        );
        Ok(ptr::without_provenance_mut(id))
    })
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_close(ui: Handle) {
    guard(ui, (), |r| {
        r.windows.remove(&ui.addr()).ok_or(BAD_HANDLE)?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_error(ui: Handle) -> Text {
    guard(ui, Text::default(), |r| {
        let message = if ui.is_null() {
            r.error.as_str()
        } else {
            r.windows
                .get(&ui.addr())
                .map_or(BAD_HANDLE, |h| h.error.as_str())
        };
        Ok(message.into())
    })
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_next(ui: Handle) -> i32 {
    call(ui, -1, |h| h.session.next().map(i32::from))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_pass(ui: Handle) -> i32 {
    call(ui, -1, |h| h.session.pass().map(|p| p as i32))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_push(ui: Handle, site: u64, key: u64) -> i32 {
    command(ui, |s| s.push(site, key))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_pop(ui: Handle) -> i32 {
    command(ui, Session::pop)
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_scope(ui: Handle) -> u64 {
    call(ui, 0, |h| h.session.scope())
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_alive(ui: Handle, scope: u64) -> i32 {
    call(ui, -1, |h| Ok(i32::from(h.session.alive(scope))))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_reuse(ui: Handle) -> i32 {
    call(ui, -1, |h| h.session.reuse().map(i32::from))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_slot(ui: Handle, site: u64) -> u64 {
    call(ui, 0, |h| h.session.slot(site))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_end_slot(ui: Handle) -> i32 {
    command(ui, Session::end_slot)
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_end_row(ui: Handle) -> i32 {
    call(ui, -1, |h| h.session.end_row().map(i32::from))
}

#[unsafe(no_mangle)]
extern "C" fn pear_ui_place(ui: Handle, slot: u64) -> i32 {
    command(ui, |s| s.place(slot))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_node(ui: Handle, site: u64, node: *const CNode) -> u64 {
    call(ui, 0, |h| {
        // SAFETY: the caller supplies one CNode; read rejects null and misaligned pointers.
        let raw = unsafe { read(node)? };
        // SAFETY: nested strings and optional style have the C input-buffer lifetime.
        h.session.node(site, unsafe { raw.convert()? }, raw.content)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_paint(
    ui: Handle,
    node: u64,
    items: *const CPaint,
    count: usize,
) -> i32 {
    command(ui, |s| {
        // SAFETY: the caller supplies count initialized commands, bounded by slice.
        let items = unsafe { slice(items, count, MAX_PAINT)? };
        let mut total = 0;
        let mut paint = Vec::with_capacity(items.len());
        let mut gpu = None;
        let mut vectors = vector::Commands::default();
        let mut items = items.iter();
        while let Some(item) = items.next() {
            if item.text.length > MAX_TEXT - total {
                return Err("Canvas exceeds 1 MiB of text".into());
            }
            total += item.text.length;
            if (4..=19).contains(&item.kind) {
                // SAFETY: image data belongs to the caller for this call.
                paint.push(Paint::Vector(unsafe {
                    vectors.convert(*item, &mut items)?
                }));
                continue;
            }
            if (20..=24).contains(&item.kind) {
                // SAFETY: as for ordinary commands below.
                if let Some(draw) = unsafe { item.gpu(&mut gpu)? } {
                    paint.push(draw);
                }
                continue;
            }
            // SAFETY: paint strings belong to the caller and remain readable for this call.
            paint.push(unsafe { item.convert()? });
        }
        if gpu.is_some() {
            return Err("GPU inputs need a shader draw".into());
        }
        s.paint(node, paint)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_window(
    ui: Handle,
    site: u64,
    count: u64,
    height: f64,
    first: *mut u64,
    end: *mut u64,
) -> i32 {
    command(ui, |s| {
        check(first)?;
        check(end)?;
        let (a, b) = s.rows(site, count, height)?;
        // SAFETY: the caller supplies two writable u64 outputs; alignment was checked.
        unsafe {
            write(first, a)?;
            write(end, b)
        }
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_event(ui: Handle, node: u64, event: *mut CEvent) -> i32 {
    call(ui, -1, |h| {
        check(event)?;
        let mut out = CEvent::default();
        out.kind = match h.session.event(node)? {
            None => 0,
            Some(EventKind::Click) => 1,
            Some(EventKind::Text(text)) => {
                out.text = text.as_str().into();
                2
            }
            Some(EventKind::Value(value)) => {
                out.value = *value;
                3
            }
            Some(EventKind::Submit) => 4,
            Some(EventKind::Pointer { x, y, pressed }) => {
                out.x = *x;
                out.y = *y;
                out.pressed = u32::from(*pressed);
                5
            }
        };
        let result = i32::from(out.kind != 0);
        // SAFETY: event is a checked, caller-owned writable CEvent output.
        unsafe { write(event, out)? };
        Ok(result)
    })
}

impl From<&Accessible> for CAccessible {
    fn from(a: &Accessible) -> Self {
        let f = a.flags;
        let bits = [
            f.focus,
            f.click,
            f.checked,
            f.disabled,
            f.drag,
            f.multiline,
            f.password,
            f.decorative,
        ];
        let flags = bits
            .into_iter()
            .enumerate()
            .fold(0, |raw, (i, b)| raw | (u32::from(b) << i));
        Self {
            id: a.id,
            depth: a.depth,
            role: a.role as u32,
            flags,
            level: a.level,
            focused: u32::from(a.focused),
            name: a.name.as_str().into(),
            description: a.description.as_str().into(),
            value: a.value.as_str().into(),
            x: a.bounds.x,
            y: a.bounds.y,
            w: a.bounds.w,
            h: a.bounds.h,
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_accessible(
    ui: Handle,
    items: *mut *const CAccessible,
    count: *mut usize,
) -> i32 {
    call(ui, -1, |h| {
        check(items)?;
        check(count)?;
        let out = &mut h.snapshots;
        out.accessible = h.session.window.tree.accessible();
        for item in &mut out.accessible {
            let ranged = matches!(item.role, Role::Slider | Role::Progress);
            if ranged && item.range.minimum < item.range.maximum {
                item.value = item.range.value.to_string();
            }
        }
        out.list = out.accessible.iter().map(CAccessible::from).collect();
        // SAFETY: outputs were checked and are caller-writable; snapshots own all returned bytes.
        unsafe {
            write(items, out.list.as_ptr())?;
            write(count, out.list.len())?;
        }
        Ok(1)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_audit(
    ui: Handle,
    issues: *mut *const CIssue,
    count: *mut usize,
) -> i32 {
    call(ui, -1, |h| {
        check(issues)?;
        check(count)?;
        let out = &mut h.snapshots;
        out.issues = a11y::audit(&h.session.window.tree.accessible());
        out.audit = out
            .issues
            .iter()
            .map(|i| CIssue {
                id: i.id,
                code: i.code.into(),
                message: i.message.as_str().into(),
                name: i.name.as_str().into(),
            })
            .collect();
        // SAFETY: outputs were checked and are caller-writable; snapshots own all returned bytes.
        unsafe {
            write(issues, out.audit.as_ptr())?;
            write(count, out.audit.len())?;
        }
        Ok(1)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_send(
    ui: Handle,
    kind: u32,
    node: u64,
    text: Text,
    x: f64,
    y: f64,
) -> i32 {
    command(ui, |s| {
        if kind > 4 {
            return Err("invalid UI input kind".into());
        }
        // SAFETY: the caller supplies readable UTF-8 input for this call.
        let text: String = unsafe { text.copy()? };
        if !x.is_finite() || !y.is_finite() {
            return Err("UI input values must be finite".into());
        }
        if (node != 0 || matches!(kind, 0 | 1 | 3)) && !s.has_node(node) {
            return Err("unknown or stale UI input target".into());
        }
        if kind == 1 && !s.text_target(node) {
            return Err("UI text input requires an enabled, focusable Input target".into());
        }
        if kind == 2 && node != 0 && !s.focus_target(node) {
            return Err("UI key input requires an enabled, focusable target".into());
        }
        let input = match kind {
            0 => Input::Click(node),
            1 => Input::Text(text),
            2 => key_input(&text)?,
            3 => Input::SetValue(node, x),
            4 => Input::Resize {
                width: x as f32,
                height: y as f32,
                scale: 1.,
            },
            _ => return Err("invalid UI input kind".into()),
        };
        if matches!(kind, 1 | 2) && node != 0 {
            s.window.input(Input::Focus(node))?;
            if s.window.tree.focused() != Some(node) {
                return Err("UI input target could not receive focus".into());
            }
        }
        s.window.input(input)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pear_ui_screenshot(ui: Handle, path: Text) -> i32 {
    command(ui, |s| {
        // SAFETY: the caller supplies readable path bytes; no pointer escapes this call.
        s.window.screenshot(&unsafe { path.copy::<String>()? })
    })
}

#[cfg(test)]
#[path = "abi/boundary_tests.rs"]
mod boundary_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;
    use std::io::Write as _;
    use std::mem::{align_of, offset_of, size_of};
    use std::process::{Command, Stdio};

    fn open() -> Handle {
        // SAFETY: the title is a valid static string.
        let ui = unsafe { pear_ui_open("test".into(), 400., 300., 1) };
        assert!(!ui.is_null());
        ui
    }

    #[test]
    fn malformed_inputs_fail_before_use() {
        let null = ptr::null_mut();
        let invalid = Text {
            data: ptr::null(),
            length: 1,
        };
        let invalid_utf8 = [0xff];
        let bytes = Text {
            data: invalid_utf8.as_ptr(),
            length: 1,
        };
        // SAFETY: malformed pointers are null/misaligned/length cases rejected before dereference;
        // all non-null buffers refer to live local values.
        unsafe {
            for text in [
                invalid,
                bytes,
                Text {
                    data: ptr::null(),
                    length: usize::MAX,
                },
            ] {
                assert!(pear_ui_open(text, 1., 1., 1).is_null());
                assert!(pear_ui_error(null).length > 0);
            }
            assert!(pear_ui_open(Text::default(), f32::NAN, 10., 1).is_null());
            assert!(pear_ui_open(Text::default(), 1., 1., 2).is_null());
            let ui = open();
            assert_eq!(pear_ui_pass(ui), 2);
            assert_eq!(pear_ui_node(ui, 0, ptr::null()), 0);
            assert_eq!(pear_ui_node(ui, 0, ptr::without_provenance(1)), 0);
            let style = CStyle {
                background: (1 << 40) | 13,
                ..Default::default()
            };
            for node in [
                CNode {
                    kind: u32::MAX,
                    ..Default::default()
                },
                CNode {
                    role: u32::MAX,
                    ..Default::default()
                },
                CNode {
                    flags: 256,
                    ..Default::default()
                },
                CNode {
                    label: invalid,
                    ..Default::default()
                },
                CNode {
                    text: bytes,
                    ..Default::default()
                },
                CNode {
                    style: &style,
                    ..Default::default()
                },
                CNode {
                    role: 8,
                    step: 0.,
                    maximum: 1.,
                    ..Default::default()
                },
                CNode {
                    kind: 4,
                    value: 1.,
                    maximum: 2.,
                    step: 5.,
                    ..Default::default()
                },
                CNode {
                    value: f64::INFINITY,
                    ..Default::default()
                },
            ] {
                assert_eq!(pear_ui_node(ui, 1, &node), 0);
                assert!(pear_ui_error(ui).length > 0);
            }
            let id = pear_ui_node(
                ui,
                1,
                &CNode {
                    kind: 7,
                    ..Default::default()
                },
            );
            assert_ne!(id, 0);
            assert_eq!(pear_ui_paint(ui, id, ptr::null(), 1), -1);
            assert_eq!(pear_ui_paint(ui, id, ptr::null(), usize::MAX), -1);
            assert_eq!(pear_ui_paint(ui, id, ptr::null(), 0), 1);
            let mut paint = CPaint {
                color: (1 << 40) | 1,
                ..Default::default()
            };
            paint.kind = u32::MAX;
            assert_eq!(pear_ui_paint(ui, id, &paint, 1), -1);
            paint.kind = 0;
            paint.x = f32::NAN;
            assert_eq!(pear_ui_paint(ui, id, &paint, 1), -1);
            assert_eq!(pear_ui_event(ui, id, ptr::null_mut()), -1);
            assert_eq!(pear_ui_window(ui, 2, 3, 0., &mut 0, &mut 0), -1);
            assert_eq!(pear_ui_window(ui, 2, 3, 1., ptr::null_mut(), &mut 0), -1);
            assert_eq!(pear_ui_pass(ui), 0);
            assert_eq!(pear_ui_send(ui, 9, 0, Text::default(), 0., 0.), -1);
            assert_eq!(pear_ui_send(ui, 0, 999999, Text::default(), 0., 0.), -1);
            assert_eq!(pear_ui_send(ui, 1, id, "text".into(), 0., 0.), -1);
            assert_eq!(pear_ui_send(ui, 2, id, "Space".into(), 0., 0.), -1);
            assert_eq!(pear_ui_send(ui, 4, 0, Text::default(), f64::MAX, 2.), -1);
            assert_eq!(pear_ui_send(ui, 4, 0, Text::default(), 400., 300.), 1);
            pear_ui_close(ui);
        }
    }

    #[test]
    fn thread_affinity_poisoning_and_stale_handles() {
        let ui = open();
        let handle = ui.addr();
        std::thread::spawn(move || {
            let ui = ptr::without_provenance_mut(handle);
            // SAFETY: empty input is valid; native open must reject this non-main thread.
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            assert!(unsafe { pear_ui_open(Text::default(), 400., 300., 0) }.is_null());
            assert_eq!(pear_ui_next(ui), -1);
            // SAFETY: error bytes belong to this thread's registry and are copied immediately.
            assert_eq!(
                unsafe { pear_ui_error(ui).copy::<String>() }.unwrap(),
                BAD_HANDLE
            );
            pear_ui_close(ui);
        })
        .join()
        .unwrap();
        assert_eq!(pear_ui_next(ui), 1);
        assert_eq!(command(ui, |_| panic!("test")), -1);
        assert_eq!(pear_ui_next(ui), -1);
        assert!(pear_ui_error(ui).length > 0);
        pear_ui_close(ui);
        let other = open();
        assert_ne!(ui, other);
        assert_eq!(pear_ui_pass(ui), -1);
        assert_eq!(pear_ui_next(other), 1);
        pear_ui_close(other);
    }

    #[test]
    fn event_text_survives_other_calls_until_next_pass() {
        let ui = open();
        let node = CNode {
            kind: 6,
            role: 7,
            flags: 1,
            ..Default::default()
        };
        assert_eq!(pear_ui_pass(ui), 2);
        // SAFETY: node is initialized and its empty strings have zero length.
        let id = unsafe { pear_ui_node(ui, 3, &node) };
        assert_ne!(id, 0);
        assert_eq!(pear_ui_pass(ui), 0);
        let text = "café 🥐";
        assert_eq!(
            command(ui, |s| s.window.enqueue(Event {
                node: id,
                kind: EventKind::Text(text.into())
            })),
            1
        );
        assert_eq!(pear_ui_pass(ui), 1);
        let mut event = CEvent::default();
        // SAFETY: node and outputs are live locals; event text is read before the next pass.
        unsafe {
            assert_eq!(pear_ui_node(ui, 3, &node), id);
            assert_eq!(pear_ui_event(ui, id, &mut event), 1);
            assert_eq!(event.kind, 2);
            assert_eq!(pear_ui_event(ui, id, &mut CEvent::default()), 0);
            assert_eq!(pear_ui_push(ui, 5, 8), 1);
            assert_eq!(event.text.copy::<String>().unwrap(), text);
        }
        assert_eq!(pear_ui_pass(ui), 2);
        pear_ui_close(ui);
    }

    #[test]
    fn the_tree_gives_the_number_of_a_range() {
        let ui = open();
        assert_eq!(pear_ui_pass(ui), 2);
        let node = CNode {
            kind: Kind::Canvas as u32,
            role: Role::Progress as u32,
            value: 0.6,
            maximum: 1.0,
            ..Default::default()
        };
        // SAFETY: node and outputs are live locals; the list is read before the next call.
        unsafe {
            assert_ne!(pear_ui_node(ui, 3, &node), 0);
            assert_eq!(pear_ui_pass(ui), 0);
            let (mut items, mut count) = (ptr::null(), 0);
            assert_eq!(pear_ui_accessible(ui, &mut items, &mut count), 1);
            assert_eq!(count, 1);
            assert_eq!((*items).value.copy::<String>().unwrap(), "0.6");
        }
        pear_ui_close(ui);
    }

    // Set PEAR_UI_C_LIB to the shared library (import library on Windows)
    // to also run the program. Unix builds add ASan and UBSan.
    #[test]
    fn c_contract() {
        let mut c = String::from("#include \"pear_ui.h\"\n#include <assert.h>\n");
        macro_rules! layout {
            ($rust:ty, $ctype:ident, $($field:ident),+) => {{
                let name = stringify!($ctype);
                writeln!(c,"_Static_assert(sizeof({name}) == {}, \"size {name}\");",size_of::<$rust>()).unwrap();
                writeln!(c,"_Static_assert(_Alignof({name}) == {}, \"alignment {name}\");",align_of::<$rust>()).unwrap();
                $(
                    let field = stringify!($field);
                    writeln!(c,"_Static_assert(offsetof({name}, {field}) == {}, \"{name}.{field}\");",offset_of!($rust,$field)).unwrap();
                )+
            }};
        }
        layout!(Text, PearUiText, data, length);
        layout!(CLook, PearUiLook, background, color, border_color, opacity);
        layout!(
            CStyle,
            PearUiStyle,
            set,
            padding_x,
            padding_y,
            gap,
            width,
            height,
            min_width,
            max_width,
            min_height,
            max_height,
            grow,
            radius,
            border,
            shadow,
            opacity,
            text_size,
            align,
            justify,
            weight,
            animate_ms,
            background,
            color,
            border_color,
            hover,
            press,
            focus
        );
        layout!(
            CNode,
            PearUiNode,
            kind,
            role,
            flags,
            level,
            text,
            label,
            description,
            hint,
            style,
            content,
            value,
            minimum,
            maximum,
            step
        );
        layout!(CEvent, PearUiEvent, kind, text, value, x, y, pressed);
        layout!(
            CPaint,
            PearUiPaint,
            kind,
            x,
            y,
            w,
            h,
            radius,
            stroke,
            size,
            color,
            text
        );
        layout!(
            CAccessible,
            PearUiAccessible,
            id,
            depth,
            role,
            flags,
            level,
            focused,
            name,
            description,
            value,
            x,
            y,
            w,
            h
        );
        layout!(CIssue, PearUiIssue, id, code, message, name);
        c.push_str(
            r#"
int main(void) {
    PearUiText empty = {0};
    assert(pear_ui_abi() == PEAR_UI_ABI);
    PearUi *ui = pear_ui_open(empty, 320, 200, PEAR_UI_HEADLESS);
    assert(ui && pear_ui_next(ui) == 1 && pear_ui_pass(ui) == PEAR_UI_BUILD);
    assert(pear_ui_push(ui, 1, 42) == 1);
    uint64_t scope = pear_ui_scope(ui);
    assert(scope && pear_ui_node(ui, 1, NULL) == 0 && pear_ui_error(ui).length);
    PearUiNode node = { .kind = PEAR_UI_TEXT, .role = PEAR_UI_ROLE_BUTTON,
        .flags = PEAR_UI_CLICK | PEAR_UI_FOCUS, .text = {"Click", 5} };
    uint64_t id = pear_ui_node(ui, 1, &node);
    assert(id && pear_ui_pop(ui) == 1 && pear_ui_pass(ui) == PEAR_UI_DONE);
    assert(pear_ui_alive(ui, scope) == 1);
    const PearUiAccessible *list;
    size_t count;
    assert(pear_ui_accessible(ui, &list, &count) == 1 && count > 0);
    assert(list[0].id == id && list[0].name.length == 5);
    assert(pear_ui_send(ui, PEAR_UI_SEND_CLICK, id, empty, 0, 0) == 1);
    assert(pear_ui_pass(ui) == PEAR_UI_UPDATE && pear_ui_push(ui, 1, 42) == 1);
    assert(pear_ui_node(ui, 1, &node) == id);
    PearUiEvent event;
    assert(pear_ui_event(ui, id, &event) == 1 && event.kind == PEAR_UI_CLICKED);
    assert(pear_ui_pass(ui) == PEAR_UI_BUILD && pear_ui_pass(ui) == PEAR_UI_DONE);
    assert(!pear_ui_alive(ui, scope));
    pear_ui_close(ui);
    assert(pear_ui_next(ui) == PEAR_UI_FAILED);
    return 0;
}
"#,
        );
        let cwd = std::env::current_dir().unwrap();
        let lib = std::env::var_os("PEAR_UI_C_LIB").map(|p| std::path::absolute(p).unwrap());
        // The Windows loader checks the executable's directory for pear_ui_host.dll.
        let out = lib
            .as_deref()
            .and_then(std::path::Path::parent)
            .unwrap_or(&cwd);
        let binary = out.join(format!(
            "pear-ui-c-{}{}",
            std::process::id(),
            std::env::consts::EXE_SUFFIX
        ));
        let compiler = if cfg!(windows) { "clang" } else { "cc" };
        let mut cc = Command::new(compiler);
        cc.env("TMPDIR", &cwd)
            .args(["-std=c11", "-I../../runtime/ui", "-x", "c", "-"]);
        if let Some(path) = &lib {
            if !cfg!(windows) {
                cc.arg("-fsanitize=address,undefined")
                    .arg(format!("-Wl,-rpath,{}", out.display()));
            }
            cc.args(["-x", "none"]).arg(path).arg("-o").arg(&binary);
        } else {
            cc.arg("-fsyntax-only");
        }
        let mut child = cc.stdin(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(c.as_bytes()).unwrap();
        assert!(child.wait().unwrap().success());
        if lib.is_some() {
            let result = Command::new(&binary).status();
            std::fs::remove_file(binary).unwrap();
            assert!(result.unwrap().success());
        }
    }
}
