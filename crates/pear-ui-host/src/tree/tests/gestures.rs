use super::*;
use crate::model::{Color, Look};

#[test]
fn repeated_clicks_select_a_word_then_a_paragraph_and_expire() {
    let field = input(2, "Big red apple\nSmall green pear").flags(|f| f.multiline = true);
    let mut tree = open(column(vec![field]));
    // Click inside the 'e' of "red" using the positions a screen reader receives.
    let run = &node(&tree, 2).edit.unwrap().runs[0];
    let x = run.bounds.x + run.positions[5] + run.widths[5] * 0.25;
    let y = run.bounds.y + run.bounds.h / 2.0;
    tree.input(Input::PointerMove { x, y });
    for (ms, expected) in [
        (10, None),
        (100, Some("red")),
        (200, Some("Big red apple")),
        (800, None),
    ] {
        assert!(tree.input(Input::PointerDown).is_empty());
        assert!(tree.input(Input::PointerUp).is_empty());
        tree.tick(Duration::from_millis(ms));
        key(&mut tree, Key::Copy);
        assert_eq!(tree.take_copied().as_deref(), expected, "click at {ms} ms");
    }
}

#[test]
fn dragging_past_a_field_scrolls_to_the_selection_end() {
    let value = "0123456789 ".repeat(12);
    let mut tree = open(column(vec![input(2, &value).style(Style {
        width: Some(112.0),
        ..Style::default()
    })]));
    let field = rect(&tree, 2);
    let y = field.y + field.h / 2.0;
    tree.input(Input::PointerMove {
        x: field.x + 2.0,
        y,
    });
    tree.input(Input::PointerDown);
    tree.input(Input::PointerMove {
        x: field.x + 2000.0,
        y,
    });
    tree.input(Input::PointerUp);
    key(&mut tree, Key::Copy);
    assert_eq!(tree.take_copied(), Some(value.clone()));
    assert_eq!(selection(&tree, 2), (0, value.len()));
    let caret = tree.caret().unwrap();
    let first = node(&tree, 2).edit.unwrap().runs[0].bounds;
    assert!(first.x < field.x && caret.x > field.x && caret.x + caret.w <= field.x + field.w);
}

#[test]
fn a_canvas_receives_local_drag_coordinates_and_no_click_outside() {
    let canvas = part(3, Kind::Canvas, Role::Image, "", CLICK)
        .flags(|f| f.drag = true)
        .style(Style {
            width: Some(80.0),
            height: Some(50.0),
            ..Style::default()
        });
    let mut tree = open(column(vec![button(2, "Clear"), canvas]));
    let area = rect(&tree, 3);
    let pointer = |x, y, pressed| Event {
        node: 3,
        kind: EventKind::Pointer { x, y, pressed },
    };
    let at = |x, y| Input::PointerMove {
        x: area.x + x,
        y: area.y + y,
    };
    assert!(tree.input(Input::PointerDown).is_empty());
    assert!(tree.input(Input::PointerUp).is_empty());
    tree.input(at(10.0, 15.0));
    assert_eq!(tree.input(Input::PointerDown), [pointer(10.0, 15.0, true)]);
    assert_eq!(tree.input(at(100.0, -3.0)), [pointer(100.0, -3.0, true)]);
    assert_eq!(tree.input(Input::PointerUp), [pointer(100.0, -3.0, false)]);
    tree.input(at(10.0, 15.0));
    tree.input(Input::PointerDown);
    assert_eq!(
        tree.input(Input::PointerUp),
        [
            pointer(10.0, 15.0, false),
            Event {
                node: 3,
                kind: EventKind::Click
            },
        ]
    );
    tree.input(Input::PointerDown);
    key(&mut tree, Key::Escape);
    assert!(tree.input(Input::PointerUp).is_empty());
    tree.input(Input::PointerDown);
    tree.input(Input::PointerLeave);
    assert!(tree.input(Input::PointerUp).is_empty());
    tree.input(at(10.0, 15.0));
    tree.input(Input::PointerDown);
    tree.commit(frame(column(vec![button(2, "Clear")])));
    assert!(tree.input(at(12.0, 10.0)).is_empty());
    assert!(tree.input(Input::PointerUp).is_empty());
}

#[test]
fn disabling_the_control_cancels_a_drag() {
    let page = |disabled| column(vec![slider(2, 0.5).flags(|f| f.disabled = disabled)]);
    let mut tree = open(page(false));
    point(&mut tree, 2);
    tree.input(Input::PointerDown);
    tree.commit(frame(page(true)));
    assert!(
        tree.input(Input::PointerMove { x: 999.0, y: 10.0 })
            .is_empty()
    );
    assert!(tree.input(Input::PointerUp).is_empty());
    assert_eq!(node(&tree, 2).range.value, 0.5);
    assert!(tree.input(Input::SetValue(2, 0.0)).is_empty());
}

#[test]
fn hover_and_press_change_only_the_control_under_the_pointer() {
    let color = |token| Look {
        color: Some(Color::Theme(token)),
        ..Look::default()
    };
    let style = Style {
        hover: color(Token::Accent),
        press: color(Token::Danger),
        ..Style::default()
    };
    let mut first = button(2, "Save").style(style.clone());
    first.spec.description = "Save this draft".into();
    let off = button(3, "Delete")
        .style(style)
        .flags(|f| f.disabled = true);
    let mut tree = open(column(vec![first, off]));
    tree.input(Input::ReduceMotion(true));
    let ink = |tree: &Tree, id| node(tree, id).colors.unwrap().0;
    let (rest, disabled) = (ink(&tree, 2), ink(&tree, 3));
    point(&mut tree, 2);
    tree.tick(Duration::ZERO);
    assert_eq!(ink(&tree, 2), tree.theme.token(Token::Accent));
    assert_eq!(node(&tree, 2).description, "Save this draft");
    tree.input(Input::PointerDown);
    tree.tick(Duration::ZERO);
    assert_eq!(ink(&tree, 2), tree.theme.token(Token::Danger));
    point(&mut tree, 3);
    tree.tick(Duration::ZERO);
    assert_eq!((ink(&tree, 2), ink(&tree, 3)), (rest, disabled));
    assert!(tree.input(Input::PointerUp).is_empty());
    point(&mut tree, 2);
    tree.tick(Duration::ZERO);
    tree.input(Input::PointerLeave);
    tree.tick(Duration::ZERO);
    assert_eq!(ink(&tree, 2), rest);
}

#[test]
fn clicking_the_horizontal_track_pages_then_drags_the_thumb() {
    let chart = part(3, Kind::Canvas, Role::Image, "", Flags::default()).style(Style {
        width: Some(1200.0),
        height: Some(120.0),
        ..Style::default()
    });
    let mut tree = open(column(vec![group(2, Kind::Scroll, vec![chart])]));
    let view = rect(&tree, 2);
    let y = view.y + view.h - 5.0;
    let offset = |tree: &Tree| node(tree, 2).scroll.unwrap().offset[0];
    let max = node(&tree, 2).scroll.unwrap().max[0];
    tree.input(Input::Wheel { dx: -50.0, dy: 0.0 });
    assert_eq!(offset(&tree), 0.0);
    tree.input(Input::PointerMove {
        x: view.x + view.w / 2.0,
        y,
    });
    tree.tick(Duration::ZERO);
    tree.input(Input::PointerDown);
    assert!((offset(&tree) - max / 2.0).abs() < 0.01);
    tree.input(Input::PointerMove {
        x: view.x + view.w,
        y,
    });
    tree.tick(Duration::ZERO);
    assert_eq!(offset(&tree), max);
    tree.input(Input::PointerUp);
    key(&mut tree, Key::Left);
    assert_eq!(offset(&tree), max - 40.0);
}

#[test]
fn a_small_target_accepts_near_misses_but_not_clicks_on_its_neighbor() {
    let small = part(3, Kind::Canvas, Role::Button, "", CLICK).style(Style {
        width: Some(12.0),
        height: Some(12.0),
        ..Style::default()
    });
    let mut tree = open(group(1, Kind::Row, vec![button(2, "Back"), small]));
    let rect = rect(&tree, 3);
    let click = |tree: &mut Tree, x| {
        tree.input(Input::PointerMove {
            x,
            y: rect.y + rect.h / 2.0,
        });
        tree.input(Input::PointerDown);
        tree.input(Input::PointerUp)
    };
    assert_eq!(
        click(&mut tree, rect.x + rect.w + 2.0),
        [Event {
            node: 3,
            kind: EventKind::Click
        }]
    );
    assert_eq!(
        click(&mut tree, rect.x - 2.0),
        [Event {
            node: 2,
            kind: EventKind::Click
        }]
    );
    assert!(click(&mut tree, rect.x + rect.w + 24.0).is_empty());
}

#[test]
fn enabling_reduced_motion_finishes_an_active_hover_transition() {
    let color = |token| Look {
        color: Some(Color::Theme(token)),
        ..Look::default()
    };
    let mut tree = open(column(vec![button(2, "Edit").style(Style {
        look: color(Token::Text),
        hover: color(Token::Accent),
        animate_ms: Some(100),
        ..Style::default()
    })]));
    let ink = |scene: crate::scene::Scene| {
        scene
            .items
            .into_iter()
            .find_map(|item| match item.shape {
                Shape::Glyphs(run) => Some(run.color),
                _ => None,
            })
            .unwrap()
    };
    point(&mut tree, 2);
    let start = tree.tick(Duration::ZERO);
    assert!(start.wake.is_some());
    let start = ink(start.scene.unwrap());
    let halfway = ink(tree.tick(Duration::from_millis(50)).scene.unwrap());
    tree.input(Input::ReduceMotion(true));
    let end = tree.tick(Duration::from_millis(51));
    assert!(end.wake.is_none());
    let end = ink(end.scene.unwrap());
    assert_ne!(start, halfway);
    assert_ne!(halfway, end);
    assert_eq!(end, tree.theme.token(Token::Accent));
}

#[test]
fn a_drawing_inside_a_button_picks_the_button_but_a_plain_drawing_does_not() {
    let drawing = |id| {
        let mut icon = part(id, Kind::Canvas, Role::Image, "", Flags::default()).style(Style {
            width: Some(32.0),
            height: Some(32.0),
            ..Style::default()
        });
        icon.spec.paint = [crate::model::Paint::Circle {
            center: [16.0; 2],
            radius: 10.0,
            color: Color::Theme(Token::Text),
            stroke: 0.0,
        }]
        .into();
        icon
    };
    let parent = Part {
        inside: vec![drawing(3)],
        ..part(2, Kind::Row, Role::Button, "", CLICK)
    };
    let mut tree = open(column(vec![parent, drawing(4)]));
    assert_eq!(
        press(&mut tree, 3),
        [Event {
            node: 2,
            kind: EventKind::Click
        }]
    );
    assert!(press(&mut tree, 4).is_empty());
    assert_eq!(tree.focused(), Some(2));
}

#[test]
fn wheeling_at_the_end_of_an_inner_list_scrolls_the_parent() {
    let rows = |start| (start..start + 40).map(|id| text(id, "Row")).collect();
    let inner = group(3, Kind::Scroll, rows(10)).style(Style {
        height: Some(100.0),
        ..Style::default()
    });
    let mut contents = vec![inner];
    contents.extend(rows(100));
    let mut tree = open(column(vec![group(2, Kind::Scroll, contents)]));
    point(&mut tree, 3);
    tree.input(Input::Wheel {
        dx: 0.0,
        dy: -9999.0,
    });
    let scroll = |tree: &Tree, id| node(tree, id).scroll.unwrap();
    let end = scroll(&tree, 3).max[1];
    assert!(end > 0.0);
    assert_eq!(scroll(&tree, 3).offset[1], end);
    assert_eq!(scroll(&tree, 2).offset[1], 0.0);
    tree.input(Input::Wheel { dx: 0.0, dy: -20.0 });
    assert_eq!(scroll(&tree, 3).offset[1], end);
    assert_eq!(scroll(&tree, 2).offset[1], 20.0);
    tree.input(Input::Wheel {
        dx: 0.0,
        dy: -9999.0,
    });
    tree.input(Input::Wheel {
        dx: 0.0,
        dy: -9999.0,
    });
    assert_eq!(scroll(&tree, 2).offset, scroll(&tree, 2).max);
}
