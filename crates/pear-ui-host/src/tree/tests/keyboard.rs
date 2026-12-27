use super::*;
use Key as K;

fn select(tree: &mut Tree, anchor: usize, focus: usize) {
    tree.input(Input::Select {
        id: 2,
        anchor,
        focus,
    });
}

#[test]
fn moving_and_extending_in_a_multiline_editor() {
    let area = input(2, "one two\none two\none two")
        .flags(|f| f.multiline = true)
        .style(Style {
            height: Some(100.0),
            ..Style::default()
        });
    let mut tree = open(column(vec![area]));
    tree.input(Input::Focus(2));
    // Use the same text on each line so vertical movement preserves the column.
    let start = 10; // Between the 'n' and 'e' of the middle line.
    for (key, command, end) in [
        (K::Left, false, 9),
        (K::Right, false, 11),
        (K::WordLeft, false, 8),
        (K::WordRight, false, 11),
        (K::Home, false, 8),
        (K::End, false, 15),
        (K::Up, false, 2),
        (K::Down, false, 18),
        (K::Home, true, 0),
        (K::End, true, 23),
        (K::Up, true, 0),
        (K::Down, true, 23),
        (K::Left, true, 8),
        (
            K::Right,
            true,
            if cfg!(target_os = "macos") { 15 } else { 11 },
        ),
    ] {
        for shift in [false, true] {
            select(&mut tree, start, start);
            assert!(modified(&mut tree, key, shift, command).is_empty());
            let anchor = if shift { start } else { end };
            assert_eq!(
                selection(&tree, 2),
                (anchor, end),
                "{key:?}, shift={shift}, command={command}"
            );
        }
    }
    for (key, start, end) in [(K::PageUp, 23, 0), (K::PageDown, 0, 23)] {
        select(&mut tree, start, start);
        modified(&mut tree, key, true, false);
        assert_eq!(selection(&tree, 2), (start, end), "{key:?}");
    }
}

#[test]
fn word_line_and_grapheme_deletions_edit_the_value_once() {
    let value = "one two\nred apple";
    let field = input(2, value).flags(|f| f.multiline = true);
    let mut tree = open(column(vec![field]));
    tree.input(Input::Focus(2));
    for (key, command, at, expected) in [
        (K::WordDelete, false, 8, "one two\napple"),
        (K::Delete, true, 8, "one two\napple"),
        (K::WordBackspace, false, 17, "one two\nred "),
        (
            K::Backspace,
            true,
            17,
            if cfg!(target_os = "macos") {
                "one two\n"
            } else {
                "one two\nred "
            },
        ),
        (K::Backspace, false, 8, "one twored apple"),
    ] {
        tree.input(Input::SetText(2, value.into()));
        select(&mut tree, at, at);
        assert_eq!(
            modified(&mut tree, key, false, command),
            [Event {
                node: 2,
                kind: EventKind::Text(expected.into()),
            }]
        );
        assert_eq!(node(&tree, 2).value, expected);
    }
    let value = "שָׁלוֹם 👩‍🍳";
    tree.input(Input::SetText(2, value.into()));
    assert_eq!(last_text(key(&mut tree, K::Backspace)), "שָׁלוֹם ");
    tree.input(Input::SetText(2, "אבג".into()));
    select(&mut tree, 0, 0);
    modified(&mut tree, K::Left, true, false);
    key(&mut tree, K::Copy);
    assert_eq!(tree.take_copied().as_deref(), Some("א"));
    assert_eq!(last_text(key(&mut tree, K::Delete)), "בג");
    assert!(key(&mut tree, K::Backspace).is_empty());
    select(&mut tree, 4, 4);
    assert!(key(&mut tree, K::Delete).is_empty());
}

#[test]
fn paste_line_breaks_submit_and_cancel_composition() {
    let field = input(3, "").flags(|f| f.multiline = true);
    let mut tree = open(column(vec![input(2, "old"), field]));
    tree.input(Input::Focus(2));
    key(&mut tree, K::SelectAll);
    let pasted = "a\r\nb\rc\t!\0";
    assert_eq!(last_text(tree.input(Input::Text(pasted.into()))), "a b c !");
    key(&mut tree, K::Up);
    modified(&mut tree, K::Down, true, false);
    assert_eq!(selection(&tree, 2), (0, 7));
    tree.input(Input::Compose(Some("preview".into())));
    assert_eq!(node(&tree, 2).value, "preview");
    tree.input(Input::Focus(3));
    assert_eq!(node(&tree, 2).value, "a b c !");
    assert_eq!(
        last_text(tree.input(Input::Text(pasted.into()))),
        "a\nb\nc\t!"
    );
    assert_eq!(last_text(key(&mut tree, K::Enter)), "a\nb\nc\t!\n");
    assert_eq!(last_text(key(&mut tree, K::Space)), "a\nb\nc\t!\n ");
    assert_eq!(
        modified(&mut tree, K::Enter, false, true),
        [Event {
            node: 3,
            kind: EventKind::Submit
        }]
    );
    assert!(tree.input(Input::Text("\0".into())).is_empty());
    assert!(
        tree.input(Input::SetText(3, "a\nb\nc\t!\n ".into()))
            .is_empty()
    );
    tree.input(Input::Compose(Some("x".into())));
    tree.input(Input::Active(false));
    tree.input(Input::Active(false));
    assert_eq!(node(&tree, 3).value, "a\nb\nc\t!\n ");
    assert_eq!(tree.ime_target(), None);
    tree.input(Input::Active(true));
    assert_eq!(tree.ime_target(), Some(3));
}

#[test]
fn a_program_correction_replaces_an_ime_preview_at_a_character_boundary() {
    let mut tree = open(column(vec![input(2, "cat")]));
    tree.input(Input::Focus(2));
    select(&mut tree, 1, 2);
    tree.input(Input::Compose(Some("ö".into())));
    assert_eq!(node(&tree, 2).value, "cöt");
    assert!(tree.tick(Duration::ZERO).scene.is_some());
    tree.commit(frame(column(vec![input(2, "🙂!")])));
    tree.tick(Duration::ZERO);
    assert!(!tree.composing());
    assert_eq!(selection(&tree, 2), (0, 0));
    assert_eq!(last_text(tree.input(Input::Text("a".into()))), "a🙂!");
}

#[test]
fn tab_wraps_skips_disabled_controls_and_resumes_from_a_removed_field() {
    let off = button(3, "Off").flags(|f| f.disabled = true);
    let mut tree = open(column(vec![
        button(2, "A"),
        off.clone(),
        input(4, "Name"),
        button(5, "B"),
    ]));
    for expected in [5, 4, 2, 5] {
        modified(&mut tree, K::Tab, true, false);
        assert_eq!(tree.focused(), Some(expected));
    }
    modified(&mut tree, K::Tab, false, true);
    assert_eq!(tree.focused(), Some(5));
    modified(&mut tree, K::Tab, true, false);
    assert_eq!(selection(&tree, 4), (0, 4));
    tree.commit(frame(column(vec![
        button(2, "A"),
        off.clone(),
        button(5, "B"),
    ])));
    assert_eq!(tree.focused(), None);
    modified(&mut tree, K::Tab, true, false);
    assert_eq!(tree.focused(), Some(2));
    tree.commit(frame(column(vec![button(2, "A"), off.clone()])));
    for shift in [false, true] {
        modified(&mut tree, K::Tab, shift, false);
        assert_eq!(tree.focused(), Some(2));
    }
    tree.commit(frame(column(vec![off])));
    assert!(tree.caret().is_none());
    for input in [
        Input::Focus(4),
        Input::Focus(3),
        Input::Click(4),
        Input::Click(3),
        Input::SetText(4, "late".into()),
        Input::SetValue(4, 0.5),
        Input::Text("late".into()),
        Input::Scroll {
            id: 4,
            by: [0.0, 20.0],
        },
        Input::Select {
            id: 4,
            anchor: 0,
            focus: 1,
        },
    ] {
        assert!(tree.input(input).is_empty());
    }
    key(&mut tree, K::Tab);
    assert_eq!(tree.focused(), None);
    assert_eq!(node(&tree, 3).name, "Off");
}

#[test]
fn slider_shortcuts_and_checkable_controls_report_actions_to_pear() {
    let mut range = slider(2, 50.0);
    range.spec.range.maximum = 100.0;
    range.spec.range.step = 1.0;
    let toggle = |id, role, checked| {
        let mut toggle = part(id, Kind::Text, role, "", CLICK).flags(|f| f.checked = checked);
        toggle.spec.label = "Notify me".into();
        toggle
    };
    let page = |checked| {
        column(vec![
            range.clone(),
            toggle(3, Role::Checkbox, checked),
            toggle(4, Role::Switch, checked),
        ])
    };
    let mut tree = open(page(false));
    point(&mut tree, 2);
    tree.input(Input::PointerDown);
    tree.input(Input::PointerUp);
    for (which, expected) in [
        (K::Up, 51.0),
        (K::Down, 50.0),
        (K::PageDown, 40.0),
        (K::PageUp, 50.0),
        (K::Home, 0.0),
        (K::End, 100.0),
    ] {
        assert_eq!(
            key(&mut tree, which),
            [Event {
                node: 2,
                kind: EventKind::Value(expected)
            }]
        );
        assert_eq!(node(&tree, 2).range.value, expected);
    }
    assert!(key(&mut tree, K::Enter).is_empty());
    for id in [3, 4] {
        key(&mut tree, K::Tab);
        let click = [Event {
            node: id,
            kind: EventKind::Click,
        }];
        assert_eq!(key(&mut tree, K::Space), click);
        assert_eq!(key(&mut tree, K::Enter), click);
    }
    tree.input(Input::ReduceMotion(true));
    tree.commit(frame(page(true)));
    let scene = tree.tick(Duration::from_secs(1)).scene.unwrap();
    assert_eq!(
        scene
            .items
            .iter()
            .filter(|item| matches!(item.shape, Shape::Line { .. }))
            .count(),
        2
    );
    assert!(node(&tree, 3).flags.checked && node(&tree, 4).flags.checked);
    assert_eq!(
        tree.input(Input::Click(3)),
        [Event {
            node: 3,
            kind: EventKind::Click
        }]
    );
    assert_eq!(tree.focused(), Some(3));
}

#[test]
fn scroll_shortcuts_use_the_focused_region_or_the_largest_region() {
    let rows = |start| (start..start + 65).map(|id| text(id, "Row")).collect();
    let region = |id, start, height| {
        group(id, Kind::Scroll, rows(start)).style(Style {
            height: Some(height),
            ..Style::default()
        })
    };
    let mut tree = open(column(vec![region(2, 10, 180.0), region(3, 100, 80.0)]));
    let scroll = |tree: &Tree, id| node(tree, id).scroll.unwrap();
    let page = f64::from(rect(&tree, 2).h) - 40.0;
    let max = scroll(&tree, 2).max[1];
    for (key, shift, command, expected) in [
        (K::End, false, false, max),
        (K::Up, false, true, 0.0),
        (K::Space, false, false, page),
        (K::Space, true, false, 0.0),
        (K::PageDown, false, false, page),
        (K::PageUp, false, false, 0.0),
        (K::Down, false, true, max),
        (K::Up, false, false, max - 40.0),
    ] {
        assert!(modified(&mut tree, key, shift, command).is_empty());
        assert_eq!(scroll(&tree, 2).offset[1], expected, "{key:?}");
        assert_eq!(scroll(&tree, 3).offset[1], 0.0);
    }
    point(&mut tree, 3);
    key(&mut tree, K::Down);
    assert_eq!(scroll(&tree, 3).offset[1], 40.0);
}

#[test]
fn a_single_line_field_pages_its_scroll_container_without_editing() {
    let mut rows = vec![input(3, "Search")];
    rows.extend((10..90).map(|id| text(id, "Result")));
    let mut results = group(2, Kind::Scroll, rows);
    results.spec.label = "Results".into();
    let mut tree = open(column(vec![results]));
    tree.input(Input::Focus(3));
    assert!(key(&mut tree, K::PageDown).is_empty());
    let page = f64::from(rect(&tree, 2).h) - 40.0;
    assert_eq!(node(&tree, 2).scroll.unwrap().offset[1], page);
    assert!(key(&mut tree, K::PageUp).is_empty());
    assert_eq!(node(&tree, 2).scroll.unwrap().offset[1], 0.0);
    assert_eq!(tree.focused(), Some(3));
    assert_eq!(node(&tree, 3).value, "Search");
}
