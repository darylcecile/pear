//! Draws every built-in widget offscreen at 2x, in light, dark and high contrast, and checks
//! the pixels. To look at the pictures, name a folder for the PNG files:
//!
//! `PEAR_UI_GALLERY=<directory> cargo test -p pear-ui-host --test gallery`
use pear_ui_host::model::{
    Accessible, Align, Color, Flags, Frame, Id, Input, Key, Kind, Look, NodeSpec, Paint, Range,
    Role, Style, Token,
};
use pear_ui_host::render::Renderer;
use pear_ui_host::scene::{Rect, Rgba, Scene};
use pear_ui_host::tree::Tree;
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const SCALE: f32 = 2.0;
/// A focus ring reaches this far out of its widget.
const RING: f32 = 4.0;
/// Dark, high contrast.
const THEMES: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

fn renderer() -> Option<RefCell<Renderer>> {
    Renderer::new(None)
        .inspect_err(|e| eprintln!("skipped: {e}"))
        .ok()
        .map(RefCell::new)
}

/// Collects nodes, children first, like the session does.
#[derive(Default)]
struct Page {
    frame: Frame,
}

fn theme(token: Token) -> Option<Color> {
    Some(Color::Theme(token))
}

fn filled(background: Token) -> Style {
    Style {
        look: Look {
            background: theme(background),
            ..Look::default()
        },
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

fn sized(width: f32, height: f32, style: Style) -> Style {
    Style {
        width: Some(width),
        height: Some(height),
        ..style
    }
}

fn card() -> Style {
    Style {
        radius: Some(12.0),
        border: Some(1.0),
        look: filled(Token::Surface).look,
        ..spaced(16.0, 12.0)
    }
}

impl Page {
    fn add(&mut self, kind: Kind, role: Role, text: &str, style: Style, nodes: &[u32]) -> u32 {
        let click = matches!(
            role,
            Role::Button | Role::Link | Role::Checkbox | Role::Switch
        );
        let own_text = matches!(kind, Kind::Text | Kind::Input);
        self.frame.nodes.push(NodeSpec {
            id: self.frame.nodes.len() as Id + 1,
            kind,
            role,
            flags: Flags {
                click,
                focus: click || matches!(role, Role::TextInput | Role::Slider),
                drag: role == Role::Slider,
                ..Flags::default()
            },
            level: 2,
            text: if own_text { text } else { "" }.into(),
            label: if own_text { "" } else { text }.into(),
            description: "".into(),
            hint: "".into(),
            style: style.into(),
            range: Range::default(),
            paint: Arc::new([]),
            children: nodes.to_vec(),
        });
        self.frame.nodes.len() as u32 - 1
    }

    fn node(&mut self, index: u32) -> &mut NodeSpec {
        &mut self.frame.nodes[index as usize]
    }

    fn group(&mut self, kind: Kind, style: Style, nodes: &[u32]) -> u32 {
        self.add(kind, Role::None, "", style, nodes)
    }

    fn row(&mut self, nodes: &[u32]) -> u32 {
        self.group(Kind::Row, spaced(0.0, 8.0), nodes)
    }

    fn text(&mut self, role: Role, text: &str) -> u32 {
        self.add(Kind::Text, role, text, Style::default(), &[])
    }

    fn button(&mut self, text: &str, style: Style) -> u32 {
        self.add(Kind::Text, Role::Button, text, style, &[])
    }

    fn disabled(&mut self, index: u32) -> u32 {
        self.node(index).flags.disabled = true;
        index
    }

    fn input(&mut self, label: &str, text: &str, change: impl FnOnce(&mut NodeSpec)) -> u32 {
        let index = self.add(Kind::Input, Role::TextInput, text, Style::default(), &[]);
        self.node(index).label = label.into();
        change(self.node(index));
        index
    }

    fn checks(&mut self, role: Role, name: &str) -> u32 {
        let checks = ["off", "on", "disabled"].map(|state| {
            let index = self.text(role, &format!("{name} {state}"));
            self.node(index).flags.checked = state != "off";
            self.node(index).flags.disabled = state == "disabled";
            index
        });
        self.row(&checks)
    }

    fn level(&mut self, role: Role, name: &str, value: f64) -> u32 {
        let index = self.add(Kind::Canvas, role, name, Style::default(), &[]);
        self.node(index).range = Range {
            value,
            minimum: 0.0,
            maximum: 1.0,
            step: 0.01,
        };
        index
    }

    fn finish(mut self, style: Style, nodes: &[u32]) -> Frame {
        let root = self.group(Kind::Column, style, nodes);
        self.frame.roots = vec![root];
        self.frame
    }
}

fn controls() -> Frame {
    let mut page = Page::default();
    let default = page.button("Default", Style::default());
    let accent = page.button("Accent", filled(Token::Accent));
    let danger = page.button("Danger", filled(Token::Danger));
    let off = page.button("Off", Style::default());
    let buttons = [default, accent, danger, page.disabled(off)];
    let words = [
        page.text(Role::Text, "Text beside"),
        page.text(Role::Link, "a link"),
    ];
    let line = sized(412.0, 1.0, filled(Token::Border));
    let divider = page.add(Kind::Canvas, Role::Image, "Divider", line, &[]);
    let long = "A longer paragraph wraps at the edge of its box. It keeps an even line height, \
                and it uses the default color of the theme.";
    let all = [
        page.text(Role::Heading, "Heading"),
        page.row(&buttons),
        page.row(&words),
        page.checks(Role::Checkbox, "Box"),
        page.checks(Role::Switch, "Switch"),
        page.level(Role::Slider, "Ripeness", 0.35),
        page.level(Role::Progress, "Picked", 0.6),
        page.level(Role::Progress, "Eaten", 0.0),
        divider,
        page.text(Role::Text, long),
        page.text(Role::Status, "Saved."),
        page.text(Role::Alert, "The name is already in use."),
    ];
    page.finish(spaced(24.0, 14.0), &all)
}

fn form() -> Frame {
    let mut page = Page::default();
    let note = "First line of a note.\nThe second line is long enough to wrap in this box, so it \
                takes two lines.\nThird.\nFourth.\nFifth.\nSixth.\nSeventh.\nEighth.\nNinth.\n\
                Tenth.\nEleventh.\nTwelfth.";
    let hint = |spec: &mut NodeSpec| spec.hint = "Type here".into();
    let empty = page.input("Empty", "", hint);
    let closed = page.input("Closed", "", hint);
    let all = [
        page.input("Name", "Ada Lovelace", |_| {}),
        page.input("Password", "opensesame", |spec| spec.flags.password = true),
        page.input("Notes", note, |spec| spec.flags.multiline = true),
        empty,
        page.disabled(closed),
    ];
    page.finish(spaced(24.0, 12.0), &all)
}

/// A scrolling box with rows that have their own look, and a list that builds only some rows.
fn lists() -> Frame {
    let mut page = Page::default();
    let row = Style {
        radius: Some(6.0),
        border: Some(0.0),
        justify: Some(Align::Start),
        look: filled(Token::Surface).look,
        hover: filled(Token::Raised).look,
        press: Look {
            opacity: Some(0.5),
            ..Look::default()
        },
        ..spaced(10.0, 0.0)
    };
    let mut rows: Vec<u32> = (1..=20)
        .map(|index| {
            let text = page.text(Role::Text, &format!("Text {index}"));
            let name = format!("Row {index}");
            page.add(Kind::Row, Role::Button, &name, row.clone(), &[text])
        })
        .collect();
    // It starts below the visible part of the outer box.
    let inner = page.text(Role::Text, "Inner");
    rows.push(page.group(Kind::Scroll, sized(100.0, 40.0, card()), &[inner]));
    let rows = page.group(Kind::Column, Style::default(), &rows);
    let size = sized(180.0, 240.0, card());
    let scroll = page.add(Kind::Scroll, Role::Group, "Scroll", size.clone(), &[rows]);
    let built: Vec<u32> = (0..14)
        .map(|index| page.text(Role::ListItem, &format!("Item {index}")))
        .collect();
    let lazy = page.add(Kind::Lazy, Role::List, "Lazy", size, &built);
    page.node(lazy).range = Range {
        value: 100_000.0,
        minimum: 0.0,
        maximum: 14.0,
        step: 32.0,
    };
    let both = page.row(&[scroll, lazy]);
    page.finish(spaced(24.0, 0.0), &[both])
}

const BLUE: Color = Color::Fixed(Rgba([0.0, 0.0, 1.0, 1.0]));

fn drawing() -> Frame {
    let mut page = Page::default();
    let [accent, danger] = [Token::Accent, Token::Danger].map(Color::Theme);
    let bar = |x, stroke, color| Paint::Rect {
        rect: Rect {
            x,
            y: 10.0,
            w: 40.0,
            h: 40.0,
        },
        radius: 0.0,
        stroke,
        color,
    };
    let dot = |x, stroke| Paint::Circle {
        center: [x, 30.0],
        radius: 20.0,
        stroke,
        color: danger,
    };
    let line = Paint::Line {
        from: [0.0, 70.0],
        to: [240.0, 70.0],
        width: 2.0,
        color: BLUE,
    };
    let words = Paint::Text {
        at: [250.0, 20.0],
        size: 16.0,
        color: accent,
        text: "Pears".into(),
    };
    let paint = vec![
        bar(0.0, 0.0, BLUE),
        bar(60.0, 2.0, BLUE),
        dot(140.0, 0.0),
        dot(200.0, 2.0),
        line,
        words,
    ];
    let size = sized(300.0, 80.0, Style::default());
    let canvas = page.add(Kind::Canvas, Role::Image, "Drawing", size, &[]);
    page.node(canvas).paint = paint.into();
    let shadow = Style {
        shadow: Some(16.0),
        ..card()
    };
    let text = page.text(Role::Text, "Raised");
    let shadow = page.add(Kind::Column, Role::Group, "Shadow", shadow, &[text]);
    page.finish(spaced(30.0, 30.0), &[canvas, shadow])
}

/// One window with content: its state on screen and the picture of it.
struct Stage<'a> {
    tree: Tree,
    renderer: &'a RefCell<Renderer>,
    scene: Scene,
    pixels: Vec<u8>,
}

impl<'a> Stage<'a> {
    fn new(renderer: &'a RefCell<Renderer>, [width, height]: [f32; 2], frame: Frame) -> Self {
        let mut tree = Tree::new(width, height, SCALE);
        tree.input(Input::ReduceMotion(true));
        tree.commit(frame);
        let mut stage = Self {
            tree,
            renderer,
            scene: Scene::default(),
            pixels: Vec::new(),
        };
        stage.draw(0);
        stage
    }

    fn draw(&mut self, ms: u64) {
        if let Some(scene) = self.tree.tick(Duration::from_millis(ms)).scene {
            self.scene = scene;
        }
        self.pixels = self.renderer.borrow_mut().read(&self.scene).unwrap();
    }

    fn act(&mut self, inputs: impl IntoIterator<Item = Input>) {
        for input in inputs {
            self.tree.input(input);
        }
        self.draw(0);
    }

    fn find(&self, name: &str) -> Accessible {
        let items = self.tree.accessible();
        let item = items.into_iter().find(|item| item.name == name);
        item.unwrap_or_else(|| panic!("no node with the name {name}"))
    }

    fn hover(&self, name: &str) -> Input {
        let Rect { x, y, w, h } = self.find(name).bounds;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        Input::PointerMove { x, y }
    }

    /// The color at a place in logical pixels.
    fn at(&self, x: f32, y: f32) -> [u8; 4] {
        let index = (y * SCALE) as usize * self.scene.width as usize + (x * SCALE) as usize;
        self.pixels[4 * index..4 * index + 4].try_into().unwrap()
    }

    /// The places in logical pixels where `test` accepts the color, from top to bottom.
    fn places(&self, test: impl Fn(usize, [u8; 4]) -> bool) -> Vec<[f32; 2]> {
        let width = self.scene.width as usize;
        let colors = self.pixels.as_chunks::<4>().0.iter().enumerate();
        colors
            .filter(|(index, color)| test(*index, **color))
            .map(|(index, _)| [index % width, index / width].map(|v| (v as f32 + 0.5) / SCALE))
            .collect()
    }

    fn changes(&self, before: &[u8]) -> Vec<[f32; 2]> {
        let before = before.as_chunks::<4>().0;
        self.places(|index, color| before[index] != color)
    }
}

fn holds(rect: Rect, [x, y]: [f32; 2], around: f32) -> bool {
    x > rect.x - around
        && y > rect.y - around
        && x < rect.x + rect.w + around
        && y < rect.y + rect.h + around
}

fn key(key: Key, shift: bool) -> Input {
    let command = false;
    Input::Key {
        key,
        shift,
        command,
    }
}

fn save(name: &str, pictures: &[Stage]) {
    let Some(directory) = std::env::var_os("PEAR_UI_GALLERY") else {
        return;
    };
    let Scene { width, height, .. } = pictures[0].scene;
    let row = width as usize * 4;
    let pixels: Vec<u8> = (0..height as usize)
        .flat_map(|y| pictures.iter().map(move |p| &p.pixels[y * row..][..row]))
        .flatten()
        .copied()
        .collect();
    let file = std::fs::File::create(Path::new(&directory).join(format!("{name}.png"))).unwrap();
    let mut encoder = png::Encoder::new(file, width * pictures.len() as u32, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
}

const CONTROLS: [f32; 2] = [460.0, 560.0];
const FORM: [f32; 2] = [420.0, 480.0];
const LISTS: [f32; 2] = [420.0, 290.0];
const DRAWING: [f32; 2] = [360.0, 240.0];

#[test]
fn every_widget_draws_in_its_own_place_in_each_theme() {
    let Some(renderer) = renderer() else { return };
    let pages = [
        ("controls", CONTROLS, controls as fn() -> Frame, RING),
        ("form", FORM, form, RING),
        ("lists", LISTS, lists, RING),
        // The shadow goes further.
        ("drawing", DRAWING, drawing, 30.0),
    ];
    for (name, size, frame, around) in pages {
        let pictures = THEMES.map(|(dark, contrast)| {
            let mut stage = Stage::new(&renderer, size, frame());
            let theme = [Input::DarkMode(dark), Input::HighContrast(contrast)];
            stage.act(theme.into_iter().chain([key(Key::Tab, false)]));
            stage
        });
        save(name, &pictures);
        for (index, stage) in pictures.iter().enumerate() {
            let page = stage.at(1.0, 1.0);
            let items = stage.tree.accessible();
            let drawn = stage.places(|_, color| color != page);
            let free = |at: &&[f32; 2]| !items.iter().any(|item| holds(item.bounds, **at, around));
            let lost = drawn.iter().find(free);
            assert_eq!(lost, None, "{name} {index}: drawn outside every widget");
            // Rows below the visible part of a scrolling box do not show.
            let visible = |item: &&Accessible| name != "lists" || item.bounds.y < 240.0;
            for item in items.iter().filter(visible) {
                let Rect { x, y, h, .. } = item.bounds;
                let beside = stage.at(x - 5.0, y + h / 2.0);
                let inside = stage.places(|_, color| color != beside);
                let shows = inside.into_iter().any(|at| holds(item.bounds, at, 0.0));
                assert!(shows, "{name} {index}: {} draws nothing", item.name);
            }
            for other in &pictures[..index] {
                assert_ne!(stage.pixels, other.pixels, "{name}: two themes are equal");
            }
        }
    }
}

type Act = fn(&Stage, &str) -> Vec<Input>;

#[test]
fn a_state_changes_only_its_own_widget() {
    let Some(renderer) = renderer() else { return };
    let hover: Act = |stage, name| vec![stage.hover(name)];
    let press: Act = |stage, name| vec![stage.hover(name), Input::PointerDown];
    let tab: Act = |stage, name| {
        // The key shows the ring, and the request moves it.
        let id = stage.find(name).id;
        vec![key(Key::Tab, false), Input::Focus(id)]
    };
    let select: Act = |stage, name| {
        let id = stage.find(name).id;
        let (anchor, focus) = (0, 3);
        vec![Input::Focus(id), Input::Select { id, anchor, focus }]
    };
    let compose: Act = |stage, name| {
        let id = stage.find(name).id;
        vec![Input::Focus(id), Input::Compose(Some("pear".into()))]
    };
    let wheel: Act = |stage, name| vec![stage.hover(name), Input::Wheel { dx: 0.0, dy: -90.0 }];
    let bar: Act = |stage, name| {
        let Rect { x, y, w, .. } = stage.find(name).bounds;
        let (x, y) = (x + w - 4.0, y + 20.0);
        vec![Input::PointerMove { x, y }, Input::PointerDown]
    };
    let (controls, form, lists): (_, _, _) = (
        (CONTROLS, controls as fn() -> Frame),
        (FORM, form as fn() -> Frame),
        (LISTS, lists as fn() -> Frame),
    );
    // The last value is true if the change goes out of the box of the widget.
    let cases = [
        (controls, "Default", hover, false),
        (controls, "Default", press, false),
        (controls, "Default", tab, true),
        (controls, "Accent", hover, false),
        (controls, "a link", hover, false),
        (controls, "a link", tab, true),
        (controls, "Box off", hover, false),
        (controls, "Box on", tab, true),
        (controls, "Switch on", hover, false),
        (controls, "Ripeness", hover, false),
        (controls, "Ripeness", tab, false),
        (form, "Name", hover, false),
        (form, "Name", select, false),
        (form, "Empty", compose, false),
        (lists, "Row 2", hover, false),
        (lists, "Row 2", press, false),
        (lists, "Row 1", tab, true),
        (lists, "Scroll", wheel, false),
        (lists, "Scroll", bar, false),
        (lists, "Lazy", wheel, false),
    ];
    for (index, ((size, frame), name, act, outside)) in cases.into_iter().enumerate() {
        let mut stage = Stage::new(&renderer, size, frame());
        let before = stage.pixels.clone();
        let bounds = stage.find(name).bounds;
        stage.act(act(&stage, name));
        let changes = stage.changes(&before);
        assert!(!changes.is_empty(), "case {index}, {name}: no change");
        let lost = changes.iter().find(|at| !holds(bounds, **at, RING));
        assert_eq!(lost, None, "case {index}, {name}: another place changed");
        let out = changes.iter().any(|at| !holds(bounds, *at, 0.0));
        assert_eq!(out, outside, "case {index}, {name}: outside its box");
    }
}

#[test]
fn a_disabled_widget_ignores_the_pointer_and_an_inactive_window_shows_no_ring() {
    let Some(renderer) = renderer() else { return };
    let mut stage = Stage::new(&renderer, CONTROLS, controls());
    let before = stage.pixels.clone();
    stage.act([stage.hover("Off"), Input::PointerDown, Input::PointerUp]);
    assert_eq!(stage.changes(&before).len(), 0);
    stage.act([key(Key::Tab, false)]);
    assert_ne!(stage.changes(&before).len(), 0);
    stage.act([Input::Active(false)]);
    assert_eq!(stage.changes(&before).len(), 0);
}

#[test]
fn a_canvas_draws_each_shape_where_the_program_puts_it() {
    let Some(renderer) = renderer() else { return };
    let mut stage = Stage::new(&renderer, DRAWING, drawing());
    let Rect { x, y, .. } = stage.find("Drawing").bounds;
    let [page, blue] = [stage.at(1.0, 1.0), [0, 0, 255, 255]];
    let red = stage.at(x + 140.0, y + 30.0);
    let at = |dx, dy| stage.at(x + dx, y + dy);
    assert!(
        red[0] > 150 && red[1] < 80,
        "a filled circle in the theme color: {red:?}"
    );
    for (name, place, expected) in [
        ("rectangle", [20.0, 30.0], blue),
        ("beside the rectangle", [45.0, 30.0], page),
        ("outline", [60.5, 30.0], blue),
        ("inside the outline", [80.0, 30.0], page),
        ("corner of the circle", [122.0, 12.0], page),
        ("ring", [180.5, 30.0], red),
        ("inside the ring", [200.0, 30.0], page),
        ("line", [120.0, 70.0], blue),
        ("below the line", [120.0, 73.0], page),
    ] {
        assert_eq!(at(place[0], place[1]), expected, "{name}");
    }
    let words = Rect {
        x: x + 250.0,
        y: y + 10.0,
        w: 50.0,
        h: 40.0,
    };
    let text = stage.places(|_, color| color != page);
    let count = text.iter().filter(|at| holds(words, **at, 0.0)).count();
    assert!(count > 100, "{count} pixels of text");

    let Rect { x, y, w, h } = stage.find("Shadow").bounds;
    let dark = |stage: &Stage, by: f32| page[0].abs_diff(stage.at(x + w / 2.0, y + h + by)[0]);
    let [near, far, end] = [1.0, 12.0, 29.0].map(|by| dark(&stage, by));
    assert!(near > far && far > end && end == 0, "{near} {far} {end}");
    stage.act([Input::DarkMode(true)]);
    let page = stage.at(1.0, 1.0);
    assert!(
        stage.at(x + w / 2.0, y + h + 1.0)[0] < page[0],
        "a shadow in the dark theme"
    );
}

#[test]
fn text_stays_readable_on_every_background() {
    let Some(renderer) = renderer() else { return };
    let gray = |value: f32| Color::Fixed(Rgba([value, value, value, 1.0]));
    let backgrounds = [
        Color::Theme(Token::Accent),
        Color::Theme(Token::Danger),
        gray(0.05),
        gray(0.95),
        gray(0.45),
        Color::Fixed(Rgba::default()),
    ];
    for (dark, contrast) in THEMES {
        let mut page = Page::default();
        let buttons: Vec<u32> = backgrounds
            .iter()
            .enumerate()
            .map(|(index, background)| {
                let mut style = Style::default();
                style.look.background = Some(*background);
                page.button(&format!("Button {index}"), style)
            })
            .collect();
        let frame = page.finish(spaced(10.0, 10.0), &buttons);
        let mut stage = Stage::new(&renderer, [200.0, 320.0], frame);
        stage.act([Input::DarkMode(dark), Input::HighContrast(contrast)]);
        for index in 0..backgrounds.len() {
            let name = format!("Button {index}");
            for state in [None, Some(Input::PointerDown)] {
                stage.act([stage.hover(&name)].into_iter().chain(state));
                let (text, fill) = stage.find(&name).colors.unwrap();
                let ratio = ratio(text, fill);
                let theme = (dark, contrast);
                assert!(
                    ratio >= 4.5,
                    "{name} {theme:?}: {ratio} {text:?} on {fill:?}"
                );
            }
            stage.act([Input::PointerUp, Input::PointerLeave]);
        }
    }
}

/// The contrast ratio of WCAG 2.
fn ratio(a: Rgba, b: Rgba) -> f32 {
    let light = |color: Rgba| {
        let [r, g, b, _] = color.0.map(|v| match v <= 0.04045 {
            true => v / 12.92,
            false => ((v + 0.055) / 1.055).powf(2.4),
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    (light(a) / light(b)).max(light(b) / light(a))
}

#[test]
fn a_focus_ring_stays_visible_at_an_edge_and_goes_below_a_cover() {
    let Some(renderer) = renderer() else { return };
    // The ring color has little contrast with the fill of this button, and there is no room
    // around the button.
    let mut page = Page::default();
    let wide = sized(100.0, 60.0, filled(Token::Accent));
    let button = page.button("Edge", wide);
    let frame = page.finish(spaced(0.0, 0.0), &[button]);
    let mut stage = Stage::new(&renderer, [200.0, 100.0], frame);
    let fill = stage.at(0.5, 30.0);
    let page_color = stage.at(180.0, 80.0);
    stage.act([key(Key::Tab, false)]);
    let ring = stage.at(0.5, 30.0);
    assert!(ring != fill && ring != page_color, "a ring inside the box");
    assert_eq!(stage.at(2.5, 30.0), page_color, "a gap beside the ring");
    assert_eq!(stage.at(5.0, 30.0), fill);

    let mut page = Page::default();
    let below = page.button("Below", sized(100.0, 60.0, filled(Token::Surface)));
    let cover = sized(60.0, 100.0, filled(Token::Raised));
    let cover = page.add(Kind::Column, Role::Group, "Cover", cover, &[]);
    let start = Style {
        align: Some(Align::Start),
        justify: Some(Align::Start),
        ..Style::default()
    };
    let stack = page.group(Kind::Stack, start, &[below, cover]);
    let frame = page.finish(spaced(20.0, 0.0), &[stack]);
    let mut stage = Stage::new(&renderer, [200.0, 140.0], frame);
    let before = stage.pixels.clone();
    stage.act([key(Key::Tab, false)]);
    let changes = stage.changes(&before);
    let cover = stage.find("Cover").bounds;
    assert!(!changes.is_empty(), "the ring shows beside the cover");
    assert!(
        !changes.iter().any(|at| holds(cover, *at, 0.0)),
        "the cover hides the ring"
    );
}

#[test]
fn a_look_fades_in_and_a_transparent_widget_is_not_drawn() {
    let Some(renderer) = renderer() else { return };
    let look = |background: Color, opacity| Look {
        background: Some(background),
        opacity: Some(opacity),
        ..Look::default()
    };
    let black = Color::Fixed(Rgba([0.0, 0.0, 0.0, 1.0]));
    let style = Style {
        animate_ms: Some(100),
        look: look(BLUE, 1.0),
        hover: look(black, 1.0),
        focus: look(BLUE, 0.0),
        ..sized(100.0, 60.0, Style::default())
    };
    let mut page = Page::default();
    let button = page.button("Fades", style);
    let frame = page.finish(spaced(20.0, 0.0), &[button]);
    let mut stage = Stage::new(&renderer, [140.0, 100.0], frame);
    let page_color = stage.at(1.0, 1.0);
    let corner = |stage: &Stage| stage.at(30.0, 30.0);
    stage.tree.input(Input::ReduceMotion(false));
    stage.act([stage.hover("Fades")]);
    assert_eq!(corner(&stage), [0, 0, 255, 255], "the start");
    stage.draw(30);
    let [_, _, blue, _] = corner(&stage);
    assert!((1..255).contains(&blue), "between the two: {blue}");
    stage.draw(200);
    assert_eq!(corner(&stage), [0, 0, 0, 255], "the end");
    let id = stage.find("Fades").id;
    stage.act([
        Input::ReduceMotion(true),
        Input::PointerLeave,
        Input::Focus(id),
    ]);
    assert_eq!(corner(&stage), page_color, "opacity 0");
}
