//! A bounded driver for our own windows. It never opens the system clipboard.
use super::*;
use accesskit::{Action, ActionData, ActionRequest, NodeId, TreeId};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{DeviceId, TouchPhase};

/// Sends one key press to the view of a window. The number is a macOS virtual key code.
pub type Press = fn(&OsWindow, u16);
/// AppKit can emit events synchronously from window mutations. A step runs inside the pump,
/// where winit has an installed event handler.
pub(super) type Step = Box<dyn FnOnce(&mut Window) + Send>;

const TAB: u16 = 48;
const RETURN: u16 = 36;
const F1: u16 = 122;

fn native(window: &Window) -> &Native {
    window.native.as_ref().unwrap()
}

fn os(window: &Window) -> Arc<OsWindow> {
    window.display().unwrap().window.clone()
}

fn later(window: &Window, step: impl FnOnce(&mut Window) + Send + 'static) {
    let event = UserEvent::Probe(Box::new(step));
    assert!(native(window).proxy.send_event(event).is_ok());
}

fn until(window: &mut Window, what: &str, ready: impl Fn(&Window) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !ready(window) {
        let (native, size) = (native(window), os(window).inner_size());
        let state = (native.occluded, native.frames, window.dirty, window.redraw);
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "{what} timed out: {size:?} {state:?}");
        window.pump(Some(left)).unwrap();
    }
}

/// Lets the window sleep. Returns the CPU time, and the number of frames and inputs.
fn sleep(window: &mut Window, duration: Duration) -> (Duration, u64, u64) {
    window.rebuild = false;
    let (frames, inputs) = (native(window).frames, native(window).inputs);
    let proxy = native(window).proxy.clone();
    let cpu = crate::abi::process_cpu_time().unwrap();
    let wall = Instant::now();
    let wake = std::thread::spawn(move || {
        std::thread::sleep(duration);
        let wake: Step = Box::new(|window| window.rebuild = true);
        assert!(proxy.send_event(UserEvent::Probe(wake)).is_ok());
    });
    let open = window.next().unwrap();
    let elapsed = wall.elapsed();
    let cpu = crate::abi::process_cpu_time().unwrap() - cpu;
    wake.join().unwrap();
    assert!(open && elapsed >= duration, "an input or a close came");
    window.rebuild = false;
    let native = native(window);
    (cpu, native.frames - frames, native.inputs - inputs)
}

/// The error that the program gets from the event loop.
fn failure(window: &mut Window) -> String {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Err(error) = window.pump(Some(Duration::from_millis(10))) {
            return error;
        }
        assert!(Instant::now() < deadline, "the event loop did not fail");
    }
}

fn open(title: &str) -> Window {
    let mut window = Window::new(title.into(), 640., 400., false).unwrap();
    window.commit(probe_frame()).unwrap();
    until(&mut window, "the first frame", |w| native(w).frames > 0);
    window
}

fn close(mut window: Window) {
    later(&window, |window| {
        #[cfg(any(target_os = "macos", windows))]
        crate::abi::native_request_close(&os(window)).unwrap();
        #[cfg(not(any(target_os = "macos", windows)))]
        window.handle(WindowEvent::CloseRequested).unwrap();
    });
    #[cfg(windows)]
    until(&mut window, "WM_CLOSE", |w| native(w).closed);
    assert!(!window.next().unwrap());
}

fn is_focused(window: &Window, id: Id) -> bool {
    window.tree.focused() == Some(id)
}

fn event(node: Id, kind: EventKind) -> Option<Event> {
    Some(Event { node, kind })
}

/// Checks the native window, and saves a picture of its scene.
pub fn native_check(screenshot: &str, press: Press) {
    #[cfg(target_os = "linux")]
    if std::env::var_os("PEAR_UI_X11_CHECK").is_some() {
        return linux_desktop(screenshot);
    }

    clipboard();

    let mut window = open("Pear UI probe 0");
    let error = Window::new(String::new(), 640., 400., false).err();
    assert!(error.is_some_and(|e| e.starts_with("cannot open UI event loop")));
    accessibility(&mut window);
    idle(&mut window);
    resize(&mut window);
    composition(&mut window, press);
    preferences(&mut window);
    window.screenshot(screenshot).unwrap();
    minimize(&mut window);
    let (proxy, scale) = (native(&window).proxy.clone(), os(&window).scale_factor());
    close(window);

    // A notification can come after the close of its window.
    let late = UserEvent::Preferences(WindowId::dummy(), Preferences::default());
    assert!(proxy.send_event(late).is_ok());
    if scale > 1. {
        // Its pixels are at the limit without the scale of the screen.
        let error = Window::new(String::new(), 16_384., 2048., false).err();
        assert_eq!(error.unwrap(), "invalid UI window dimensions or scale");
    }

    let mut window = open("Pear UI probe 1");
    pointer(&mut window);
    rows(&mut window);
    close(window);

    let mut window = open("Pear UI probe 2");
    if cfg!(target_os = "macos") {
        keys(&mut window, press);
        errors(&mut window, press);
    }
    close(window);
    println!("native: three sequential windows closed; own close-button action verified");
}

#[cfg(target_os = "linux")]
fn linux_desktop(screenshot: &str) {
    let mut window = open("Pear Linux probe");
    let presented = |w: &Window| w.display().unwrap().renderer.presented();
    until(&mut window, "presentation", presented);
    window.display().unwrap().renderer.destroy_device();
    window.redraw = true;
    window.request_redraw();
    until(&mut window, "presentation after device loss", presented);
    println!("linux: device lost callback received; replacement surface presented");

    // The X11 driver sends the keys and waits for each change over AT-SPI.
    window.input(Input::Focus(2)).unwrap();
    until(&mut window, "IBus preedit", |w| {
        w.tree.composing()
            && w.tree
                .accessible()
                .iter()
                .any(|item| item.id == 2 && item.value == "Read one chapterue9")
    });
    assert!(window.events.is_empty());
    println!("linux: New book preedit = ue9; no edit event");
    until(&mut window, "IBus commit", |w| !w.events.is_empty());
    let text = EventKind::Text("Read one chapteré".into());
    assert_eq!(window.pop_event(), event(2, text));
    assert!(!window.tree.composing());
    println!("linux: New book commit = Read one chapteré");

    until(&mut window, "external resize and scale", |w| {
        w.display().unwrap().scale == 1.5
            && w.scene()
                .is_some_and(|s| (s.width, s.height) == (1200, 720))
            && !w.redraw
            && presented(w)
    });
    println!("linux: scale = 1.5; presented 1200x720");
    until(&mut window, "AT-SPI click", |w| !w.events.is_empty());
    assert_eq!(window.pop_event(), event(4, EventKind::Click));
    // The driver clicks after it reads the scaled field, so a stale-scale resize cannot follow.
    let items = window.tree.accessible();
    let field = items.iter().find(|item| item.id == 2).unwrap();
    assert_eq!(field.bounds.w, 752.);
    println!("linux: Add book click reached Pear; New book stays 752 logical px wide");
    window.screenshot(screenshot).unwrap();
    close(window);
}

fn clipboard() {
    let mut window = Window::new(String::new(), 640., 400., true).unwrap();
    window.commit(probe_frame()).unwrap();
    window.input(Input::Focus(2)).unwrap();
    for key in ["SelectAll", "Copy", "End", "Paste"] {
        window.input(key_input(key).unwrap()).unwrap();
    }
    assert_eq!(window.clipboard, "Read one chapter");
    let text = "Read one chapterRead one chapter".into();
    assert_eq!(window.pop_event(), event(2, EventKind::Text(text)));
}

/// The caller of `accessibilityChildren` is a screen reader for AccessKit.
fn accessibility(window: &mut Window) {
    #[cfg(target_os = "macos")]
    {
        let os = os(window);
        crate::abi::native_accessibility_children(&os).unwrap();
        until(window, "accessibility", |w| {
            native(w).accessibility_updates > 0
        });
        assert!(crate::abi::native_accessibility_children(&os).unwrap() > 0);
        println!("native: accesskit_winit activated through NSView accessibilityChildren");
    }
    request(window, Action::Click, 999, None);
    request(window, Action::Click, 3, None);
    until(window, "a click", |w| !w.events.is_empty());
    assert_eq!(window.pop_event(), event(3, EventKind::Click));
}

fn request(window: &Window, action: Action, node: Id, data: Option<ActionData>) {
    let request = ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: NodeId(node),
        data,
    };
    let events = [
        accesskit_winit::WindowEvent::AccessibilityDeactivated,
        accesskit_winit::WindowEvent::ActionRequested(request),
    ];
    for window_event in events {
        let window_id = os(window).id();
        let event = accesskit_winit::Event {
            window_id,
            window_event,
        };
        assert!(native(window).proxy.send_event(event.into()).is_ok());
    }
}

fn idle(window: &mut Window) {
    // The first notification subscription and first presentation may still be pending.
    sleep(window, Duration::from_secs(1));
    let mut sample = sleep(window, Duration::from_secs(3));
    // The user can move the pointer over the window. Such a sample says nothing.
    for _ in 0..4 {
        if sample.2 > 0 {
            sample = sleep(window, Duration::from_secs(3));
        }
    }
    let (cpu, frames, inputs) = sample;
    let cpu_ms = cpu.as_secs_f64() * 1000.;
    println!("idle: wall_s=3 cpu_ms={cpu_ms:.3} frames={frames} inputs={inputs}");
    assert_eq!(inputs, 0, "native input interrupted the idle measurement");
    assert_eq!(frames, 0);
    assert!(cpu < Duration::from_millis(150));
}

fn resize(window: &mut Window) {
    let scale = os(window).scale_factor();
    for (width, height) in [(720., 420.), (600., 380.), (680., 440.)] {
        later(window, move |window| {
            let _ = os(window).request_inner_size(LogicalSize::new(width, height));
        });
        let size = ((width * scale) as u32, (height * scale) as u32);
        until(window, "a resize", |w| {
            !w.redraw && w.last.as_ref().map(|s| (s.width, s.height)) == Some(size)
        });
    }
    // The system can ask again for a picture that the window already shows.
    window.handle(WindowEvent::RedrawRequested).unwrap();
}

fn composition(window: &mut Window, press: Press) {
    let compose = |window: &mut Window| {
        window.handle(WindowEvent::Focused(true)).unwrap();
        window.input(Input::Focus(2)).unwrap();
        window.handle(WindowEvent::Ime(Ime::Enabled)).unwrap();
        let preview = Ime::Preedit("にほん".into(), Some((0, 9)));
        window.handle(WindowEvent::Ime(preview)).unwrap();
    };
    // The input method uses this key, so it does not move the focus.
    later(window, move |window| {
        compose(window);
        press(&os(window), TAB);
    });
    sleep(window, Duration::from_millis(100));
    assert!(is_focused(window, 2) && window.events.is_empty());
    compose(window);
    let commit = Ime::Commit("日本".into());
    window.handle(WindowEvent::Ime(commit)).unwrap();
    let text = "Read one chapter日本".into();
    assert_eq!(window.pop_event(), event(2, EventKind::Text(text)));
    window.input(key_input("Tab").unwrap()).unwrap();
    assert!(is_focused(window, 3));
}

fn preferences(window: &mut Window) {
    let id = os(window).id();
    let mut colors = Vec::new();
    for scheme in [mundy::ColorScheme::Dark, mundy::ColorScheme::Light] {
        let mut prefs = Preferences::default();
        prefs.color_scheme = scheme;
        prefs.contrast = mundy::Contrast::More;
        prefs.reduced_motion = mundy::ReducedMotion::Reduce;
        window
            .handle_user(UserEvent::Preferences(id, prefs))
            .unwrap();
        window.tick();
        colors.push(window.last.as_ref().unwrap().background);
    }
    for theme in [Theme::Dark, Theme::Light] {
        window.handle(WindowEvent::ThemeChanged(theme)).unwrap();
        window.tick();
        colors.push(window.last.as_ref().unwrap().background);
    }
    assert!(colors[0] != colors[1] && colors[..2] == colors[2..]);
    // No preference for a color scheme, and a preference for another window.
    let mut dark = Preferences::default();
    dark.contrast = mundy::Contrast::More;
    window
        .handle_user(UserEvent::Preferences(id, dark))
        .unwrap();
    dark.color_scheme = mundy::ColorScheme::Dark;
    window
        .handle_user(UserEvent::Preferences(WindowId::dummy(), dark))
        .unwrap();
    window.tick();
    assert_eq!(window.last.as_ref().unwrap().background, colors[1]);
    let (width, height, scale) = (680., 440., 1.5);
    let input = Input::Resize {
        width,
        height,
        scale,
    };
    window.input(input).unwrap();
    window.tick();
    assert_eq!(window.last.as_ref().unwrap().width, 1020);
    let size = os(window).inner_size();
    window.handle(WindowEvent::Resized(size)).unwrap();
}

fn minimize(window: &mut Window) {
    later(window, |window| os(window).set_minimized(true));
    until(window, "minimize", |w| native(w).occluded);
    assert!(window.wake.is_none());
    let frames = native(window).frames;
    window.input(Input::HighContrast(false)).unwrap();
    window.handle(WindowEvent::RedrawRequested).unwrap();
    assert!(window.wake.is_none());
    assert_eq!(frames, native(window).frames);
    later(window, |window| os(window).set_minimized(false));
    until(window, "restore", |w| {
        !native(w).occluded && native(w).frames > frames && !w.redraw
    });
    let empty = WindowEvent::Resized(PhysicalSize::new(0, 0));
    window.handle(empty).unwrap();
    assert!(native(window).occluded);
    let size = os(window).inner_size();
    window.handle(WindowEvent::Resized(size)).unwrap();
    assert!(!native(window).occluded);
    println!(
        "native: OS resize/minimize/restore; synthetic IME/preferences/scale; headless clipboard verified"
    );
}

fn click(window: &mut Window, button: MouseButton) -> Option<Event> {
    for state in [ElementState::Pressed, ElementState::Released] {
        let device_id = DeviceId::dummy();
        let event = WindowEvent::MouseInput {
            device_id,
            state,
            button,
        };
        window.handle(event).unwrap();
    }
    window.pop_event()
}

fn point(window: &mut Window, id: Id) {
    let items = window.tree.accessible();
    let bounds = items.iter().find(|item| item.id == id).unwrap().bounds;
    let place = LogicalPosition::new(bounds.x + 4., bounds.y + 4.);
    let moved = WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: place.to_physical(os(window).scale_factor()),
    };
    window.handle(moved).unwrap();
}

fn pointer(window: &mut Window) {
    point(window, 4);
    assert_eq!(click(window, MouseButton::Right), None);
    let clicked = event(4, EventKind::Click);
    assert_eq!(click(window, MouseButton::Left), clicked);
    let device_id = DeviceId::dummy();
    window
        .handle(WindowEvent::CursorLeft { device_id })
        .unwrap();
    assert_eq!(click(window, MouseButton::Left), None);
}

/// A list that moves past its built rows asks the program for more before it sleeps.
fn rows(window: &mut Window) {
    let mut frame = probe_frame();
    frame.nodes[4].kind = crate::model::Kind::Lazy;
    frame.nodes[4].role = crate::model::Role::List;
    frame.nodes[4].range = crate::model::Range {
        value: 1000.,
        minimum: 0.,
        maximum: 40.,
        step: 24.,
    };
    window.commit(frame).unwrap();
    assert!(!window.rebuild);
    point(window, 5);
    let scale = os(window).scale_factor();
    for (delta, offset) in [
        (MouseScrollDelta::LineDelta(0., -1.), 40.),
        (
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0., -960. * scale)),
            1000.,
        ),
    ] {
        let wheel = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta,
            phase: TouchPhase::Moved,
        };
        window.handle(wheel).unwrap();
        let items = window.tree.accessible();
        let list = items.iter().find(|item| item.id == 5).unwrap();
        assert_eq!(list.scroll.unwrap().offset[1], offset);
    }
    assert!(window.next().unwrap() && window.rebuild);
    window.commit(probe_frame()).unwrap();
}

/// Real key events of the window system. Lost focus releases the modifiers.
fn keys(window: &mut Window, press: Press) {
    window.input(Input::ReduceMotion(true)).unwrap();
    window.handle(WindowEvent::Focused(true)).unwrap();
    window.input(Input::Focus(2)).unwrap();
    window.tick();
    let (_, frames, _) = sleep(window, Duration::from_millis(700));
    assert!(frames > 0, "the caret must blink");
    let shift = WindowEvent::ModifiersChanged(ModifiersState::SHIFT.into());
    for (before, id) in [
        (None, 3),
        (Some(shift), 2),
        (Some(WindowEvent::Focused(false)), 3),
        (Some(WindowEvent::Focused(true)), 4),
    ] {
        before.map_or(Ok(()), |event| window.handle(event)).unwrap();
        later(window, move |window| press(&os(window), TAB));
        until(window, "Tab", |w| is_focused(w, id));
    }
    later(window, move |window| {
        press(&os(window), F1);
        press(&os(window), RETURN);
    });
    assert!(window.next().unwrap());
    assert_eq!(window.pop_event(), event(4, EventKind::Click));
}

/// The program gets an error of any callback from the event loop.
fn errors(window: &mut Window, press: Press) {
    let text = "x".repeat(MAX_TEXT + 1).into_boxed_str();
    request(window, Action::SetValue, 2, Some(ActionData::Value(text)));
    assert_eq!(failure(window), "UI text input exceeds 1 MiB");
    while window.enqueue(event(4, EventKind::Click).unwrap()).is_ok() {}
    later(window, move |window| press(&os(window), RETURN));
    assert_eq!(failure(window), "UI event queue is full");
    window.events.clear();
}
