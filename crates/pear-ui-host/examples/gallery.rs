//! Draws the built-in widgets to PNG files, light and dark side by side at 2x.
//!
//! `cargo run -p pear-ui-host --example gallery -- <directory>`
use pear_ui_host::model::{
    Align, Color, Flags, Frame, Id, Input, Key, Kind, Look, NodeSpec, Paint, Range, Role, Style,
    Token,
};
use pear_ui_host::render::Renderer;
use pear_ui_host::scene::{Rect, Scene};
use pear_ui_host::tree::Tree;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const SCALE: f32 = 2.0;

/// Collects nodes, children first, like the session does.
#[derive(Default)]
struct Page {
    frame: Frame,
    next: Id,
}

const FOCUS: Flags = Flags {
    focus: true,
    click: false,
    checked: false,
    disabled: false,
    drag: false,
    multiline: false,
    password: false,
    decorative: false,
};
const CLICK: Flags = Flags {
    click: true,
    ..FOCUS
};

fn painted(background: Option<Token>, color: Option<Token>) -> Look {
    Look {
        background: background.map(Color::Theme),
        color: color.map(Color::Theme),
        ..Look::default()
    }
}

fn filled(background: Token, color: Token) -> Style {
    Style {
        look: painted(Some(background), Some(color)),
        ..Style::default()
    }
}

fn spaced(padding: f32, gap: f32) -> Style {
    Style {
        padding_x: Some(padding),
        padding_y: Some(padding),
        gap: Some(gap),
        ..Style::default()
    }
}

fn sized(width: Option<f32>, height: f32) -> Style {
    Style {
        width,
        height: Some(height),
        ..Style::default()
    }
}

fn card() -> Style {
    Style {
        radius: Some(12.0),
        border: Some(1.0),
        look: Look {
            border_color: Some(Color::Theme(Token::Border)),
            ..painted(Some(Token::Surface), None)
        },
        ..spaced(16.0, 12.0)
    }
}

impl Page {
    fn add(&mut self, kind: Kind, role: Role, change: impl FnOnce(&mut NodeSpec)) -> u32 {
        self.next += 1;
        let mut spec = NodeSpec {
            id: self.next,
            kind,
            role,
            flags: Flags::default(),
            level: 0,
            text: "".into(),
            label: "".into(),
            description: "".into(),
            hint: "".into(),
            style: Arc::default(),
            range: Range::default(),
            paint: Arc::new([]),
            children: Vec::new(),
        };
        change(&mut spec);
        self.frame.nodes.push(spec);
        self.frame.nodes.len() as u32 - 1
    }

    fn group(&mut self, kind: Kind, style: Style, children: &[u32]) -> u32 {
        self.add(kind, Role::None, |spec| {
            spec.style = style.into();
            spec.children = children.to_vec();
        })
    }

    fn row(&mut self, children: &[u32]) -> u32 {
        let style = Style {
            gap: Some(8.0),
            ..Style::default()
        };
        self.group(Kind::Row, style, children)
    }

    fn label(&mut self, role: Role, text: &str, style: Style) -> u32 {
        self.add(Kind::Text, role, |spec| {
            spec.text = text.into();
            spec.style = style.into();
        })
    }

    fn text(&mut self, text: &str) -> u32 {
        self.label(Role::Text, text, Style::default())
    }

    fn heading(&mut self, text: &str, level: u32) -> u32 {
        let index = self.label(Role::Heading, text, Style::default());
        self.frame.nodes[index as usize].level = level;
        index
    }

    fn button(&mut self, text: &str, style: Style, disabled: bool) -> u32 {
        let index = self.label(Role::Button, text, style);
        self.frame.nodes[index as usize].flags = Flags { disabled, ..CLICK };
        index
    }

    fn input(&mut self, text: &str, label: &str, change: impl FnOnce(&mut Flags)) -> u32 {
        self.add(Kind::Input, Role::TextInput, |spec| {
            spec.text = text.into();
            spec.hint = label.into();
            spec.label = label.into();
            spec.flags = FOCUS;
            change(&mut spec.flags);
        })
    }

    fn check(&mut self, role: Role, text: &str, checked: bool, disabled: bool) -> u32 {
        let index = self.label(role, text, Style::default());
        self.frame.nodes[index as usize].flags = Flags {
            checked,
            disabled,
            ..CLICK
        };
        index
    }

    fn checks(&mut self, role: Role) -> u32 {
        let checks = [
            self.check(role, "Off", false, false),
            self.check(role, "On", true, false),
            self.check(role, "Disabled", true, true),
        ];
        self.row(&checks)
    }

    fn level(&mut self, role: Role, value: f64) -> u32 {
        self.add(Kind::Canvas, role, |spec| {
            spec.label = "Ripeness".into();
            spec.range = Range {
                value,
                minimum: 0.0,
                maximum: 1.0,
                step: 0.01,
            };
            spec.flags.focus = role == Role::Slider;
            spec.flags.drag = role == Role::Slider;
        })
    }

    fn divider(&mut self) -> u32 {
        self.add(Kind::Canvas, Role::None, |spec| {
            spec.flags.decorative = true;
            let look = painted(Some(Token::Border), None);
            spec.style = Style {
                look,
                ..sized(None, 1.0)
            }
            .into();
        })
    }

    fn canvas(&mut self, width: f32, height: f32, paint: Vec<Paint>) -> u32 {
        self.add(Kind::Canvas, Role::Image, |spec| {
            spec.label = "Drawing".into();
            spec.paint = paint.into();
            spec.style = sized(Some(width), height).into();
        })
    }

    fn finish(mut self, gap: f32, children: &[u32]) -> Frame {
        let root = self.group(Kind::Column, spaced(24.0, gap), children);
        self.frame.roots = vec![root];
        self.frame
    }
}

/// One picture: a window size, its content, and the input before the picture.
struct Shot {
    name: &'static str,
    size: [f32; 2],
    frame: fn() -> Frame,
    act: fn(&mut Tree),
}

const SHOTS: &[Shot] = &[
    Shot {
        name: "todos",
        size: [420.0, 260.0],
        frame: todos,
        act: |tree| focus(tree, "New todo"),
    },
    Shot {
        name: "todos-hover",
        size: [420.0, 260.0],
        frame: todos,
        act: |tree| hover(tree, "Remove Pick pears"),
    },
    Shot {
        name: "components",
        size: [420.0, 340.0],
        frame: components,
        act: |tree| tab(tree, 1),
    },
    Shot {
        name: "controls",
        size: [460.0, 600.0],
        frame: controls,
        act: |tree| {
            tab(tree, 1);
            hover(tree, "Accent");
        },
    },
    Shot {
        name: "controls-press",
        size: [460.0, 600.0],
        frame: controls,
        act: |tree| {
            hover(tree, "Default");
            tree.input(Input::PointerDown);
            tab(tree, 10);
        },
    },
    Shot {
        name: "controls-contrast",
        size: [460.0, 600.0],
        frame: controls,
        act: |tree| {
            tree.input(Input::HighContrast(true));
            tab(tree, 2);
            hover(tree, "Default");
        },
    },
    Shot {
        name: "form",
        size: [420.0, 480.0],
        frame: form,
        act: |tree| {
            focus(tree, "Notes");
            key(tree, Key::End, false);
            key(tree, Key::Up, true);
        },
    },
    Shot {
        name: "scroll",
        size: [420.0, 320.0],
        frame: scroll,
        act: |tree| {
            hover(tree, "Row 3");
            tree.input(Input::Wheel { dx: 0.0, dy: -90.0 });
        },
    },
    Shot {
        name: "lazy",
        size: [420.0, 320.0],
        frame: lazy,
        act: |tree| {
            hover(tree, "Row 3");
            tree.input(Input::Wheel { dx: 0.0, dy: -40.0 });
        },
    },
    Shot {
        name: "drawing",
        size: [420.0, 320.0],
        frame: drawing,
        act: |_| {},
    },
];

fn find(tree: &Tree, name: &str) -> (Id, Rect) {
    let items = tree.accessible();
    let item = items.iter().find(|item| item.name == name);
    item.map(|item| (item.id, item.bounds))
        .unwrap_or_else(|| panic!("no node with the name {name}"))
}

fn focus(tree: &mut Tree, name: &str) {
    let id = find(tree, name).0;
    tree.input(Input::Focus(id));
}

fn hover(tree: &mut Tree, name: &str) {
    let rect = find(tree, name).1;
    let (x, y) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    tree.input(Input::PointerMove { x, y });
}

fn key(tree: &mut Tree, key: Key, shift: bool) {
    let command = false;
    tree.input(Input::Key {
        key,
        shift,
        command,
    });
}

fn tab(tree: &mut Tree, count: usize) {
    for _ in 0..count {
        key(tree, Key::Tab, false);
    }
}

fn todos() -> Frame {
    let mut page = Page::default();
    let title = page.heading("My todos", 1);
    let input = page.input("", "New todo", |_| {});
    page.frame.nodes[input as usize].hint = "What next?".into();
    let add = page.button("Add", Style::default(), true);
    let mut rows = vec![title, page.row(&[input, add])];
    for (name, done) in [
        ("Pick pears", true),
        ("Write to Ada", false),
        ("Water the tree", false),
    ] {
        let check = page.check(Role::Checkbox, name, done, false);
        let danger = filled(Token::Danger, Token::OnDanger);
        let remove = page.button("Remove", danger, false);
        page.frame.nodes[remove as usize].label = format!("Remove {name}").into();
        rows.push(page.row(&[check, remove]));
    }
    page.finish(12.0, &rows)
}

fn components() -> Frame {
    let mut page = Page::default();
    let title = page.heading("Basket", 2);
    let fewer = page.button("Fewer pears", Style::default(), true);
    let count = page.text("0");
    let more = page.button("More pears", Style::default(), false);
    let stepper = page.row(&[fewer, count, more]);
    let status = page.label(Role::Status, "", Style::default());
    let basket = page.group(Kind::Column, card(), &[title, stepper, status]);
    let title = page.heading("Ripeness", 2);
    let slider = page.level(Role::Slider, 0.5);
    let meter = [(200.0, Token::Track), (100.0, Token::Accent)];
    let meter = meter.map(|(width, token)| bar(0.0, 0.0, [width, 16.0], 8.0, token));
    let meter = page.canvas(200.0, 16.0, meter.to_vec());
    let ripeness = page.group(Kind::Column, card(), &[title, slider, meter]);
    page.finish(16.0, &[basket, ripeness])
}

fn bar(x: f32, y: f32, [w, h]: [f32; 2], radius: f32, token: Token) -> Paint {
    Paint::Rect {
        rect: Rect { x, y, w, h },
        radius,
        stroke: 0.0,
        color: Color::Theme(token),
    }
}

fn controls() -> Frame {
    let mut page = Page::default();
    let accent = filled(Token::Accent, Token::OnAccent);
    let danger = filled(Token::Danger, Token::OnDanger);
    let buttons = [
        page.button("Default", Style::default(), false),
        page.button("Accent", accent.clone(), false),
        page.button("Danger", danger, false),
        page.button("Disabled", Style::default(), true),
        page.button("Off", accent, true),
    ];
    let words = page.text("Text beside");
    let link = page.label(Role::Link, "a link", Style::default());
    page.frame.nodes[link as usize].flags = CLICK;
    let label = page.text("Name");
    let field = page.input("Ada Lovelace", "Name", |_| {});
    let save = page.button("Save", Style::default(), false);
    let muted = Style {
        look: painted(None, Some(Token::Muted)),
        ..Style::default()
    };
    let long = "A longer paragraph wraps at the edge of its box. It keeps an even line \
                height, and it uses the muted color of the theme.";
    let all = [
        page.heading("Heading one", 1),
        page.heading("Heading two", 2),
        page.heading("Heading three", 3),
        page.row(&buttons),
        page.row(&[words, link]),
        page.checks(Role::Checkbox),
        page.checks(Role::Switch),
        page.row(&[label, field, save]),
        page.level(Role::Slider, 0.35),
        page.level(Role::Progress, 0.6),
        page.divider(),
        page.label(Role::Text, long, muted),
        page.label(Role::Alert, "The name is already in use.", Style::default()),
    ];
    page.finish(14.0, &all)
}

fn form() -> Frame {
    let mut page = Page::default();
    let text = "First line of a note.\nThe second line is long enough to wrap in this box, \
                so it takes two lines.\nThird.\nFourth.\nFifth.\nSixth.\nSeventh.\nEighth.\n\
                Ninth.\nTenth.\nEleventh.\nTwelfth.";
    let cancel = page.button("Cancel", Style::default(), false);
    let save = page.button("Save", filled(Token::Accent, Token::OnAccent), false);
    let actions = Style {
        justify: Some(Align::End),
        gap: Some(8.0),
        ..Style::default()
    };
    let all = [
        page.heading("Account", 2),
        page.input("ada", "User name", |_| {}),
        page.input("opensesame", "Password", |flags| flags.password = true),
        page.input(text, "Notes", |flags| flags.multiline = true),
        page.input("", "Empty and disabled", |flags| flags.disabled = true),
        page.group(Kind::Row, actions, &[cancel, save]),
    ];
    let shadow = Style {
        shadow: Some(24.0),
        ..card()
    };
    let form = page.group(Kind::Column, shadow, &all);
    page.finish(0.0, &[form])
}

/// A row that reacts to the pointer, with other content than text alone.
fn choice(page: &mut Page, index: usize) -> u32 {
    let text = page.text(&format!("Row {index}"));
    let style = Style {
        radius: Some(6.0),
        border: Some(0.0),
        justify: Some(Align::Start),
        look: painted(Some(Token::Surface), None),
        hover: painted(Some(Token::Raised), None),
        ..spaced(10.0, 0.0)
    };
    page.add(Kind::Row, Role::Button, |spec| {
        spec.flags = CLICK;
        spec.style = style.into();
        spec.children = vec![text];
    })
}

fn scroll() -> Frame {
    let mut page = Page::default();
    let title = page.heading("Scroll", 2);
    let rows: Vec<u32> = (1..=20).map(|index| choice(&mut page, index)).collect();
    let wide = Style {
        align: Some(Align::Stretch),
        ..Style::default()
    };
    let list = page.group(Kind::Column, wide, &rows);
    let style = Style {
        padding_x: Some(6.0),
        padding_y: Some(6.0),
        ..card()
    };
    let list = page.group(Kind::Scroll, style, &[list]);
    page.finish(12.0, &[title, list])
}

fn lazy() -> Frame {
    let mut page = Page::default();
    let title = page.heading("One hundred thousand rows", 2);
    let rows: Vec<u32> = (0..14)
        .map(|index| {
            let text = page.text(&format!("Row {index}"));
            page.row(&[text])
        })
        .collect();
    let list = page.add(Kind::Lazy, Role::List, |spec| {
        spec.label = "Rows".into();
        spec.style = card().into();
        spec.range = Range {
            value: 100_000.0,
            minimum: 0.0,
            maximum: 14.0,
            step: 32.0,
        };
        spec.children = rows;
    });
    page.finish(12.0, &[title, list])
}

fn chart() -> Vec<Paint> {
    let mut paint = vec![
        Paint::Line {
            from: [0.0, 119.5],
            to: [372.0, 119.5],
            width: 1.0,
            color: Color::Theme(Token::Border),
        },
        Paint::Text {
            at: [0.0, 0.0],
            size: 12.0,
            color: Color::Theme(Token::Muted),
            text: "Pears each day".into(),
        },
        Paint::Circle {
            center: [350.0, 20.0],
            radius: 12.0,
            stroke: 2.0,
            color: Color::Theme(Token::Danger),
        },
    ];
    let heights = [40.0, 64.0, 52.0, 88.0, 72.0, 30.0];
    paint.extend(heights.iter().enumerate().map(|(index, height)| {
        let x = 8.0 + 62.0 * index as f32;
        bar(x, 119.0 - height, [40.0, *height], 4.0, Token::Accent)
    }));
    paint
}

fn drawing() -> Frame {
    let mut page = Page::default();
    let title = page.heading("Canvas and stack", 2);
    let chart = page.canvas(372.0, 120.0, chart());
    let text = page.text("Behind");
    let back = Style {
        width: Some(372.0),
        height: Some(80.0),
        ..card()
    };
    let back = page.group(Kind::Column, back, &[text]);
    let badge = Style {
        radius: Some(10.0),
        padding_x: Some(8.0),
        padding_y: Some(1.0),
        text_size: Some(12.0),
        ..filled(Token::Accent, Token::OnAccent)
    };
    let badge = page.label(Role::Text, "In front", badge);
    let corner = Style {
        align: Some(Align::End),
        justify: Some(Align::Start),
        ..Style::default()
    };
    let stack = page.group(Kind::Stack, corner, &[back, badge]);
    page.finish(16.0, &[title, chart, stack])
}

fn draw(shot: &Shot, dark: bool) -> Scene {
    let [width, height] = shot.size;
    let mut tree = Tree::new(width, height, SCALE);
    tree.input(Input::ReduceMotion(true));
    tree.input(Input::DarkMode(dark));
    tree.commit((shot.frame)());
    let first = tree.tick(Duration::ZERO).scene;
    (shot.act)(&mut tree);
    let last = tree.tick(Duration::ZERO).scene;
    last.or(first).expect("a new window has a scene")
}

fn main() -> Result<(), String> {
    let directory = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let mut renderer = Renderer::new(None)?;
    for shot in SHOTS {
        let [light, dark] = [false, true].map(|dark| draw(shot, dark));
        let row = light.width as usize * 4;
        let (left, right) = (renderer.read(&light)?, renderer.read(&dark)?);
        let pixels: Vec<u8> = left
            .chunks(row)
            .zip(right.chunks(row))
            .flat_map(|(left, right)| [left, right].concat())
            .collect();
        let path = Path::new(&directory).join(format!("{}.png", shot.name));
        write(&path, 2 * light.width, light.height, &pixels)?;
        println!("{}", path.display());
    }
    Ok(())
}

fn write(path: &Path, width: u32, height: u32, pixels: &[u8]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(pixels).map_err(|e| e.to_string())
}
