//! The native event pump and its deterministic, display-free counterpart.
#![forbid(unsafe_code)]

use crate::a11y;
use crate::model::{Event, EventKind, Frame, Id, Input, Key};
use crate::render::Renderer;
use crate::scene::Scene;
use crate::session::{MAX_TEXT, Result};
use crate::tree::Tree;
use mundy::{Interest, Preferences};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as LogicalKey, ModifiersState, NamedKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{Theme, Window as OsWindow, WindowId};

#[cfg(feature = "native-check")]
mod probe;
#[cfg(feature = "native-check")]
pub use probe::native_check;

enum UserEvent {
    Access(accesskit_winit::Event),
    Preferences(WindowId, Preferences),
    #[cfg(feature = "native-check")]
    Probe(probe::Step),
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Access(event)
    }
}

// Winit permits one event loop per process. Park it on the opening
// thread so a subsequent run can create a new window after close.
thread_local! {
    static PARKED: RefCell<Option<EventLoop<UserEvent>>> = const { RefCell::new(None) };
}

struct Native {
    events: Option<EventLoop<UserEvent>>,
    proxy: EventLoopProxy<UserEvent>,
    title: String,
    size: LogicalSize<f32>,
    display: Option<Display>,
    modifiers: ModifiersState,
    clipboard: Option<arboard::Clipboard>,
    error: Option<String>,
    closed: bool,
    occluded: bool,
    redraw_requested: bool,
    frames: u64,
    #[cfg(feature = "native-check")]
    accessibility_updates: u64,
    #[cfg(feature = "native-check")]
    inputs: u64,
}

struct Display {
    _preferences: mundy::Subscription,
    adapter: accesskit_winit::Adapter,
    renderer: Renderer,
    window: Arc<OsWindow>,
    /// The scale from the last `ScaleFactorChanged`. After an X11 DPI change, winit 0.30
    /// `scale_factor()` keeps the old value until the window moves:
    /// <https://github.com/rust-windowing/winit/pull/4852>
    scale: f32,
}

impl Native {
    fn clipboard(&mut self) -> Result<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = Some(
                arboard::Clipboard::new().map_err(|e| format!("cannot open UI clipboard: {e}"))?,
            );
        }
        Ok(self.clipboard.as_mut().unwrap())
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        self.display.take();
        if let Some(events) = self.events.take() {
            let _ = PARKED.try_with(|slot| slot.replace(Some(events)));
        }
    }
}

#[derive(Default)]
enum Composition {
    #[default]
    Idle,
    /// WM_IME_STARTCOMPOSITION until the result or end. None if the field lost focus.
    Windows(Option<Id>),
    Preview(Id),
    DiscardCommit,
}

pub(crate) struct Window {
    pub tree: Tree,
    native: Option<Box<Native>>,
    events: VecDeque<Event>,
    event_bytes: usize,
    composition: Composition,
    start: Instant,
    wake: Option<Instant>,
    dirty: bool,
    redraw: bool,
    rebuild: bool,
    last: Option<Scene>,
    offscreen: Option<Renderer>,
    clipboard: String,
}

fn validate_size(width: f32, height: f32, scale: f32) -> Result<()> {
    if ![width, height].iter().all(|n| (1.0..=16_384.).contains(n))
        || !(0.25..=16.).contains(&scale)
        || width * height * scale * scale > 33_554_432.
    {
        return Err("invalid UI window dimensions or scale".into());
    }
    Ok(())
}

impl Window {
    pub fn new(title: String, width: f32, height: f32, headless: bool) -> Result<Self> {
        validate_size(width, height, 1.)?;
        let mut state = Self {
            tree: Tree::new(width, height, 1.),
            native: None,
            events: VecDeque::new(),
            event_bytes: 0,
            composition: Composition::Idle,
            start: Instant::now(),
            wake: None,
            dirty: false,
            redraw: false,
            rebuild: true,
            last: None,
            offscreen: None,
            clipboard: String::new(),
        };
        if headless {
            state.tree.input(Input::ReduceMotion(true));
        } else {
            #[cfg(target_os = "macos")]
            if objc2::MainThreadMarker::new().is_none() {
                return Err("native UI windows must open on the main thread".into());
            }
            #[cfg(any(target_os = "linux", windows))]
            if !crate::abi::is_main_thread() {
                return Err("native UI windows must open on the main thread".into());
            }
            let events = match PARKED.with(RefCell::take) {
                Some(events) => events,
                None => EventLoop::with_user_event()
                    .build()
                    .map_err(|e| format!("cannot open UI event loop: {e}"))?,
            };
            events.set_control_flow(ControlFlow::Wait);
            state.native = Some(Box::new(Native {
                proxy: events.create_proxy(),
                events: Some(events),
                title,
                size: LogicalSize::new(width, height),
                display: None,
                modifiers: ModifiersState::default(),
                clipboard: None,
                error: None,
                closed: false,
                occluded: false,
                redraw_requested: false,
                frames: 0,
                #[cfg(feature = "native-check")]
                accessibility_updates: 0,
                #[cfg(feature = "native-check")]
                inputs: 0,
            }));
            state.pump(Some(Duration::ZERO))?;
            if state.display().is_none() {
                return Err("window system did not create a UI window".into());
            }
        }
        Ok(state)
    }

    fn display(&self) -> Option<&Display> {
        self.native.as_ref()?.display.as_ref()
    }

    pub fn input(&mut self, mut input: Input) -> Result<()> {
        if matches!(self.composition, Composition::DiscardCommit) {
            self.composition = Composition::Idle;
        }
        #[cfg(feature = "native-check")]
        if let Some(native) = &mut self.native {
            native.inputs += 1;
        }
        match input {
            Input::Resize {
                width,
                height,
                scale,
            } => validate_size(width, height, scale)?,
            Input::SetValue(_, value) if !value.is_finite() => {
                return Err("UI input values must be finite".into());
            }
            Input::Key {
                key: Key::Paste, ..
            } => {
                let text = match &mut self.native {
                    None => self.clipboard.clone(),
                    Some(native) => match native.clipboard()?.get_text() {
                        Ok(text) => text,
                        Err(arboard::Error::ContentNotAvailable) => return Ok(()),
                        Err(error) => return Err(format!("cannot read UI clipboard: {error}")),
                    },
                };
                input = Input::Text(text);
            }
            _ => {}
        }
        if let Input::Text(s) | Input::Compose(Some(s)) | Input::SetText(_, s) = &input
            && s.len() > MAX_TEXT
        {
            return Err("UI text input exceeds 1 MiB".into());
        }
        for event in self.tree.input(input) {
            self.enqueue(event)?;
        }
        self.check_ime_focus();
        if let Some(text) = self.tree.take_copied() {
            match &mut self.native {
                None => self.clipboard = text,
                Some(native) => native
                    .clipboard()?
                    .set_text(text)
                    .map_err(|e| format!("cannot write UI clipboard: {e}"))?,
            }
        }
        self.dirty = true;
        self.request_redraw();
        Ok(())
    }

    pub fn enqueue(&mut self, event: Event) -> Result<()> {
        let bytes = match &event.kind {
            EventKind::Text(text) => text.len(),
            _ => 0,
        };
        if self.events.len() >= 4096 || self.event_bytes + bytes > 16 << 20 {
            return Err("UI event queue is full".into());
        }
        if matches!(event.kind, EventKind::Text(_))
            && let Some(pending) = self.tree.pending_edits(event.node)
        {
            *pending += 1;
        }
        self.event_bytes += bytes;
        self.events.push_back(event);
        Ok(())
    }

    pub fn pop_event(&mut self) -> Option<Event> {
        let event = self.events.pop_front()?;
        if let EventKind::Text(text) = &event.kind {
            self.event_bytes -= text.len();
            if let Some(pending) = self.tree.pending_edits(event.node) {
                *pending -= 1;
            }
        }
        Some(event)
    }

    pub fn commit(&mut self, frame: Frame) -> Result<()> {
        self.tree.commit(frame);
        self.check_ime_focus();
        self.rebuild = false;
        self.dirty = true;
        self.tick();
        if self.redraw {
            self.request_redraw();
            if self.native.is_some() {
                self.pump(Some(Duration::ZERO))?;
            }
        }
        Ok(())
    }

    pub fn scene(&self) -> Option<&Scene> {
        self.last.as_ref()
    }

    fn request_redraw(&mut self) {
        if let Some(native) = &mut self.native
            && !native.occluded
            && !native.redraw_requested
            && let Some(display) = &native.display
        {
            native.redraw_requested = true;
            display.window.request_redraw();
        }
    }

    fn accessibility(&mut self) {
        if let Some(native) = &mut self.native
            && let Some(display) = &mut native.display
        {
            display.adapter.update_if_active(|| {
                #[cfg(feature = "native-check")]
                {
                    native.accessibility_updates += 1;
                }
                a11y::update(&self.tree.accessible(), &native.title, display.scale)
                    .expect("active accessibility adapter requires a tree")
            });
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let elapsed = if self.native.is_some() {
            now.duration_since(self.start)
        } else {
            Duration::ZERO
        };
        let tick = self.tree.tick(elapsed);
        self.wake = tick.wake.and_then(|delay| now.checked_add(delay));
        self.rebuild |= tick.rebuild;
        if let Some(display) = self.native.as_mut().and_then(|n| n.display.as_mut()) {
            if let Some(rect) = self.tree.caret() {
                // winit X11 keeps a stale scale after a DPI change, so convert with Pear's scale.
                let scale = f64::from(display.scale);
                display.window.set_ime_cursor_area(
                    LogicalPosition::new(rect.x, rect.y).to_physical::<f64>(scale),
                    LogicalSize::new(rect.w.max(1.), rect.h.max(1.)).to_physical::<f64>(scale),
                );
            }
            if self.dirty {
                self.accessibility();
            }
        }
        if tick.scene.is_some() {
            self.last = tick.scene;
            self.redraw = true;
        }
        if self.native.as_ref().is_some_and(|n| n.occluded) {
            self.wake = None;
        }
        self.dirty = false;
    }

    fn draw(&mut self) -> Result<()> {
        let requested = self.native.as_mut().unwrap().redraw_requested;
        self.native.as_mut().unwrap().redraw_requested = false;
        if self.dirty || self.wake.is_some_and(|t| t <= Instant::now()) {
            self.tick();
        }
        let native = self.native.as_mut().unwrap();
        if native.occluded || (!self.redraw && requested) {
            return Ok(());
        }
        if let Some(scene) = &self.last {
            let display = native.display.as_mut().unwrap();
            display.window.pre_present_notify();
            display.renderer.draw(scene)?;
            native.frames += 1;
            self.redraw = scene.animated();
            if self.redraw {
                self.request_redraw();
            }
        }
        Ok(())
    }

    pub fn screenshot(&mut self, path: &str) -> Result<()> {
        if self.dirty {
            self.tick();
            if self.redraw {
                self.request_redraw();
            }
        }
        let scene = self
            .last
            .as_ref()
            .ok_or("build a UI frame before taking a screenshot")?;
        if self.offscreen.is_none() {
            self.offscreen = Some(Renderer::new(None)?);
        }
        let rgba = self.offscreen.as_mut().unwrap().read(scene)?;
        let file = File::create(path).map_err(|e| format!("cannot create UI screenshot: {e}"))?;
        let mut encoder = png::Encoder::new(file, scene.width, scene.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())
    }

    fn pump(&mut self, timeout: Option<Duration>) -> Result<()> {
        let mut events = self.native.as_mut().unwrap().events.take().unwrap();
        let status = events.pump_app_events(timeout, self);
        let native = self.native.as_mut().unwrap();
        native.events = Some(events);
        if let PumpStatus::Exit(_) = status {
            native.closed = true;
        }
        if let Some(error) = native.error.take() {
            return Err(error);
        }
        Ok(())
    }

    pub fn next(&mut self) -> Result<bool> {
        while let Some(native) = &self.native {
            if native.closed {
                return Ok(false);
            }
            if self.rebuild || !self.events.is_empty() {
                return Ok(true);
            }
            if self.dirty {
                self.tick();
                if self.rebuild {
                    return Ok(true);
                }
            }
            // Even if presentation used the whole animation interval,
            // dispatch pending input before drawing another frame.
            self.pump(
                self.wake
                    .map(|t| t.saturating_duration_since(Instant::now())),
            )?;
            if self.wake.is_some_and(|t| t <= Instant::now()) {
                self.tick();
                if self.redraw {
                    self.request_redraw();
                }
            }
        }
        Ok(true)
    }

    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let native = self.native.as_mut().unwrap();
        if native.display.is_some() || native.error.is_some() {
            return Ok(());
        }
        let attrs = OsWindow::default_attributes()
            .with_title(&native.title)
            .with_inner_size(native.size)
            .with_visible(false);
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("cannot create UI window: {e}"))?,
        );
        let proxy = native.proxy.clone();
        let adapter =
            accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy.clone());
        let renderer = Renderer::new(Some(window.clone()))?;
        let id = window.id();
        let preferences = Preferences::subscribe(Interest::All, move |prefs| {
            let _ = proxy.send_event(UserEvent::Preferences(id, prefs));
        });
        let scale = window.scale_factor();
        let size = window.inner_size().to_logical::<f32>(scale);
        validate_size(size.width, size.height, scale as f32)?;
        self.tree.input(Input::Resize {
            width: size.width,
            height: size.height,
            scale: scale as f32,
        });
        self.tree
            .input(Input::DarkMode(window.theme() == Some(Theme::Dark)));
        window.set_ime_allowed(true);
        window.set_visible(true);
        native.display = Some(Display {
            _preferences: preferences,
            adapter,
            renderer,
            window,
            scale: scale as f32,
        });
        Ok(())
    }

    fn handle(&mut self, event: WindowEvent) -> Result<()> {
        let native = self.native.as_mut().unwrap();
        let display = native.display.as_mut().unwrap();
        display.adapter.process_event(&display.window, &event);
        let scale = display.scale;
        let input = match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                native.closed = true;
                return Ok(());
            }
            WindowEvent::Resized(size) => {
                let size = size.to_logical::<f32>(scale as f64);
                if size.width < 1. || size.height < 1. {
                    native.occluded = true;
                    native.redraw_requested = false;
                    self.wake = None;
                    return Ok(());
                }
                native.occluded = false;
                Input::Resize {
                    width: size.width,
                    height: size.height,
                    scale,
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                display.scale = scale_factor as f32;
                let size = display.window.inner_size().to_logical::<f32>(scale_factor);
                Input::Resize {
                    width: size.width.max(1.),
                    height: size.height.max(1.),
                    scale: display.scale,
                }
            }
            WindowEvent::Occluded(occluded) => {
                native.occluded = occluded;
                if occluded {
                    self.wake = None;
                    native.redraw_requested = false;
                } else {
                    self.dirty = true;
                    self.redraw = true;
                    self.request_redraw();
                }
                return Ok(());
            }
            WindowEvent::ThemeChanged(theme) => Input::DarkMode(theme == Theme::Dark),
            WindowEvent::CursorMoved { position, .. } => Input::PointerMove {
                x: position.x as f32 / scale,
                y: position.y as f32 / scale,
            },
            WindowEvent::CursorLeft { .. } => Input::PointerLeave,
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => match state {
                ElementState::Pressed => Input::PointerDown,
                ElementState::Released => Input::PointerUp,
            },
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => Input::Wheel {
                    dx: x * 40.,
                    dy: y * 40.,
                },
                MouseScrollDelta::PixelDelta(p) => Input::Wheel {
                    dx: p.x as f32 / scale,
                    dy: p.y as f32 / scale,
                },
            },
            WindowEvent::ModifiersChanged(mods) => {
                native.modifiers = mods.state();
                return Ok(());
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed && !self.tree.composing() => {
                let Some(input) =
                    keyboard(event.logical_key, event.text.as_deref(), native.modifiers)
                else {
                    return Ok(());
                };
                input
            }
            WindowEvent::Ime(ime) => return self.ime(ime),
            WindowEvent::Focused(active) => {
                if !active {
                    native.modifiers = ModifiersState::default();
                }
                Input::Active(active)
            }
            WindowEvent::RedrawRequested => return self.draw(),
            _ => return Ok(()),
        };
        self.input(input)
    }

    fn check_ime_focus(&mut self) {
        if let Composition::Windows(Some(owner)) = self.composition
            && self.tree.ime_target() != Some(owner)
        {
            self.composition = Composition::Windows(None);
        }
    }

    fn ime(&mut self, ime: Ime) -> Result<()> {
        self.platform_ime(ime, cfg!(target_os = "windows"))
    }

    fn platform_ime(&mut self, ime: Ime, enabled_starts_composition: bool) -> Result<()> {
        let target = self.tree.ime_target();
        let previous = std::mem::take(&mut self.composition);
        let interrupted = match previous {
            Composition::Windows(owner) => owner.is_none() || owner != target,
            Composition::Preview(id) => Some(id) != target || !self.tree.composing(),
            _ => false,
        };
        match ime {
            Ime::Enabled if enabled_starts_composition => {
                self.composition = Composition::Windows(target);
            }
            Ime::Enabled => {}
            Ime::Disabled => self.input(Input::Compose(None))?,
            Ime::Preedit(text, _) if matches!(previous, Composition::Windows(_)) => {
                // Windows can send the result at WM_IME_ENDCOMPOSITION, before Disabled.
                if !interrupted {
                    self.input(Input::Compose((!text.is_empty()).then_some(text)))?;
                }
                self.composition = previous;
            }
            Ime::Preedit(text, _) if text.is_empty() => {
                self.input(Input::Compose(None))?;
                // Winit sends a clear immediately before a commit, but also on cancellation.
                if interrupted {
                    self.composition = Composition::DiscardCommit;
                }
            }
            Ime::Preedit(_, _) if interrupted => self.composition = previous,
            Ime::Preedit(text, _) => {
                if let Some(id) = target {
                    self.input(Input::Compose(Some(text)))?;
                    self.composition = Composition::Preview(id);
                }
            }
            Ime::Commit(text) => {
                if target.is_some()
                    && !interrupted
                    && !matches!(previous, Composition::DiscardCommit)
                {
                    self.input(Input::Text(text))?;
                }
            }
        }
        Ok(())
    }

    fn handle_user(&mut self, event: UserEvent) -> Result<()> {
        let Some(display) = self.display() else {
            return Ok(());
        };
        let id = display.window.id();
        match event {
            UserEvent::Access(e) if e.window_id == id => match e.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => self.accessibility(),
                accesskit_winit::WindowEvent::ActionRequested(request) => {
                    if let Some(input) = a11y::request(&request, &self.tree.accessible()) {
                        self.input(input)?;
                    }
                }
                accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
            },
            UserEvent::Preferences(window, prefs) if window == id => {
                if !prefs.color_scheme.is_no_preference() {
                    self.input(Input::DarkMode(prefs.color_scheme.is_dark()))?;
                }
                self.input(Input::HighContrast(
                    prefs.contrast.is_more() || prefs.contrast.is_custom(),
                ))?;
                self.input(Input::ReduceMotion(prefs.reduced_motion.is_reduce()))?;
            }
            #[cfg(feature = "native-check")]
            UserEvent::Probe(step) => step(self),
            _ => {}
        }
        Ok(())
    }
}

impl ApplicationHandler<UserEvent> for Window {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(e) = self.open(event_loop) {
            self.native.as_mut().unwrap().error = Some(e);
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        // A parked loop has already resumed.
        if cause != StartCause::Init && self.display().is_none() {
            self.resumed(event_loop);
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.display().is_some_and(|d| d.window.id() == id)
            && let Err(e) = self.handle(event)
        {
            self.native.as_mut().unwrap().error = Some(e);
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: UserEvent) {
        if let Err(e) = self.handle_user(event) {
            self.native.as_mut().unwrap().error = Some(e);
        }
    }
}

fn keyboard(key: LogicalKey, text: Option<&str>, mods: ModifiersState) -> Option<Input> {
    let command = if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.control_key() && !mods.alt_key()
    };
    let word = if cfg!(target_os = "macos") {
        mods.alt_key() && !command
    } else {
        mods.control_key() && !mods.alt_key()
    };
    let key = match key {
        LogicalKey::Named(named) => match named {
            NamedKey::Tab => Key::Tab,
            NamedKey::Enter => Key::Enter,
            NamedKey::Space => Key::Space,
            NamedKey::Escape => Key::Escape,
            NamedKey::Backspace if word => Key::WordBackspace,
            NamedKey::Delete if word => Key::WordDelete,
            NamedKey::ArrowLeft if word => Key::WordLeft,
            NamedKey::ArrowRight if word => Key::WordRight,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            _ => return None,
        },
        LogicalKey::Character(value) if command => match value.as_str() {
            "a" | "A" => Key::SelectAll,
            "c" | "C" => Key::Copy,
            "x" | "X" => Key::Cut,
            "v" | "V" => Key::Paste,
            _ => return None,
        },
        _ if !command => {
            let text = text.filter(|s| !s.is_empty() && !s.chars().any(char::is_control))?;
            return Some(Input::Text(text.into()));
        }
        _ => return None,
    };
    Some(Input::Key {
        key,
        shift: mods.shift_key(),
        command,
    })
}

pub(crate) fn key_input(name: &str) -> Result<Input> {
    let shift = name.starts_with("Shift+");
    let name = name.strip_prefix("Shift+").unwrap_or(name);
    let key = match name {
        "Tab" => Key::Tab,
        "Enter" => Key::Enter,
        "Space" => Key::Space,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Left" | "ArrowLeft" => Key::Left,
        "Right" | "ArrowRight" => Key::Right,
        "Up" | "ArrowUp" => Key::Up,
        "Down" | "ArrowDown" => Key::Down,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "SelectAll" => Key::SelectAll,
        "Copy" => Key::Copy,
        "Cut" => Key::Cut,
        "Paste" => Key::Paste,
        "WordLeft" => Key::WordLeft,
        "WordRight" => Key::WordRight,
        "WordBackspace" => Key::WordBackspace,
        "WordDelete" => Key::WordDelete,
        _ => return Err("unknown UI key".into()),
    };
    let command = matches!(key, Key::SelectAll | Key::Copy | Key::Cut | Key::Paste);
    Ok(Input::Key {
        key,
        shift,
        command,
    })
}

#[cfg(any(test, feature = "native-check"))]
fn probe_frame() -> Frame {
    use crate::model::{Flags, Kind, NodeSpec, Role, Style};
    let mut nodes = Vec::new();
    for (id, kind, role, text) in [
        (1, Kind::Text, Role::Heading, "My reading list"),
        (2, Kind::Input, Role::TextInput, "Read one chapter"),
        (3, Kind::Text, Role::Checkbox, "Try Pear's native widgets"),
        (4, Kind::Text, Role::Button, "Add book"),
        (5, Kind::Column, Role::None, ""),
    ] {
        nodes.push(NodeSpec {
            id,
            kind,
            role,
            flags: Flags {
                focus: matches!(id, 2..=4),
                click: matches!(id, 3 | 4),
                ..Flags::default()
            },
            level: u32::from(id == 1),
            text: text.into(),
            label: if id == 2 { "New book" } else { "" }.into(),
            description: "".into(),
            hint: "What will you read?".into(),
            style: Default::default(),
            range: Default::default(),
            paint: Default::default(),
            children: Vec::new(),
        });
    }
    nodes[4].children = vec![0, 1, 2, 3];
    nodes[4].style = Arc::new(Style {
        padding_x: Some(24.),
        padding_y: Some(24.),
        gap: Some(16.),
        ..Style::default()
    });
    Frame {
        nodes,
        roots: vec![4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> Frame {
        let mut frame = probe_frame();
        frame.nodes[1].text = text.into();
        frame
    }

    fn open(text: &str) -> Window {
        let mut window = Window::new(String::new(), 640., 400., true).unwrap();
        window.commit(field(text)).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window
    }

    fn check(window: &Window, value: &str, selection: (usize, usize)) {
        let items = window.tree.accessible();
        let item = items.iter().find(|item| item.id == 2).unwrap();
        assert_eq!(item.value, value);
        let edit = item.edit.as_ref().unwrap();
        assert_eq!((edit.anchor, edit.focus), selection);
    }

    #[test]
    fn queued_edits_keep_the_caret_until_the_program_changes_the_text() {
        let mut window = open("ac");
        window.clipboard = "1é".into();
        window.input(key_input("Left").unwrap()).unwrap();
        window.input(Input::Text("b".into())).unwrap();
        window.input(key_input("Paste").unwrap()).unwrap();
        window.input(key_input("Backspace").unwrap()).unwrap();
        window.input(Input::Text("2".into())).unwrap();
        for expected in ["abc", "ab1éc", "ab1c", "ab12c"] {
            let EventKind::Text(text) = window.pop_event().unwrap().kind else {
                panic!("expected a text edit");
            };
            assert_eq!(text, expected);
            window.commit(field(&text)).unwrap();
        }
        check(&window, "ab12c", (4, 4));
        window.input(Input::Text("3".into())).unwrap();
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("ab123c".into())
        );
        window.commit(field("AB12ÉC")).unwrap();
        check(&window, "AB12ÉC", (4, 4));
        window.commit(field("")).unwrap();
        check(&window, "", (0, 0));
    }

    #[test]
    fn ime_preview_replaces_a_selection_only_on_commit() {
        let mut window = open("Péars");
        window
            .input(Input::Select {
                id: 2,
                anchor: 5,
                focus: 1,
            })
            .unwrap();
        window.ime(Ime::Enabled).unwrap();
        let preview = || Ime::Preedit("に".into(), Some((3, 3)));
        let clear = || Ime::Preedit(String::new(), None);
        window.ime(preview()).unwrap();
        check(&window, "Pにs", (4, 4));
        window.ime(Ime::Disabled).unwrap();
        check(&window, "Péars", (5, 1));
        window.ime(Ime::Enabled).unwrap();
        window.ime(preview()).unwrap();
        window.input(Input::Active(false)).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        check(&window, "Péars", (5, 1));
        window.input(Input::Active(true)).unwrap();
        window.ime(preview()).unwrap();
        window.ime(Ime::Preedit("にち".into(), None)).unwrap();
        window.ime(clear()).unwrap();
        check(&window, "Péars", (5, 1));
        window.ime(Ime::Commit("日".into())).unwrap();
        check(&window, "P日s", (4, 4));
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("P日s".into())
        );
        assert!(window.events.is_empty());
        // Only the commit of the interrupted composition is lost, not a later one.
        window.ime(preview()).unwrap();
        window.input(Input::Active(false)).unwrap();
        window.ime(clear()).unwrap();
        window.input(Input::Active(true)).unwrap();
        window.ime(Ime::Commit("本".into())).unwrap();
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("P日本s".into())
        );
        window.ime(preview()).unwrap();
        window.commit(Frame::default()).unwrap();
        let mut next = field("New");
        next.nodes[1].id = 6;
        window.commit(next).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        window.input(Input::Text("!".into())).unwrap();
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("New!".into())
        );

        window.commit(field("")).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.ime(preview()).unwrap();
        let mut disabled = field("");
        disabled.nodes[1].flags.disabled = true;
        window.commit(disabled).unwrap();
        window.commit(field("")).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        check(&window, "", (0, 0));

        let mut pair = field("");
        pair.nodes[2] = pair.nodes[1].clone();
        pair.nodes[2].id = 6;
        for windows in [true, false] {
            window.commit(pair.clone()).unwrap();
            window.input(Input::Focus(2)).unwrap();
            window.platform_ime(Ime::Enabled, windows).unwrap();
            window.input(Input::Focus(6)).unwrap();
            window.ime(preview()).unwrap();
            window.ime(clear()).unwrap();
            window.ime(Ime::Commit("日".into())).unwrap();
            window.ime(Ime::Disabled).unwrap();
            let edit = Event {
                node: 6,
                kind: EventKind::Text("日".into()),
            };
            assert_eq!(window.pop_event(), (!windows).then_some(edit));
        }

        window.commit(pair.clone()).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.platform_ime(Ime::Enabled, true).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        window.ime(Ime::Disabled).unwrap();
        window.platform_ime(Ime::Enabled, true).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("é".into())).unwrap();
        window.ime(Ime::Disabled).unwrap();
        assert_eq!(
            window.pop_event().unwrap().kind,
            EventKind::Text("é".into())
        );

        window.commit(pair).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.ime(preview()).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(Ime::Preedit("にち".into(), None)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("日".into())).unwrap();
        assert!(window.events.is_empty());

        window.input(Input::Focus(2)).unwrap();
        window.ime(preview()).unwrap();
        window.ime(clear()).unwrap();
        window.input(Input::Focus(6)).unwrap();
        window.ime(clear()).unwrap();
        window.ime(Ime::Commit("é".into())).unwrap();
        assert_eq!(
            window.pop_event().unwrap(),
            Event {
                node: 6,
                kind: EventKind::Text("é".into())
            }
        );
    }

    #[test]
    fn a_native_key_and_its_name_mean_the_same() {
        let none = ModifiersState::empty();
        let shift = ModifiersState::SHIFT;
        let (command, word) = if cfg!(target_os = "macos") {
            (ModifiersState::SUPER, ModifiersState::ALT)
        } else {
            (ModifiersState::CONTROL, ModifiersState::CONTROL)
        };
        let named = LogicalKey::Named;
        let letter = |c: &str| LogicalKey::Character(c.into());
        for (key, mods, name) in [
            (named(NamedKey::Tab), none, "Tab"),
            (named(NamedKey::Tab), shift, "Shift+Tab"),
            (named(NamedKey::Enter), none, "Enter"),
            (named(NamedKey::Space), none, "Space"),
            (named(NamedKey::Escape), none, "Escape"),
            (named(NamedKey::Backspace), none, "Backspace"),
            (named(NamedKey::Backspace), word, "WordBackspace"),
            (named(NamedKey::Delete), none, "Delete"),
            (named(NamedKey::Delete), word, "WordDelete"),
            (named(NamedKey::ArrowLeft), shift, "Shift+Left"),
            (named(NamedKey::ArrowLeft), word, "WordLeft"),
            (named(NamedKey::ArrowRight), none, "ArrowRight"),
            (named(NamedKey::ArrowRight), word | shift, "Shift+WordRight"),
            (named(NamedKey::ArrowUp), none, "Up"),
            (named(NamedKey::ArrowDown), none, "Down"),
            (named(NamedKey::Home), none, "Home"),
            (named(NamedKey::End), none, "End"),
            (named(NamedKey::PageUp), none, "PageUp"),
            (named(NamedKey::PageDown), none, "PageDown"),
            (letter("a"), command, "SelectAll"),
            (letter("C"), command, "Copy"),
            (letter("x"), command, "Cut"),
            (letter("v"), command, "Paste"),
        ] {
            let mut expected = key_input(name).unwrap();
            if let Input::Key { command: held, .. } = &mut expected {
                *held = mods.contains(command);
            }
            assert_eq!(
                keyboard(key, Some("\u{1b}"), mods),
                Some(expected),
                "{name}"
            );
        }
        assert!(key_input("Hyper").is_err());

        let typed = Some(Input::Text("é".into()));
        assert_eq!(keyboard(letter("é"), Some("é"), none), typed);
        for (key, text, mods) in [
            (letter("k"), Some("k"), command),
            (letter("k"), Some("\u{b}"), none),
            (letter("k"), None, none),
            (LogicalKey::Dead(None), Some("k"), command),
            (named(NamedKey::F1), None, none),
        ] {
            assert_eq!(keyboard(key, text, mods), None);
        }
    }

    #[test]
    fn refuses_input_outside_the_limits_and_stays_usable() {
        for (width, height) in [(0., 100.), (100., f32::NAN), (16_384., 16_384.)] {
            assert!(Window::new(String::new(), width, height, true).is_err());
        }
        let mut window = open("a");
        let resize = |scale| Input::Resize {
            width: 640.,
            height: 400.,
            scale,
        };
        let long = "x".repeat(MAX_TEXT + 1);
        for (input, expected) in [
            (resize(100.), "invalid UI window"),
            (Input::SetValue(2, f64::NAN), "must be finite"),
            (Input::Text(long.as_str().into()), "exceeds 1 MiB"),
            (Input::SetText(2, long.as_str().into()), "exceeds 1 MiB"),
        ] {
            let error = window.input(input).unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
        }
        for ime in [Ime::Preedit(long.clone(), None), Ime::Commit(long.clone())] {
            assert!(window.ime(ime).unwrap_err().contains("exceeds 1 MiB"));
        }
        // The program does not read its events: the count and the bytes have a limit.
        let event = |kind| Event { node: 2, kind };
        let text = || event(EventKind::Text(long[1..].into()));
        for make in [&text as &dyn Fn() -> Event, &|| event(EventKind::Click)] {
            let accepted = (0..5000).take_while(|_| window.enqueue(make()).is_ok());
            assert!(matches!(accepted.count(), 16 | 4096));
            while window.pop_event().is_some() {}
        }
        window.input(Input::Text("b".into())).unwrap();
        assert!(window.next().unwrap());
        let expected = Some(event(EventKind::Text("ab".into())));
        assert_eq!(window.pop_event(), expected);
        // Without a field the composed text goes nowhere.
        window.commit(Frame::default()).unwrap();
        window.ime(Ime::Preedit("b".into(), None)).unwrap();
        window.ime(Ime::Commit("b".into())).unwrap();
        assert_eq!(window.pop_event(), None);
    }

    #[test]
    fn a_screenshot_needs_a_frame_and_a_place_for_the_file() {
        let mut window = Window::new(String::new(), 64., 40., true).unwrap();
        let error = window.screenshot("unused.png").unwrap_err();
        assert!(error.to_string().contains("build a UI frame"), "{error}");
        window.commit(field("a")).unwrap();
        if Renderer::new(None).is_ok() {
            let error = window.screenshot("/missing/folder/a.png").unwrap_err();
            assert!(error.to_string().contains("cannot create"), "{error}");
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    #[test]
    fn a_native_window_opens_only_on_the_main_thread() {
        let open = || Window::new(String::new(), 64., 40., false).err();
        let error = std::thread::spawn(open).join().unwrap().unwrap();
        assert!(error.to_string().contains("main thread"), "{error}");
    }
}
