//! Opens only probe-owned windows; never reads or changes the system clipboard.
//! `cargo test -p pear-ui-host --features native-check --test native -- native-ui.png`
use winit::window::Window;

fn main() {
    let path = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
    let path = path.unwrap_or_else(|| {
        let folder = std::env::temp_dir();
        folder.join("pear-native-ui.png").display().to_string()
    });
    pear_ui_host::native_check(&path, press);
    println!("native: saved {path}");
}

#[cfg(target_os = "macos")]
fn press(window: &Window, code: u16) {
    use objc2::encode::{Encode, Encoding};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send, rc::Retained};
    use std::ffi::CStr;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    struct Point {
        x: f64,
        y: f64,
    }
    // SAFETY: this is the layout of CGPoint on 64-bit systems.
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    const KEY_DOWN: usize = 10;
    let characters: &CStr = if code == 48 { c"\t" } else { c"\r" };
    let RawWindowHandle::AppKit(handle) = window.window_handle().unwrap().as_raw() else {
        panic!("expected an AppKit window");
    };
    let view = handle.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: winit owns a live NSView on this main thread, and AppKit owns the results.
    unsafe {
        let characters: Retained<AnyObject> =
            msg_send![class!(NSString), stringWithUTF8String: characters.as_ptr()];
        let native: Retained<AnyObject> = msg_send![view, window];
        let number: isize = msg_send![&*native, windowNumber];
        let event: Retained<AnyObject> = msg_send![
            class!(NSEvent),
            keyEventWithType: KEY_DOWN,
            location: Point { x: 0.0, y: 0.0 },
            modifierFlags: 0usize,
            timestamp: 0f64,
            windowNumber: number,
            context: std::ptr::null::<AnyObject>(),
            characters: &*characters,
            charactersIgnoringModifiers: &*characters,
            isARepeat: false,
            keyCode: code,
        ];
        let () = msg_send![view, keyDown: &*event];
    }
}

#[cfg(not(target_os = "macos"))]
fn press(_: &Window, _: u16) {}
