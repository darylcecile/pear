use super::*;

struct Ui(Handle);

impl Ui {
    fn open() -> Self {
        // SAFETY: the title is static UTF-8 and the window is display-free.
        let handle = unsafe { pear_ui_open("Boundary".into(), 400., 300., 1) };
        assert!(!handle.is_null(), "{}", error(ptr::null_mut()));
        Self(handle)
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        pear_ui_close(self.0);
    }
}

fn error(ui: Handle) -> String {
    // SAFETY: copy the registry-owned error before any subsequent host call.
    unsafe { pear_ui_error(ui).copy().unwrap() }
}

fn rejected(ui: Handle, actual: i32, message: &str) {
    assert_eq!(actual, -1);
    assert_eq!(error(ui), message);
    assert_eq!(
        pear_ui_alive(ui, 0),
        0,
        "a validation error must not poison the host"
    );
}

fn node(ui: Handle, site: u64, spec: CNode) -> u64 {
    // SAFETY: spec and all its referenced buffers remain alive for this call.
    let id = unsafe { pear_ui_node(ui, site, &spec) };
    assert_ne!(id, 0, "{}", error(ui));
    id
}

#[test]
fn window_and_text_validation_reports_the_caller_error() {
    let invalid_utf8 = [0xff];
    let null = ptr::null_mut();
    let cases = [
        (
            Text {
                data: ptr::null(),
                length: 1,
            },
            400.,
            300.,
            1,
            "null or misaligned UI pointer",
        ),
        (
            Text {
                data: invalid_utf8.as_ptr(),
                length: 1,
            },
            400.,
            300.,
            1,
            "UI text must be UTF-8",
        ),
        (
            Text {
                data: ptr::null(),
                length: MAX_TEXT + 1,
            },
            400.,
            300.,
            1,
            "UI input length exceeds 1048576",
        ),
        (
            "has\0nul".into(),
            400.,
            300.,
            1,
            "window title cannot contain NUL",
        ),
        (Text::default(), 400., 300., 2, "invalid UI window flags"),
        (
            Text::default(),
            0.,
            300.,
            1,
            "invalid UI window dimensions or scale",
        ),
        (
            Text::default(),
            f32::NAN,
            300.,
            1,
            "invalid UI window dimensions or scale",
        ),
        (
            Text::default(),
            400.,
            f32::INFINITY,
            1,
            "invalid UI window dimensions or scale",
        ),
        (
            Text::default(),
            16_385.,
            300.,
            1,
            "invalid UI window dimensions or scale",
        ),
        (
            Text::default(),
            16_384.,
            16_384.,
            1,
            "invalid UI window dimensions or scale",
        ),
    ];
    for (title, width, height, flags, message) in cases {
        // SAFETY: invalid pointers are rejected by length/null checks before being read.
        assert!(unsafe { pear_ui_open(title, width, height, flags) }.is_null());
        assert_eq!(error(null), message);
        let ui = Ui::open();
        assert_eq!(pear_ui_next(ui.0), 1);
    }
    assert_eq!(pear_ui_abi(), 1);
    assert!(process_cpu_time().unwrap() <= process_cpu_time().unwrap());
}

#[test]
fn node_tags_ranges_and_nested_strings_fail_without_consuming_the_site() {
    let ui = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    let bad = [0xff];
    let text = Text {
        data: bad.as_ptr(),
        length: 1,
    };
    let base = CNode::default();
    let cases = [
        (CNode { kind: 8, ..base }, "invalid UI node kind"),
        (CNode { role: 16, ..base }, "invalid UI role"),
        (
            CNode { flags: 256, ..base },
            "invalid UI flags or heading level",
        ),
        (
            CNode { level: 7, ..base },
            "invalid UI flags or heading level",
        ),
        (
            CNode { role: 3, ..base },
            "invalid UI flags or heading level",
        ),
        (
            CNode {
                minimum: f64::NAN,
                ..base
            },
            "UI node values must be finite",
        ),
        (
            CNode {
                maximum: f64::NEG_INFINITY,
                ..base
            },
            "UI node values must be finite",
        ),
        (
            CNode {
                step: f64::INFINITY,
                ..base
            },
            "UI node values must be finite",
        ),
        (
            CNode {
                kind: 4,
                value: u32::MAX as f64 + 1.,
                step: 1.,
                ..base
            },
            "invalid lazy list count or row height",
        ),
        (
            CNode {
                kind: 4,
                value: 2.,
                step: 0.,
                ..base
            },
            "invalid lazy list count or row height",
        ),
        (
            CNode {
                kind: 4,
                value: 2.5,
                step: 1.,
                ..base
            },
            "invalid lazy list row range",
        ),
        (
            CNode {
                kind: 4,
                value: 2.,
                minimum: -1.,
                step: 1.,
                ..base
            },
            "invalid lazy list row range",
        ),
        (
            CNode {
                kind: 4,
                value: 2.,
                minimum: 2.,
                maximum: 1.,
                step: 1.,
                ..base
            },
            "invalid lazy list row range",
        ),
        (
            CNode {
                kind: 4,
                value: 2.,
                maximum: 3.,
                step: 1.,
                ..base
            },
            "invalid lazy list row range",
        ),
        (
            CNode {
                role: 8,
                maximum: 1.,
                step: 0.,
                ..base
            },
            "invalid slider or progress range, value or step",
        ),
        (
            CNode {
                role: 8,
                maximum: 1.,
                value: 2.,
                step: 1.,
                ..base
            },
            "invalid slider or progress range, value or step",
        ),
        (
            CNode {
                role: 13,
                maximum: 1.,
                step: -1.,
                ..base
            },
            "invalid slider or progress range, value or step",
        ),
        (
            CNode { role: 13, ..base },
            "invalid slider or progress range, value or step",
        ),
        (
            CNode {
                role: 8,
                minimum: -f64::MAX,
                maximum: f64::MAX,
                step: 1.,
                ..base
            },
            "invalid slider or progress range, value or step",
        ),
        (CNode { text, ..base }, "UI text must be UTF-8"),
        (
            CNode {
                label: text,
                ..base
            },
            "UI text must be UTF-8",
        ),
        (
            CNode {
                description: text,
                ..base
            },
            "UI text must be UTF-8",
        ),
        (CNode { hint: text, ..base }, "UI text must be UTF-8"),
        (
            CNode {
                style: ptr::without_provenance(1),
                ..base
            },
            "null or misaligned UI pointer",
        ),
    ];
    for (spec, message) in cases {
        // SAFETY: only the deliberately misaligned style has no allocation; read rejects it.
        assert_eq!(unsafe { pear_ui_node(ui.0, 1, &spec) }, 0);
        assert_eq!(error(ui.0), message);
    }
    node(
        ui.0,
        1,
        CNode {
            kind: 5,
            text: "Still usable".into(),
            ..base
        },
    );
    node(
        ui.0,
        2,
        CNode {
            kind: 4,
            value: 5.,
            maximum: 5.,
            step: 20.,
            ..base
        },
    );
    assert_eq!(pear_ui_pass(ui.0), 0);
    assert_eq!(pear_ui_next(ui.0), 1);
}

#[test]
fn style_validation_and_color_encodings_cross_the_exported_boundary() {
    let ui = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    let base = CStyle::default();
    let style_error = "invalid UI style: check dimensions, opacity, text size, weight and duration";
    let cases = [
        (
            CStyle {
                set: 1 << 19,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                padding_x: -1.,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                gap: f32::NAN,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                width: 1_000_001.,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                height: f32::INFINITY,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                opacity: 1.01,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                text_size: 513.,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                set: 1 << 16,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                set: 1 << 17,
                weight: 1001,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                set: (1 << 5) | (1 << 6),
                min_width: 2.,
                max_width: 1.,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                set: (1 << 7) | (1 << 8),
                min_height: 2.,
                max_height: 1.,
                ..base
            },
            style_error,
        ),
        (
            CStyle {
                animate_ms: 60_001,
                ..base
            },
            style_error,
        ),
        (CStyle { align: 5, ..base }, "invalid UI alignment"),
        (
            CStyle {
                justify: u32::MAX,
                ..base
            },
            "invalid UI alignment",
        ),
        (
            CStyle {
                color: (1 << 40) | 13,
                ..base
            },
            "invalid UI color or theme token",
        ),
        (
            CStyle {
                hover: CLook {
                    background: 1,
                    ..CLook::default()
                },
                ..base
            },
            "invalid UI color or theme token",
        ),
        (
            CStyle {
                hover: CLook {
                    color: 1,
                    ..CLook::default()
                },
                ..base
            },
            "invalid UI color or theme token",
        ),
        (
            CStyle {
                border_color: 1 << 41 | 1 << 32,
                ..base
            },
            "invalid UI color or theme token",
        ),
        (
            CStyle {
                hover: CLook {
                    opacity: f32::NAN,
                    ..CLook::default()
                },
                ..base
            },
            "invalid UI look opacity",
        ),
        (
            CStyle {
                press: CLook {
                    opacity: 1.01,
                    ..CLook::default()
                },
                ..base
            },
            "invalid UI look opacity",
        ),
        (
            CStyle {
                focus: CLook {
                    border_color: 1,
                    ..CLook::default()
                },
                ..base
            },
            "invalid UI color or theme token",
        ),
    ];
    for (style, message) in cases {
        let spec = CNode {
            style: &style,
            ..CNode::default()
        };
        // SAFETY: the node and style are initialized stack values.
        assert_eq!(unsafe { pear_ui_node(ui.0, 1, &spec) }, 0);
        assert_eq!(error(ui.0), message);
    }
    for token in 1..=12 {
        let look = CLook {
            background: (1 << 40) | token,
            color: 2 << 40 | 0x102030ff,
            border_color: 0,
            opacity: -1.,
        };
        let style = CStyle {
            set: (1 << 19) - 1,
            width: 80.,
            height: 40.,
            max_width: 100.,
            max_height: 100.,
            opacity: 1.,
            text_size: 16.,
            weight: 700,
            align: token as u32 % 5,
            justify: token as u32 % 5,
            hover: look,
            press: look,
            focus: look,
            ..base
        };
        node(
            ui.0,
            token,
            CNode {
                kind: 5,
                role: 2,
                text: "Color".into(),
                style: &style,
                ..CNode::default()
            },
        );
    }
    assert_eq!(pear_ui_pass(ui.0), 0);
    let (mut list, mut count) = (ptr::null(), 0);
    // SAFETY: outputs are live; snapshot bytes are read before any replacement.
    unsafe {
        assert_eq!(pear_ui_accessible(ui.0, &mut list, &mut count), 1);
        assert_eq!(count, 12);
        for entry in std::slice::from_raw_parts(list, count) {
            assert_eq!(entry.name.copy::<String>().unwrap(), "Color");
            assert_eq!((entry.w, entry.h), (80., 40.));
        }
    }
}

#[test]
fn gpu_commands_validate_and_consume_inputs() {
    let ui = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    let style = CStyle {
        set: 24,
        width: 80.,
        height: 80.,
        ..Default::default()
    };
    let canvas = node(
        ui.0,
        1,
        CNode {
            kind: 7,
            style: &style,
            ..Default::default()
        },
    );
    let send =
        |items: &[CPaint]| unsafe { pear_ui_paint(ui.0, canvas, items.as_ptr(), items.len()) };
    let vertex = CPaint {
        kind: 20,
        ..Default::default()
    };
    let shader = CPaint {
        kind: 23,
        text: "fn shade(uv: vec2f) -> vec4f { return frame.params; }".into(),
        ..vertex
    };
    let image = CPaint {
        kind: 22,
        x: 1.,
        y: 1.,
        text: "ff0000ff".into(),
        ..vertex
    };
    rejected(ui.0, send(&[vertex]), "GPU inputs need a shader draw");
    rejected(
        ui.0,
        send(&[vertex, shader]),
        "GPU drawing needs a source and complete triangles",
    );
    rejected(
        ui.0,
        send(&[CPaint { x: 2., ..image }]),
        "expected eight hex digits per GPU texture pixel",
    );
    rejected(
        ui.0,
        send(&[CPaint {
            text: "xx000000".into(),
            ..image
        }]),
        "invalid GPU texture hex",
    );
    rejected(
        ui.0,
        send(&[CPaint {
            x: f32::NAN,
            ..vertex
        }]),
        "invalid GPU input",
    );
    let native = CPaint {
        kind: 24,
        text: "sample".into(),
        ..vertex
    };
    rejected(
        ui.0,
        send(&[image, native]),
        "native GPU callbacks do not accept shader inputs",
    );
    assert_eq!(
        send(&[
            vertex,
            vertex,
            vertex,
            image,
            CPaint {
                kind: 21,
                x: 1.,
                ..vertex
            },
            shader,
            native
        ]),
        1
    );
}

#[test]
fn paint_errors_allow_later_valid_commands_to_be_drawn() {
    let ui = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    let style = CStyle {
        set: (1 << 3) | (1 << 4),
        width: 80.,
        height: 80.,
        ..Default::default()
    };
    let canvas = node(
        ui.0,
        1,
        CNode {
            kind: 7,
            style: &style,
            ..Default::default()
        },
    );
    let base = CPaint {
        color: 2 << 40 | 0xff0000ff,
        w: 30.,
        h: 30.,
        ..Default::default()
    };
    let bad = [0xff];
    let cases = [
        (
            CPaint {
                kind: u32::MAX,
                ..base
            },
            "invalid UI paint kind",
        ),
        (CPaint { color: 0, ..base }, "paint requires a UI color"),
        (
            CPaint { color: 1, ..base },
            "invalid UI color or theme token",
        ),
        (
            CPaint {
                x: f32::NAN,
                ..base
            },
            "invalid UI paint dimensions",
        ),
        (
            CPaint {
                stroke: -1.,
                ..base
            },
            "invalid UI paint dimensions",
        ),
        (
            CPaint {
                radius: f32::INFINITY,
                ..base
            },
            "invalid UI paint dimensions",
        ),
        (CPaint { size: 513., ..base }, "invalid UI paint dimensions"),
        (
            CPaint { w: -1., ..base },
            "invalid UI paint kind, rectangle or text size",
        ),
        (
            CPaint {
                kind: 3,
                size: 0.,
                ..base
            },
            "invalid UI paint kind, rectangle or text size",
        ),
        (
            CPaint {
                text: Text {
                    data: bad.as_ptr(),
                    length: 1,
                },
                ..base
            },
            "UI text must be UTF-8",
        ),
    ];
    // SAFETY: all commands are stack values with valid live buffers, except checked null cases.
    unsafe {
        rejected(
            ui.0,
            pear_ui_paint(ui.0, canvas, ptr::null(), MAX_PAINT + 1),
            "UI input length exceeds 100000",
        );
        rejected(
            ui.0,
            pear_ui_paint(ui.0, canvas, ptr::without_provenance(1), 1),
            "null or misaligned UI pointer",
        );
        for (paint, message) in cases {
            rejected(ui.0, pear_ui_paint(ui.0, canvas, &paint, 1), message);
        }
        let large = "x".repeat(MAX_TEXT / 2 + 1);
        let large_paints = [CPaint {
            text: large.as_str().into(),
            ..base
        }; 2];
        rejected(
            ui.0,
            pear_ui_paint(ui.0, canvas, large_paints.as_ptr(), 2),
            "Canvas exceeds 1 MiB of text",
        );
        let green = [0u8, 255, 0, 255];
        let command = |kind, x, y| CPaint {
            kind,
            x,
            y,
            ..Default::default()
        };
        let blue = 2 << 40 | 0x0000ffff;
        let paints = [
            base,
            CPaint {
                kind: 1,
                x: 40.,
                y: 40.,
                radius: 8.,
                ..base
            },
            CPaint {
                kind: 2,
                x: 40.,
                y: 60.,
                w: 70.,
                h: 60.,
                stroke: 2.,
                ..base
            },
            CPaint {
                kind: 3,
                y: 70.,
                size: 12.,
                text: "Hi".into(),
                ..base
            },
            command(11, 0., 0.),
            CPaint {
                h: 1.,
                radius: 40.,
                ..command(13, 1., 0.)
            },
            command(4, 0., 0.),
            command(5, 0., 0.),
            command(6, 30., 0.),
            CPaint {
                w: 30.,
                h: 30.,
                ..command(7, 35., 15.)
            },
            CPaint {
                w: 8.,
                h: 30.,
                radius: 0.,
                stroke: 30.,
                ..command(8, 20., 30.)
            },
            command(9, 0., 0.),
            command(14, 0., 0.),
            CPaint {
                w: 40.,
                h: 40.,
                color: blue,
                ..command(0, -8., -8.)
            },
            CPaint {
                w: 30.,
                color: base.color,
                ..command(15, 0., 0.)
            },
            CPaint {
                color: blue,
                ..command(19, 0., 0.)
            },
            CPaint {
                color: base.color,
                stroke: 2.,
                ..command(10, 0., 0.)
            },
            command(11, 1., 0.),
            command(18, 1., 0.),
            CPaint {
                radius: 1.,
                stroke: 1.,
                w: 16.,
                h: 8.,
                text: Text {
                    data: green.as_ptr(),
                    length: green.len(),
                },
                ..command(17, 20., 12.)
            },
            command(18, 0., 0.),
            command(12, 90., 0.),
            command(4, 0., 0.),
            command(5, 40., -24.),
            command(6, 60., -24.),
            command(6, 60., -4.),
            command(6, 40., -4.),
            command(9, 0., 0.),
            CPaint {
                w: 10.,
                color: blue,
                ..command(16, 50., -14.)
            },
            CPaint {
                color: base.color,
                ..command(19, 0., 0.)
            },
            CPaint {
                text: "fn shade(uv: vec2f) -> vec4f {
                    if all(uv * frame.resolution > vec2f(60.)) { return vec4f(0., 1., 0., 1.); }
                    return vec4f(0.);
                }"
                .into(),
                ..command(23, 0., 0.)
            },
            CPaint {
                color: blue,
                w: 8.,
                h: 8.,
                ..command(0, 64., -72.)
            },
        ];
        assert_eq!(
            pear_ui_paint(ui.0, canvas, paints.as_ptr(), paints.len()),
            1
        );
        assert_eq!(pear_ui_pass(ui.0), 0);
        let path = format!("abi-screenshot-{}.png", std::process::id());
        assert_eq!(
            pear_ui_screenshot(ui.0, path.as_str().into()),
            1,
            "{}",
            error(ui.0)
        );
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut rgba).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (400, 300, png::ColorType::Rgba)
        );
        let pixel = 4 * (2 * info.width as usize + 2);
        assert_eq!(&rgba[pixel..pixel + 4], &[255, 0, 0, 255]);
        let sample = |x: usize, y: usize| {
            let at = 4 * (y * info.width as usize + x);
            &rgba[at..at + 4]
        };
        assert_eq!(sample(24, 15), &[0, 0, 0, 255]);
        assert_eq!(sample(33, 15), &[0, 255, 0, 255]);
        assert!(sample(45, 10)[0] > 180);
        assert!(sample(65, 10)[2] > 180);
        assert_eq!(sample(35, 5), sample(78, 5));
        assert!(sample(14, 50)[2] > 210);
        assert!(sample(23, 50)[0] > 210);
        assert_eq!(sample(76, 76), &[0, 255, 0, 255]);
        assert_eq!(sample(68, 68), &[0, 0, 255, 255]);
        assert_eq!(pear_ui_screenshot(ui.0, Text::default()), -1);
        assert!(error(ui.0).starts_with("cannot create UI screenshot: "));
        assert_eq!(pear_ui_next(ui.0), 1);
    }
}

#[test]
fn outputs_are_checked_before_state_is_changed() {
    let ui = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    let id = node(ui.0, 1, CNode::default());
    // SAFETY: null/misaligned outputs are rejected before write or any state-changing work.
    unsafe {
        for output in [ptr::null_mut(), ptr::without_provenance_mut(1)] {
            rejected(
                ui.0,
                pear_ui_event(ui.0, id, output),
                "null or misaligned UI pointer",
            );
        }
        for output in [ptr::null_mut(), ptr::without_provenance_mut(1)] {
            rejected(
                ui.0,
                pear_ui_window(ui.0, 2, 3, 20., output, &mut 0),
                "null or misaligned UI pointer",
            );
            rejected(
                ui.0,
                pear_ui_window(ui.0, 2, 3, 20., &mut 0, output),
                "null or misaligned UI pointer",
            );
        }
        let (mut first, mut end) = (99, 99);
        assert_eq!(pear_ui_window(ui.0, 2, 3, 20., &mut first, &mut end), 1);
        assert_eq!((first, end), (0, 3));
        for (count, height) in [(u32::MAX as u64 + 1, 20.), (1, f64::NAN), (1, 1_000_001.)] {
            rejected(
                ui.0,
                pear_ui_window(ui.0, 2, count, height, &mut first, &mut end),
                "invalid lazy list count or row height",
            );
            assert_eq!((first, end), (0, 3));
        }
        let (mut list, mut issues, mut count) = (ptr::null(), ptr::null(), 99);
        for output in [ptr::null_mut(), ptr::without_provenance_mut(1)] {
            rejected(
                ui.0,
                pear_ui_accessible(ui.0, output, &mut count),
                "null or misaligned UI pointer",
            );
            rejected(
                ui.0,
                pear_ui_audit(ui.0, output.cast(), &mut count),
                "null or misaligned UI pointer",
            );
        }
        for output in [ptr::null_mut(), ptr::without_provenance_mut(1)] {
            rejected(
                ui.0,
                pear_ui_accessible(ui.0, &mut list, output),
                "null or misaligned UI pointer",
            );
            rejected(
                ui.0,
                pear_ui_audit(ui.0, &mut issues, output),
                "null or misaligned UI pointer",
            );
        }
        assert_eq!(count, 99);
    }
    assert_eq!(pear_ui_pass(ui.0), 0);
}

#[test]
fn scopes_slots_reuse_and_wrong_order_recover_at_the_next_pass() {
    let ui = Ui::open();
    for result in [
        pear_ui_push(ui.0, 1, 0),
        pear_ui_reuse(ui.0),
        pear_ui_place(ui.0, 1),
    ] {
        assert_eq!(result, -1);
    }
    assert_eq!(error(ui.0), "no active UI pass");
    assert_eq!(pear_ui_scope(ui.0), 0);
    assert_eq!(pear_ui_slot(ui.0, 1), 0);
    assert_eq!(pear_ui_pass(ui.0), 2);
    rejected(
        ui.0,
        pear_ui_next(ui.0),
        "finish the current UI pass before next",
    );
    rejected(ui.0, pear_ui_pop(ui.0), "unbalanced UI scope or slot");
    rejected(ui.0, pear_ui_end_slot(ui.0), "unbalanced UI scope or slot");
    rejected(ui.0, pear_ui_end_row(ui.0), "no open lazy row slot");
    assert_eq!(pear_ui_push(ui.0, 1, 42), 1);
    let scope = pear_ui_scope(ui.0);
    assert_ne!(scope, 0);
    assert_eq!(pear_ui_alive(ui.0, scope), 0);
    assert_eq!(pear_ui_reuse(ui.0), 0);
    node(
        ui.0,
        2,
        CNode {
            kind: 5,
            role: 2,
            text: "Saved".into(),
            ..Default::default()
        },
    );
    assert_eq!(pear_ui_pop(ui.0), 1);
    let slot = pear_ui_slot(ui.0, 3);
    assert_ne!(slot, 0);
    rejected(
        ui.0,
        pear_ui_place(ui.0, slot),
        "UI slot is open, stale, or already placed",
    );
    node(
        ui.0,
        4,
        CNode {
            kind: 5,
            ..Default::default()
        },
    );
    assert_eq!(pear_ui_end_row(ui.0), 1);
    rejected(
        ui.0,
        pear_ui_place(ui.0, slot),
        "UI slot is open, stale, or already placed",
    );
    let empty = pear_ui_slot(ui.0, 5);
    assert_eq!(pear_ui_end_row(ui.0), 0);
    assert_eq!(pear_ui_place(ui.0, empty), 1);
    let content = pear_ui_slot(ui.0, 6);
    node(
        ui.0,
        7,
        CNode {
            kind: 5,
            ..Default::default()
        },
    );
    assert_eq!(pear_ui_end_slot(ui.0), 1);
    node(
        ui.0,
        8,
        CNode {
            kind: 0,
            role: 1,
            content,
            ..Default::default()
        },
    );
    assert_eq!(pear_ui_pass(ui.0), 0);
    assert_eq!(pear_ui_alive(ui.0, scope), 1);
    assert_eq!(pear_ui_pass(ui.0), 2);
    assert_eq!(pear_ui_push(ui.0, 1, 42), 1);
    assert_eq!(pear_ui_reuse(ui.0), 1);
    rejected(
        ui.0,
        pear_ui_push(ui.0, 2, 0),
        "cannot add contents to a reused UI scope",
    );
    assert_eq!(pear_ui_pop(ui.0), 1);
    rejected(
        ui.0,
        pear_ui_place(ui.0, empty),
        "UI slot is open, stale, or already placed",
    );
    assert_eq!(pear_ui_pass(ui.0), 0);
    assert_eq!(pear_ui_pass(ui.0), 2);
    assert_eq!(pear_ui_push(ui.0, 1, 42), 1);
    rejected(
        ui.0,
        pear_ui_pass(ui.0),
        "unclosed UI scope or slot at end of build",
    );
    assert_eq!(pear_ui_next(ui.0), 1);
    assert_eq!(pear_ui_pass(ui.0), 2);
    assert_eq!(pear_ui_pass(ui.0), 0);
    assert_eq!(pear_ui_alive(ui.0, scope), 0);
}

#[test]
fn handles_and_panics_have_distinct_failure_and_cleanup_contracts() {
    let ui = Ui::open();
    let missing = ptr::without_provenance_mut(usize::MAX);
    for handle in [ptr::null_mut(), missing] {
        assert_eq!(pear_ui_next(handle), -1);
        assert_eq!(error(ptr::null_mut()), BAD_HANDLE);
        assert_eq!(pear_ui_scope(handle), 0);
        assert_eq!(pear_ui_alive(handle, 0), -1);
        pear_ui_close(handle);
        assert_eq!(error(ptr::null_mut()), BAD_HANDLE);
    }
    assert_eq!(guard(missing, -1, |_| panic!("no host")), -1);
    assert_eq!(error(ptr::null_mut()), "UI host panicked");
    assert_eq!(command(ui.0, |_| panic!("host")), -1);
    assert_eq!(error(ui.0), "UI host panicked; close this window");
    assert_eq!(pear_ui_pass(ui.0), -1);
    pear_ui_close(ui.0);
    assert_eq!(error(ui.0), BAD_HANDLE);
    assert_eq!(pear_ui_next(ui.0), -1);
    let other = Ui::open();
    assert_ne!(other.0, ui.0);
    assert_eq!(pear_ui_next(other.0), 1);
    // Do not double-close this deliberately closed handle via Drop.
    std::mem::forget(ui);
}

fn controls(ui: Handle) -> [u64; 4] {
    [
        node(
            ui,
            1,
            CNode {
                kind: 5,
                role: 4,
                flags: 3,
                text: "Save".into(),
                ..Default::default()
            },
        ),
        node(
            ui,
            2,
            CNode {
                kind: 6,
                role: 7,
                flags: 1,
                label: "Name".into(),
                hint: "Your name".into(),
                ..Default::default()
            },
        ),
        node(
            ui,
            3,
            CNode {
                kind: 7,
                role: 8,
                flags: 17,
                label: "Volume".into(),
                value: 3.,
                maximum: 10.,
                step: 1.,
                ..Default::default()
            },
        ),
        node(
            ui,
            4,
            CNode {
                kind: 5,
                role: 2,
                text: "Static".into(),
                ..Default::default()
            },
        ),
    ]
}

#[test]
fn sent_input_produces_c_events_and_failed_input_keeps_the_session_usable() {
    let ui = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    let [button, input, slider, label] = controls(ui.0);
    assert_eq!(pear_ui_pass(ui.0), 0);
    let bad = [0xff];
    let cases = [
        (5, 0, Text::default(), 0., 0., "invalid UI input kind"),
        (
            0,
            u64::MAX,
            Text::default(),
            0.,
            0.,
            "unknown or stale UI input target",
        ),
        (
            0,
            0,
            Text::default(),
            0.,
            0.,
            "unknown or stale UI input target",
        ),
        (
            1,
            button,
            "Hi".into(),
            0.,
            0.,
            "UI text input requires an enabled, focusable Input target",
        ),
        (
            2,
            label,
            "Tab".into(),
            0.,
            0.,
            "UI key input requires an enabled, focusable target",
        ),
        (2, input, "Unknown".into(), 0., 0., "unknown UI key"),
        (
            4,
            0,
            Text::default(),
            f64::NAN,
            300.,
            "UI input values must be finite",
        ),
        (
            4,
            0,
            Text::default(),
            400.,
            f64::INFINITY,
            "UI input values must be finite",
        ),
        (
            4,
            0,
            Text::default(),
            0.,
            300.,
            "invalid UI window dimensions or scale",
        ),
        (
            4,
            0,
            Text::default(),
            f64::MAX,
            300.,
            "invalid UI window dimensions or scale",
        ),
        (
            1,
            input,
            Text {
                data: bad.as_ptr(),
                length: 1,
            },
            0.,
            0.,
            "UI text must be UTF-8",
        ),
        (
            1,
            input,
            Text {
                data: ptr::null(),
                length: MAX_TEXT + 1,
            },
            0.,
            0.,
            "UI input length exceeds 1048576",
        ),
    ];
    // SAFETY: all input text is live; excessive lengths fail before dereferencing null.
    unsafe {
        for (kind, id, text, x, y, message) in cases {
            rejected(ui.0, pear_ui_send(ui.0, kind, id, text, x, y), message);
        }
        for (kind, id, text, value, event_kind, expected_text) in [
            (0, button, Text::default(), 0., 1, ""),
            (1, input, "Ada 🥐".into(), 0., 2, "Ada 🥐"),
            (3, slider, Text::default(), 7., 3, ""),
            (2, input, "Enter".into(), 0., 4, ""),
        ] {
            assert_eq!(
                pear_ui_send(ui.0, kind, id, text, value, 0.),
                1,
                "{}",
                error(ui.0)
            );
            assert_eq!(pear_ui_pass(ui.0), 1);
            assert_eq!(controls(ui.0), [button, input, slider, label]);
            rejected(
                ui.0,
                pear_ui_event(ui.0, id, ptr::null_mut()),
                "null or misaligned UI pointer",
            );
            let mut event = CEvent::default();
            assert_eq!(pear_ui_event(ui.0, id, &mut event), 1);
            assert_eq!(event.kind, event_kind);
            assert_eq!(event.text.copy::<String>().unwrap(), expected_text);
            assert_eq!(event.value, value);
            assert_eq!((event.x, event.y, event.pressed), (0., 0., 0));
            assert_eq!(pear_ui_event(ui.0, id, &mut event), 0);
            assert_eq!(event.kind, 0);
            assert_eq!(pear_ui_pass(ui.0), 2);
            assert_eq!(controls(ui.0), [button, input, slider, label]);
            assert_eq!(pear_ui_pass(ui.0), 0);
        }
        assert_eq!(pear_ui_send(ui.0, 2, input, "Home".into(), 0., 0.), 1);
        assert_eq!(pear_ui_send(ui.0, 2, 0, "Tab".into(), 0., 0.), 1);
        assert_eq!(pear_ui_send(ui.0, 4, 0, Text::default(), 400., 300.), 1);
    }
    // There is no C send-pointer operation. The native adapter supplies this event.
    assert_eq!(
        command(ui.0, |s| s.window.enqueue(Event {
            node: button,
            kind: EventKind::Pointer {
                x: 12.,
                y: 34.,
                pressed: true
            }
        })),
        1
    );
    assert_eq!(pear_ui_pass(ui.0), 1);
    controls(ui.0);
    let mut event = CEvent::default();
    // SAFETY: output is initialized writable storage, valid for this call.
    assert_eq!(unsafe { pear_ui_event(ui.0, button, &mut event) }, 1);
    assert_eq!(
        (event.kind, event.x, event.y, event.pressed),
        (5, 12., 34., 1)
    );
}

#[test]
fn foreign_node_and_slot_handles_fail_and_snapshots_own_their_messages() {
    let ui = Ui::open();
    let other = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    assert_eq!(pear_ui_pass(other.0), 2);
    let foreign = node(other.0, 1, CNode::default());
    let foreign_slot = pear_ui_slot(other.0, 2);
    assert_eq!(pear_ui_end_slot(other.0), 1);
    rejected(
        ui.0,
        pear_ui_place(ui.0, foreign_slot),
        "UI slot is open, stale, or already placed",
    );
    // SAFETY: empty input slices never dereference their null pointer.
    unsafe {
        rejected(
            ui.0,
            pear_ui_event(ui.0, foreign, &mut CEvent::default()),
            "unknown or stale UI node",
        );
        rejected(
            ui.0,
            pear_ui_paint(ui.0, foreign, ptr::null(), 0),
            "unknown or stale UI node",
        );
    }
    node(
        ui.0,
        1,
        CNode {
            kind: 7,
            role: 4,
            flags: 3,
            ..Default::default()
        },
    );
    let all_flags = node(
        ui.0,
        2,
        CNode {
            kind: 5,
            role: 5,
            flags: 127,
            text: "All flags".into(),
            description: "Description".into(),
            ..Default::default()
        },
    );
    assert_eq!(pear_ui_pass(ui.0), 0);
    // SAFETY: the foreign target is an opaque integer; input text is empty.
    unsafe {
        rejected(
            ui.0,
            pear_ui_send(ui.0, 0, foreign, Text::default(), 0., 0.),
            "unknown or stale UI input target",
        );
        let (mut list, mut count) = (ptr::null(), 0);
        assert_eq!(pear_ui_accessible(ui.0, &mut list, &mut count), 1);
        let accessible = std::slice::from_raw_parts(list, count);
        let entry = accessible.iter().find(|a| a.id == all_flags).unwrap();
        assert_eq!(entry.flags, 127);
        assert_eq!(entry.description.copy::<String>().unwrap(), "Description");
        let (mut issues, mut issue_count) = (ptr::null(), 0);
        assert_eq!(pear_ui_audit(ui.0, &mut issues, &mut issue_count), 1);
        let issues = std::slice::from_raw_parts(issues, issue_count);
        let missing = issues
            .iter()
            .find(|i| i.code.copy::<String>().unwrap() == "missing-name")
            .unwrap();
        assert_eq!(
            missing.message.copy::<String>().unwrap(),
            "This button has no name. Add a label."
        );
        assert_eq!(missing.name.copy::<String>().unwrap(), "");
        assert_ne!(missing.id, 0);
        assert_eq!(entry.description.copy::<String>().unwrap(), "Description");
        assert_eq!(pear_ui_audit(ui.0, &mut ptr::null(), &mut 0), 1);
        assert_eq!(pear_ui_accessible(ui.0, &mut ptr::null(), &mut 0), 1);
    }
}

#[test]
fn bad_screenshot_text_and_disabled_targets_report_errors() {
    let ui = Ui::open();
    // SAFETY: empty path has no bytes to read; no frame has yet been built.
    unsafe {
        rejected(
            ui.0,
            pear_ui_screenshot(ui.0, Text::default()),
            "build a UI frame before taking a screenshot",
        );
        rejected(
            ui.0,
            pear_ui_screenshot(
                ui.0,
                Text {
                    data: ptr::null(),
                    length: 1,
                },
            ),
            "null or misaligned UI pointer",
        );
    }
    assert_eq!(pear_ui_pass(ui.0), 2);
    let input = node(
        ui.0,
        2,
        CNode {
            kind: 6,
            role: 7,
            flags: 9,
            label: "Name".into(),
            ..Default::default()
        },
    );
    assert_eq!(pear_ui_pass(ui.0), 0);
    // SAFETY: input strings are static and the node is an opaque handle owned by ui.
    unsafe {
        for (kind, text, message) in [
            (
                1,
                "Ada",
                "UI text input requires an enabled, focusable Input target",
            ),
            (
                2,
                "Enter",
                "UI key input requires an enabled, focusable target",
            ),
        ] {
            rejected(
                ui.0,
                pear_ui_send(ui.0, kind, input, text.into(), 0., 0.),
                message,
            );
        }
        let (mut list, mut count) = (ptr::null(), 0);
        assert_eq!(pear_ui_accessible(ui.0, &mut list, &mut count), 1);
        assert_eq!(count, 1);
        let child = std::slice::from_raw_parts(list, count)
            .iter()
            .find(|a| a.id == input)
            .unwrap();
        assert_eq!(child.focused, 0);
        assert_eq!(child.value.copy::<String>().unwrap(), "");
    }
    assert_eq!(pear_ui_next(ui.0), 1);
}

#[test]
fn scope_depth_limit_rejects_only_the_excess_entry() {
    let ui = Ui::open();
    assert_eq!(pear_ui_pass(ui.0), 2);
    for site in 1..=128 {
        assert_eq!(pear_ui_push(ui.0, site, 0), 1);
    }
    rejected(
        ui.0,
        pear_ui_push(ui.0, 129, 0),
        "UI scope depth exceeds 128",
    );
    for _ in 0..128 {
        assert_eq!(pear_ui_pop(ui.0), 1);
    }
    node(
        ui.0,
        1,
        CNode {
            kind: 5,
            text: "Recovered".into(),
            ..Default::default()
        },
    );
    assert_eq!(pear_ui_pass(ui.0), 0);
    assert_eq!(pear_ui_next(ui.0), 1);
}
