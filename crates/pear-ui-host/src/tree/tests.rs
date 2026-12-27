use super::Tree;
use super::theme::contrast;
use crate::model::{
    Accessible, Event, EventKind, Flags, Frame, Id, Input, Key, Kind, NodeSpec, Range, Role, Style,
    Token,
};
use crate::scene::{Rect, Rgba, Shape};
use std::sync::Arc;
use std::time::Duration;

mod gestures;
mod keyboard;
mod presentation;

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

/// A node that can hold others. `frame` flattens it, children first.
#[derive(Clone)]
struct Part {
    spec: NodeSpec,
    inside: Vec<Part>,
}

fn part(id: Id, kind: Kind, role: Role, text: &str, flags: Flags) -> Part {
    let spec = NodeSpec {
        id,
        kind,
        role,
        flags,
        level: 0,
        text: text.into(),
        label: "".into(),
        description: "".into(),
        hint: "".into(),
        style: Arc::default(),
        range: Range::default(),
        paint: Arc::new([]),
        children: Vec::new(),
    };
    Part {
        spec,
        inside: Vec::new(),
    }
}

fn text(id: Id, value: &str) -> Part {
    part(id, Kind::Text, Role::Text, value, Flags::default())
}

fn button(id: Id, value: &str) -> Part {
    part(id, Kind::Text, Role::Button, value, CLICK)
}

fn input(id: Id, value: &str) -> Part {
    part(id, Kind::Input, Role::TextInput, value, FOCUS)
}

fn group(id: Id, kind: Kind, inside: Vec<Part>) -> Part {
    Part {
        inside,
        ..part(id, kind, Role::None, "", Flags::default())
    }
}

fn slider(id: Id, value: f64) -> Part {
    let flags = Flags {
        drag: true,
        ..FOCUS
    };
    let mut part = part(id, Kind::Canvas, Role::Slider, "", flags);
    part.spec.range = Range {
        value,
        minimum: 0.0,
        maximum: 1.0,
        step: 0.1,
    };
    part
}

impl Part {
    fn style(mut self, style: Style) -> Self {
        self.spec.style = style.into();
        self
    }

    fn flags(mut self, change: impl FnOnce(&mut Flags)) -> Self {
        change(&mut self.spec.flags);
        self
    }

    fn add(mut self, nodes: &mut Vec<NodeSpec>) -> u32 {
        let children = self.inside.into_iter().map(|part| part.add(nodes));
        self.spec.children = children.collect();
        nodes.push(self.spec);
        nodes.len() as u32 - 1
    }
}

fn frame(root: Part) -> Frame {
    let mut nodes = Vec::new();
    let roots = vec![root.add(&mut nodes)];
    Frame { nodes, roots }
}

fn open(root: Part) -> Tree {
    let mut tree = Tree::new(400.0, 300.0, 2.0);
    tree.commit(frame(root));
    tree.tick(Duration::ZERO);
    tree
}

fn column(inside: Vec<Part>) -> Part {
    group(1, Kind::Column, inside)
}

fn key(tree: &mut Tree, key: Key) -> Vec<Event> {
    modified(tree, key, false, false)
}

fn modified(tree: &mut Tree, key: Key, shift: bool, command: bool) -> Vec<Event> {
    tree.input(Input::Key {
        key,
        shift,
        command,
    })
}

fn selection(tree: &Tree, id: Id) -> (usize, usize) {
    let edit = node(tree, id).edit.unwrap();
    (edit.anchor, edit.focus)
}

fn node(tree: &Tree, id: Id) -> Accessible {
    let items = tree.accessible();
    items.into_iter().find(|item| item.id == id).unwrap()
}

fn rect(tree: &Tree, id: Id) -> Rect {
    tree.nodes[tree.find(id).unwrap()].rect
}

fn point(tree: &mut Tree, id: Id) {
    let rect = rect(tree, id);
    let (x, y) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    tree.input(Input::PointerMove { x, y });
}

fn press(tree: &mut Tree, id: Id) -> Vec<Event> {
    point(tree, id);
    let mut events = tree.input(Input::PointerDown);
    events.extend(tree.input(Input::PointerUp));
    events
}

fn last_text(events: Vec<Event>) -> String {
    match events.into_iter().last().map(|event| event.kind) {
        Some(EventKind::Text(text)) => text,
        other => panic!("no text event, but {other:?}"),
    }
}

fn values(events: &[Event]) -> Vec<f64> {
    let values = events.iter().filter_map(|event| match event.kind {
        EventKind::Value(value) => Some(value),
        _ => None,
    });
    values.collect()
}

#[test]
fn work_stays_with_the_text_that_changed() {
    let page = |changed: &str| {
        let texts = (0..200).map(|index| match index {
            7 => text(100 + index, changed),
            _ => text(100 + index, &format!("Text {index}")),
        });
        column(texts.collect())
    };
    let mut tree = open(page("a"));
    let (computed, shaped) = (tree.computed, tree.fonts.shaped);
    tree.commit(frame(page("a")));
    let tick = tree.tick(Duration::ZERO);
    assert!(tick.scene.is_none() && tick.wake.is_none());
    assert_eq!((tree.computed, tree.fonts.shaped), (computed, shaped));
    tree.commit(frame(page("b")));
    assert!(tree.tick(Duration::ZERO).scene.is_some());
    assert_eq!(tree.fonts.shaped, shaped + 1);
}

#[test]
fn edits_characters_and_words() {
    let mut tree = open(column(vec![input(2, "pear")]));
    tree.input(Input::Focus(2));
    let typed = tree.input(Input::Text(" e\u{301}te\u{301}".into()));
    assert_eq!(last_text(typed), "pear e\u{301}te\u{301}");
    assert_eq!(last_text(key(&mut tree, Key::Backspace)), "pear e\u{301}te");
    key(&mut tree, Key::WordLeft);
    assert_eq!(last_text(key(&mut tree, Key::Delete)), "pear te");
    assert_eq!(last_text(key(&mut tree, Key::WordBackspace)), "te");
    key(&mut tree, Key::SelectAll);
    key(&mut tree, Key::Copy);
    assert_eq!(tree.take_copied().as_deref(), Some("te"));
    assert_eq!(last_text(key(&mut tree, Key::Cut)), "");
    assert_eq!(tree.take_copied().as_deref(), Some("te"));
    // A frame with other text wins, and the caret stays at its end.
    tree.commit(frame(column(vec![input(2, "plum")])));
    assert_eq!(last_text(tree.input(Input::Text("s".into()))), "plums");
    let submitted = key(&mut tree, Key::Enter);
    assert_eq!(submitted[0].kind, EventKind::Submit);
}

#[test]
fn a_composition_changes_the_value_only_when_it_ends() {
    let mut tree = open(column(vec![input(2, "a")]));
    tree.input(Input::Focus(2));
    assert!(tree.input(Input::Compose(Some("に".into()))).is_empty());
    assert_eq!(node(&tree, 2).value, "aに");
    // The input method uses this key.
    assert!(key(&mut tree, Key::Backspace).is_empty());
    tree.input(Input::Compose(None));
    assert_eq!(last_text(tree.input(Input::Text("日".into()))), "a日");
}

#[test]
fn a_password_never_leaves_the_input() {
    let secret = input(2, "ab").flags(|flags| flags.password = true);
    let mut tree = open(column(vec![secret]));
    tree.input(Input::Focus(2));
    key(&mut tree, Key::SelectAll);
    key(&mut tree, Key::Copy);
    assert!(key(&mut tree, Key::Cut).is_empty());
    assert_eq!(tree.take_copied(), None);
    let item = node(&tree, 2);
    assert_eq!(item.value, "••");
    assert_eq!(item.edit.unwrap().runs[0].lengths, [3, 3]);
}

#[test]
fn clicks_need_a_press_and_a_release_on_an_enabled_control() {
    let off = button(3, "Off").flags(|flags| flags.disabled = true);
    let mut tree = open(column(vec![button(2, "On"), off]));
    let click = [Event {
        node: 2,
        kind: EventKind::Click,
    }];
    assert_eq!(press(&mut tree, 2), click);
    assert_eq!(press(&mut tree, 3), []);
    point(&mut tree, 2);
    tree.input(Input::PointerDown);
    point(&mut tree, 3);
    assert_eq!(tree.input(Input::PointerUp), []);
    tree.input(Input::Focus(2));
    assert_eq!(key(&mut tree, Key::Space), click);
}

#[test]
fn focus_moves_in_reading_order_and_survives_a_removal() {
    let off = button(3, "Off").flags(|flags| flags.disabled = true);
    let all = [button(2, "A"), off, input(4, ""), button(5, "B")];
    let mut tree = open(column(all.to_vec()));
    for expected in [2, 4, 5, 2] {
        key(&mut tree, Key::Tab);
        assert_eq!(tree.focused(), Some(expected));
    }
    tree.input(Input::Focus(4));
    let [first, off, _, last] = all;
    tree.commit(frame(column(vec![first, off, last])));
    assert_eq!(tree.focused(), None);
    key(&mut tree, Key::Tab);
    assert_eq!(tree.focused(), Some(5));
}

#[test]
fn scrolls_by_wheel_key_bar_and_reveal() {
    let rows = (10..60).map(|id| text(id, "Row")).collect();
    let mut tree = open(column(vec![group(2, Kind::Scroll, rows)]));
    let top = rect(&tree, 10).y;
    let moved = |tree: &mut Tree| {
        tree.tick(Duration::ZERO);
        top - rect(tree, 10).y
    };
    point(&mut tree, 2);
    tree.input(Input::Wheel { dx: 0.0, dy: -30.0 });
    assert_eq!(moved(&mut tree), 30.0);
    key(&mut tree, Key::Home);
    assert_eq!(moved(&mut tree), 0.0);
    // The list has no control inside, so Tab stops at it and keys scroll it.
    key(&mut tree, Key::Tab);
    assert_eq!(tree.focused(), Some(2));
    key(&mut tree, Key::Down);
    assert_eq!(moved(&mut tree), 40.0);
    tree.input(Input::Reveal(59));
    moved(&mut tree);
    let (last, view) = (rect(&tree, 59), rect(&tree, 2));
    assert!(last.y >= view.y && last.y + last.h <= view.y + view.h);
    key(&mut tree, Key::Home);
    moved(&mut tree);
    let x = view.x + view.w - 5.0;
    tree.input(Input::PointerMove { x, y: view.y + 8.0 });
    tree.input(Input::PointerDown);
    tree.input(Input::PointerMove { x, y: 9999.0 });
    tree.input(Input::PointerUp);
    moved(&mut tree);
    assert_eq!(rect(&tree, 59), last_place(last, &tree));

    // A wide chart moves sideways. The other arrow keys still move the box around it, and a
    // slider in the chart keeps its keys.
    let wide = |id| {
        let size = Style {
            width: Some(900.0),
            height: Some(20.0),
            ..Style::default()
        };
        part(id, Kind::Canvas, Role::Image, "", Flags::default()).style(size)
    };
    let chart = group(3, Kind::Scroll, vec![wide(4)]);
    let mixed = group(5, Kind::Scroll, vec![wide(6), slider(7, 0.2)]);
    let mut inside = vec![chart, mixed];
    inside.extend((10..60).map(|id| text(id, "Row")));
    let mut tree = open(column(vec![group(2, Kind::Scroll, inside)]));
    let offset = |tree: &Tree, id| node(tree, id).scroll.unwrap().offset;
    key(&mut tree, Key::Tab);
    assert_eq!(tree.focused(), Some(3));
    key(&mut tree, Key::Right);
    assert_eq!(offset(&tree, 3), [40.0, 0.0]);
    let start = rect(&tree, 3).y;
    key(&mut tree, Key::Down);
    tree.tick(Duration::ZERO);
    assert_eq!(start - rect(&tree, 3).y, 40.0);
    assert_eq!(offset(&tree, 3), [40.0, 0.0]);
    key(&mut tree, Key::Tab);
    assert_eq!(tree.focused(), Some(7));
    assert_eq!(values(&key(&mut tree, Key::Right)), [0.3]);
}

#[test]
fn a_scroll_region_with_focus_is_in_the_accessibility_tree() {
    let region = |end| {
        let rows = (10..end).map(|id| text(id, "Row")).collect();
        open(column(vec![group(2, Kind::Scroll, rows)]))
    };
    let short = region(12).accessible();
    assert!(short.iter().all(|item| item.id != 2));
    let mut tree = region(60);
    key(&mut tree, Key::Tab);
    let before = node(&tree, 2);
    assert!(before.role == Role::Group && before.focused && before.flags.focus);
    let by = [0.0, 60.0];
    tree.input(Input::Scroll { id: 2, by });
    assert_eq!(node(&tree, 2).scroll.unwrap().offset, by);
}

#[test]
fn the_focus_ring_stays_in_the_window() {
    let fill = button(2, "Fill").style(Style {
        width: Some(400.0),
        height: Some(300.0),
        ..Style::default()
    });
    let mut tree = open(column(vec![fill]));
    key(&mut tree, Key::Tab);
    let scene = tree.tick(Duration::ZERO).scene.unwrap();
    let focus = tree.theme.token(Token::Focus);
    let ring = scene.items.iter().find_map(|item| match item.shape {
        Shape::Quad {
            rect, border_color, ..
        } if border_color == focus => Some(rect),
        _ => None,
    });
    let window = Rect {
        x: 0.0,
        y: 0.0,
        w: 800.0,
        h: 600.0,
    };
    assert_eq!(ring, Some(window));
}

#[test]
fn the_focus_ring_is_above_the_next_row_and_below_the_next_layer() {
    let rows = group(3, Kind::Column, vec![button(4, "One"), button(5, "Two")]);
    let layers = vec![rows, button(6, "Top")];
    let mut tree = open(column(vec![group(2, Kind::Stack, layers)]));
    key(&mut tree, Key::Tab);
    let scene = tree.tick(Duration::ZERO).scene.unwrap();
    let focus = tree.theme.token(Token::Focus);
    let rings = scene.items.iter().filter_map(|item| match item.shape {
        Shape::Quad { border_color, .. } => Some(border_color == focus),
        _ => None,
    });
    assert_eq!(rings.collect::<Vec<_>>(), [false, false, true, false]);
}

/// The end of the list, which can be a little below a revealed row.
fn last_place(revealed: Rect, tree: &Tree) -> Rect {
    let scroll = tree.nodes[tree.find(2).unwrap()].scroll.as_ref().unwrap();
    assert_eq!(scroll.offset, scroll.max);
    Rect {
        y: rect(tree, 59).y,
        ..revealed
    }
}

fn lazy(count: f64, first: u64, end: u64) -> Part {
    let rows = (first..end).map(|row| text(100 + row, &format!("Row {row}")));
    let mut list = group(2, Kind::Lazy, rows.collect());
    list.spec.role = Role::List;
    list.spec.range = Range {
        value: count,
        minimum: first as f64,
        maximum: end as f64,
        step: 20.0,
    };
    column(vec![list])
}

#[test]
fn a_lazy_list_asks_for_the_rows_that_it_shows() {
    let mut tree = Tree::new(400.0, 300.0, 2.0);
    let (first, end) = tree.visible_rows(2, 100_000, 20.0);
    assert!(first == 0 && (15..60).contains(&end));
    tree.commit(frame(lazy(1e5, first, end)));
    assert!(!tree.tick(Duration::ZERO).rebuild);
    point(&mut tree, 2);
    tree.input(Input::Wheel { dx: 0.0, dy: -1e6 });
    assert!(tree.tick(Duration::ZERO).rebuild);
    let (first, end) = tree.visible_rows(2, 100_000, 20.0);
    assert!(first < 50_000 && end > 50_015 && end - first < 60);
    tree.commit(frame(lazy(1e5, first, end)));
    let tick = tree.tick(Duration::ZERO);
    assert!(tick.scene.is_some() && !tick.rebuild);
    assert_eq!(rect(&tree, 100 + 50_000).y, rect(&tree, 2).y);
    // The list got shorter than its scroll offset.
    let (first, end) = tree.visible_rows(2, 30, 20.0);
    assert_eq!(end, 30);
    tree.commit(frame(lazy(30.0, first, end)));
    assert!(!tree.tick(Duration::ZERO).rebuild);
}

#[test]
fn a_slider_stays_in_its_range() {
    let mut tree = open(column(vec![slider(2, 0.2)]));
    tree.input(Input::Focus(2));
    assert_eq!(values(&key(&mut tree, Key::Right)), [0.3]);
    assert_eq!(values(&key(&mut tree, Key::End)), [1.0]);
    assert_eq!(values(&key(&mut tree, Key::Right)), []);
    assert_eq!(values(&tree.input(Input::SetValue(2, f64::NAN))), []);
    let far = tree.input(Input::SetValue(2, f64::NEG_INFINITY));
    assert_eq!(values(&far), [0.0]);
    assert_eq!(values(&press(&mut tree, 2)), [0.5]);
    tree.input(Input::PointerDown);
    let out = tree.input(Input::PointerMove { x: 9999.0, y: 0.0 });
    assert_eq!(values(&out), [1.0]);
}

#[test]
fn a_padded_slider_follows_the_pointer() {
    let part = slider(2, 0.2).style(Style {
        padding_x: Some(28.0),
        width: Some(300.0),
        ..Style::default()
    });
    let mut tree = open(column(vec![part]));
    let at = rect(&tree, 2);
    let mut click = |x| {
        let y = at.y + at.h / 2.0;
        tree.input(Input::PointerMove { x, y });
        let events = tree.input(Input::PointerDown);
        tree.input(Input::PointerUp);
        values(&events)
    };
    // The knob is 16 wide, so its middle goes from 36 to 264.
    assert_eq!(click(at.x + 36.0), [0.0]);
    assert_eq!(click(at.x + 36.0 + 0.3 * 228.0), [0.3]);
    assert_eq!(click(at.x + 264.0), [1.0]);
}

#[test]
fn an_animated_box_moves_unless_motion_is_reduced() {
    let page = |width| {
        let style = Style {
            width: Some(width),
            animate_ms: Some(100),
            ..Style::default()
        };
        let row = vec![group(3, Kind::Column, vec![]).style(style)];
        column(vec![group(2, Kind::Row, row)])
    };
    let mut tree = open(page(100.0));
    tree.commit(frame(page(200.0)));
    tree.tick(Duration::ZERO);
    let tick = tree.tick(Duration::from_millis(50));
    let width = rect(&tree, 3).w;
    assert!(width > 100.0 && width < 200.0 && tick.wake.is_some());
    let tick = tree.tick(Duration::from_millis(100));
    assert!(tick.scene.is_some() && rect(&tree, 3).w == 200.0);
    assert!(tree.tick(Duration::from_millis(108)).wake.is_none());
    tree.input(Input::ReduceMotion(true));
    tree.commit(frame(page(100.0)));
    assert!(tree.tick(Duration::from_millis(116)).wake.is_none());
    assert_eq!(rect(&tree, 3).w, 100.0);
}

#[test]
fn a_blinking_caret_stops_to_let_the_window_sleep() {
    let mut tree = open(column(vec![input(2, "")]));
    tree.input(Input::Focus(2));
    let (mut now, mut ticks) = (Duration::ZERO, 0);
    while let Some(wake) = tree.tick(now).wake {
        now += wake;
        ticks += 1;
        assert!(ticks < 100);
    }
    assert!(ticks > 10 && tree.focus.caret);
    tree.input(Input::Active(false));
    assert!(tree.tick(now).wake.is_none());
}

#[test]
fn describes_names_values_and_colors() {
    let mut hint = input(3, "x");
    hint.spec.label = "Name".into();
    hint.spec.hint = "Your name".into();
    let dim = text(6, "Dim").style(Style {
        look: crate::model::Look {
            opacity: Some(0.5),
            ..Default::default()
        },
        ..Style::default()
    });
    let hidden = text(7, "Hidden").flags(|flags| flags.decorative = true);
    let inside = Part {
        inside: vec![text(5, "Inside")],
        ..part(4, Kind::Row, Role::Button, "", CLICK)
    };
    let tree = open(column(vec![hint, inside, dim, hidden]));
    let ids: Vec<Id> = tree.accessible().iter().map(|item| item.id).collect();
    assert_eq!(ids, [3, 4, 6]);
    let field = node(&tree, 3);
    let seen = (field.name, field.description, field.value);
    assert_eq!(seen, ("Name".into(), "Your name".into(), "x".into()));
    assert_eq!(node(&tree, 4).name, "Inside");
    let (Rgba(color), Rgba(behind)) = node(&tree, 6).colors.unwrap();
    assert_eq!((color[3], behind[3]), (0.5, 1.0));

    // Every row counts, also a button and a line that a screen reader ignores.
    let line = text(8, "").flags(|flags| flags.decorative = true);
    let group = group(9, Kind::Column, vec![text(10, "Tuesday"), text(11, "Free")]);
    let mut root = lazy(3.0, 0, 3);
    root.inside[0].inside = vec![button(7, "Monday"), line, group];
    let text = crate::a11y::text(&open(root).accessible());
    assert!(text.contains("button \"Monday\" pos=1"), "{text}");
    assert!(text.contains("list_item pos=3"), "{text}");
}

#[test]
fn a_hint_is_readable_on_the_background_of_its_field() {
    let mut field = input(2, "").style(Style {
        look: crate::model::Look {
            background: Some(crate::model::Color::Theme(Token::Muted)),
            ..Default::default()
        },
        ..Style::default()
    });
    field.spec.hint = "Search".into();
    let mut tree = Tree::new(400.0, 300.0, 2.0);
    tree.commit(frame(column(vec![field])));
    let scene = tree.tick(Duration::ZERO).scene.unwrap();
    let painted = scene.items.iter().find_map(|item| match &item.shape {
        Shape::Glyphs(run) => Some(run.color),
        _ => None,
    });
    let (color, behind) = node(&tree, 2).colors.unwrap();
    assert_eq!(painted, Some(color));
    assert!(contrast(color, behind) >= 4.5);
}

#[test]
fn a_button_can_have_a_name_that_it_does_not_show() {
    let mut named = button(3, "Remove");
    named.spec.label = "Remove Pick pears".into();
    let row = group(4, Kind::Row, vec![button(2, "Remove"), named]);
    let tree = open(column(vec![row]));
    assert_eq!(node(&tree, 2).name, "Remove");
    assert_eq!(node(&tree, 3).name, "Remove Pick pears");
    assert_eq!(rect(&tree, 3).w, rect(&tree, 2).w);
}

#[test]
fn tells_where_each_character_is() {
    let value = "ab אב cd\nlast";
    let area = input(2, value).flags(|flags| flags.multiline = true);
    let mut tree = open(column(vec![area]));
    tree.input(Input::Focus(2));
    let edit = node(&tree, 2).edit.unwrap();
    let covered: Vec<&str> = edit.runs.iter().map(|r| &value[r.start..r.end]).collect();
    assert_eq!(covered.concat(), value);
    assert!(edit.runs.iter().any(|run| run.rtl));
    let last = edit.runs.last().unwrap();
    assert_eq!(
        (last.line, &last.lengths[..], &last.words[..]),
        (1, &[1; 4][..], &[0][..])
    );
    for run in &edit.runs {
        let mut at = run.start;
        for (index, length) in run.lengths.iter().enumerate() {
            tree.input(Input::Select {
                id: 2,
                anchor: at,
                focus: at,
            });
            let left = match run.rtl {
                true => run.bounds.x + run.bounds.w - run.positions[index],
                false => run.bounds.x + run.positions[index],
            };
            let caret = tree.caret().unwrap();
            assert!(
                (caret.x - left).abs() < 2.0,
                "{at}: {caret:?} is not at {left}"
            );
            assert!((caret.y - run.bounds.y).abs() < 4.0);
            at += usize::from(*length);
        }
    }
}

#[test]
fn takes_a_selection_from_assistive_technology() {
    let mut tree = open(column(vec![input(2, "één"), button(3, "B")]));
    tree.input(Input::Focus(3));
    // Not on a character boundary, and after the end.
    let events = tree.input(Input::Select {
        id: 2,
        anchor: 99,
        focus: 1,
    });
    assert!(events.is_empty());
    let edit = node(&tree, 2).edit.unwrap();
    assert_eq!((edit.anchor, edit.focus), ("één".len(), 0));
    assert_eq!(tree.focused(), Some(3));
    let empty = open(column(vec![input(2, "")]));
    let edit = node(&empty, 2).edit.unwrap();
    assert_eq!((edit.runs.len(), edit.runs[0].end), (1, 0));
    assert!(edit.runs[0].lengths.is_empty() && edit.runs[0].bounds.h > 0.0);
}

#[test]
fn the_deepest_tree_fits_a_small_stack() {
    let work = || {
        let nest = |inner, id| group(id, Kind::Column, vec![inner]);
        let deep = (2..129).fold(text(1, "Deep"), nest);
        let scene = {
            let mut tree = Tree::new(400.0, 300.0, 2.0);
            tree.commit(frame(deep));
            tree.tick(Duration::ZERO).scene.unwrap()
        };
        assert!(matches!(scene.items[0].shape, Shape::Glyphs(_)));
    };
    // A usual thread has 2 MiB, and the program needs a part of it. The coverage build has the
    // largest frames and uses about 1.2 MiB.
    let thread = std::thread::Builder::new().stack_size(1536 * 1024);
    thread.spawn(work).unwrap().join().unwrap();
}

/// The system font of macOS has one design for text and one for display.
#[test]
#[cfg(target_os = "macos")]
fn small_text_uses_the_text_design_at_every_scale() {
    let coords = |size: f32, scale: f32| {
        let style = Style {
            text_size: Some(size),
            ..Style::default()
        };
        let mut tree = Tree::new(400.0, 300.0, scale);
        tree.commit(frame(text(1, "Text").style(style)));
        let scene = tree.tick(Duration::ZERO).scene.expect("a first scene");
        let run = scene.items.iter().find_map(|item| match &item.shape {
            Shape::Glyphs(run) => Some(run.coords.clone()),
            _ => None,
        });
        run.expect("glyphs")
    };
    assert_eq!(coords(14.0, 1.0), coords(14.0, 2.0));
    assert_ne!(coords(14.0, 2.0), coords(28.0, 1.0));
}

/// Prints the median and the 95th percentile of each kind of frame:
/// `cargo test --release -p pear-ui-host --lib measures -- --ignored --nocapture`
#[test]
#[ignore = "a measurement, for a release build"]
fn measures_frames() {
    frame_workloads(300, |name, step| {
        let mut times: Vec<f64> = (0..300)
            .map(|index| {
                let start = std::time::Instant::now();
                step(index);
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!("{name}: {:.3} ms, p95 {:.3} ms", times[150], times[285]);
    });
}

#[test]
fn frame_workloads_redraw_changed_forms_and_request_the_next_page() {
    frame_workloads(2, |_, step| {
        step(0);
        step(1);
    });
}

fn frame_workloads(samples: u64, mut run: impl FnMut(&str, &mut dyn FnMut(u64))) {
    let page = |changed: u64| {
        let rows = (0..250u64).map(|row| {
            let id = 10 + row * 4;
            let label = match row {
                125 => format!("Row {changed}"),
                _ => format!("Row {row}"),
            };
            let inside = vec![
                text(id + 1, &label),
                input(id + 2, "x"),
                button(id + 3, "Go"),
            ];
            group(id, Kind::Row, inside)
        });
        column(vec![group(2, Kind::Scroll, rows.collect())])
    };
    let mut frames: Vec<Frame> = (1000..1000 + samples)
        .rev()
        .map(|n| frame(page(n)))
        .collect();
    let mut same: Vec<Frame> = (0..samples).map(|_| frame(page(1000))).collect();
    let mut tree = open(page(0));
    let mut change = |_| {
        tree.commit(frames.pop().unwrap());
        assert!(tree.tick(Duration::ZERO).scene.is_some());
    };
    run("one changed text", &mut change);
    tree.commit(frame(page(1000)));
    tree.tick(Duration::ZERO);
    let mut unchanged = |_| {
        tree.commit(same.pop().unwrap());
        assert!(tree.tick(Duration::ZERO).scene.is_none());
    };
    run("unchanged commit", &mut unchanged);
    run("idle tick", &mut |_| {
        assert!(tree.tick(Duration::ZERO).scene.is_none())
    });
    let mut hover = |index| {
        let y = 20.0 + (index % 8) as f32 * 32.0;
        tree.input(Input::PointerMove { x: 380.0, y });
        tree.tick(Duration::ZERO);
    };
    run("pointer move", &mut hover);
    let mut wheel = |index| {
        let dy = if index % 200 < 100 { -40.0 } else { 40.0 };
        tree.input(Input::Wheel { dx: 0.0, dy });
        assert!(tree.tick(Duration::ZERO).scene.is_some());
    };
    run("wheel", &mut wheel);
    let mut tree = open(lazy(1e5, 0, 40));
    point(&mut tree, 2);
    let mut far = |_| {
        tree.input(Input::Wheel {
            dx: 0.0,
            dy: -3000.0,
        });
        assert!(tree.tick(Duration::ZERO).rebuild);
        let (first, end) = tree.visible_rows(2, 100_000, 20.0);
        tree.commit(frame(lazy(1e5, first, end)));
        assert!(tree.tick(Duration::ZERO).scene.is_some());
    };
    run("a new page of a list of 100,000 rows", &mut far);
}
