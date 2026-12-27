//! Opens only probe-owned windows; never reads or changes the system clipboard.
fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "native-ui.png".into());
    pear_ui_host::native_check(&path)
}
