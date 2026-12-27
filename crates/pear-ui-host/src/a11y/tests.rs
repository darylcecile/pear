use super::*;
use crate::model::{EditText, Flags, Range, Role, Scrolled, TextRun};
use crate::scene::{Rect, Rgba};
use accesskit::{Action, ActionData, ActionRequest, NodeId, Toggled, TreeId};
use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler, TreeState};

fn item(id: Id, depth: u32, role: Role, name: &str) -> Accessible {
    Accessible {
        id,
        depth,
        role,
        flags: Flags::default(),
        level: 0,
        focused: false,
        name: name.into(),
        description: String::new(),
        value: String::new(),
        range: Range::default(),
        row: None,
        scroll: None,
        bounds: Rect {
            x: 10.0,
            y: 10.0 * id as f32,
            w: 100.0,
            h: 30.0,
        },
        colors: None,
        text_size: 14.0,
        weight: 400,
        edit: None,
    }
}

fn button(id: Id, depth: u32, name: &str) -> Accessible {
    let mut b = item(id, depth, Role::Button, name);
    b.flags.focus = true;
    b.flags.click = true;
    b
}

fn slider(id: Id) -> Accessible {
    let mut s = item(id, 0, Role::Slider, "Volume");
    s.flags.focus = true;
    s.flags.drag = true;
    s.range = Range {
        value: 98.0,
        minimum: 0.0,
        maximum: 100.0,
        step: 5.0,
    };
    s
}

/// A lazy list showing rows 10 and 11 of 50.
fn lazy(id: Id, rows: &[Id]) -> Vec<Accessible> {
    let mut list = item(id, 0, Role::List, "Mail");
    list.range = Range {
        value: 50.0,
        minimum: 10.0,
        maximum: 12.0,
        step: 30.0,
    };
    let mut out = vec![list];
    for (place, &row) in rows.iter().enumerate() {
        out.push(Accessible {
            row: Some(place),
            ..item(row, 1, Role::None, "")
        });
        out.push(item(row + 100, 2, Role::Text, "Message"));
    }
    out
}

struct Changes(Vec<String>);

impl TreeChangeHandler for Changes {
    fn node_added(&mut self, node: &NodeRef) {
        self.0.push(format!("+{}", node.locate().0.0));
    }
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, new: Option<&NodeRef>) {
        self.0
            .push(format!("focus {:?}", new.map(|n| n.locate().0.0)));
    }
    fn node_removed(&mut self, node: &NodeRef) {
        self.0.push(format!("-{}", node.locate().0.0));
    }
}

fn node(state: &TreeState, id: Id) -> NodeRef<'_> {
    state
        .node_by_tree_local_id(NodeId(id), TreeId::ROOT)
        .unwrap()
}

fn children(state: &TreeState, id: Id) -> Vec<u64> {
    node(state, id).children().map(|n| n.locate().0.0).collect()
}

/// accesskit_consumer panics on an invalid update, so every frame here is checked.
#[test]
fn consecutive_frames_are_valid_trees() {
    let mut first = vec![item(1, 0, Role::Heading, "Inbox")];
    first[0].level = 2;
    first.extend(lazy(2, &[3, 4]));
    first.push(button(5, 0, ""));
    first.push(item(6, 1, Role::Text, "Send"));
    first[6].focused = true;
    let mut tree = Tree::new(update(&first, "Mail", 2.0).unwrap(), true);
    let state = tree.state();
    assert_eq!(children(state, 0), [1, 2, 5]);
    assert_eq!(node(state, 1).level(), Some(1));
    assert_eq!(node(state, 2).size_of_set(), Some(50));
    assert_eq!(node(state, 4).data().position_in_set(), Some(11));
    assert_eq!(node(state, 104).value().as_deref(), Some("Message"));
    assert_eq!(node(state, 5).label().as_deref(), Some("Send"));
    assert!(
        state
            .node_by_tree_local_id(NodeId(6), TreeId::ROOT)
            .is_none()
    );
    assert_eq!(state.focus().unwrap().locate().0, NodeId(5));
    let b = node(state, 5).bounding_box().unwrap();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (20.0, 100.0, 220.0, 160.0));

    // Remove row 3, add row 7, reorder, move the button into a group, move focus.
    let mut second = lazy(2, &[7, 4]);
    second.push(item(8, 0, Role::Group, "Actions"));
    second.push(button(5, 1, "Send"));
    second.push(item(1, 0, Role::Heading, "Inbox"));
    second.push(slider(9));
    second.last_mut().unwrap().focused = true;
    let mut changes = Changes(Vec::new());
    tree.update_and_process_changes(update(&second, "Mail", 2.0).unwrap(), &mut changes);
    let state = tree.state();
    assert_eq!(children(state, 0), [2, 8, 1, 9]);
    assert_eq!(children(state, 2), [7, 4]);
    assert_eq!(node(state, 5).parent().unwrap().locate().0, NodeId(8));
    assert_eq!(node(state, 7).data().position_in_set(), Some(10));
    assert!(changes.0.contains(&"-3".into()) && changes.0.contains(&"+7".into()));
    assert!(changes.0.contains(&"focus Some(9)".into()));

    tree.update_and_process_changes(update(&[], "Mail", 2.0).unwrap(), &mut changes);
    assert_eq!(children(tree.state(), 0), Vec::<u64>::new());
    assert_eq!(tree.state().focus().unwrap().locate().0, NodeId(0));
}

#[test]
fn hidden_and_private_content_stays_hidden() {
    let mut password = item(1, 0, Role::TextInput, "Password");
    password.flags.password = true;
    password.value = "hunter2".into();
    let mut icon = item(2, 0, Role::Image, "Star");
    icon.flags.decorative = true;
    let mut check = item(4, 0, Role::Checkbox, "Remember me");
    check.flags.checked = true;
    check.flags.disabled = true;
    let items = [
        password,
        icon,
        item(3, 1, Role::Text, "inside decoration"),
        check,
    ];
    let tree = Tree::new(update(&items, "", 1.0).unwrap(), true);
    let state = tree.state();
    assert_eq!(node(state, 1).value().as_deref(), Some("•••••••"));
    assert_eq!(children(state, 0), [1, 4]);
    assert_eq!(node(state, 4).toggled(), Some(Toggled::True));
    assert!(node(state, 4).is_disabled());
    assert!(!node(state, 4).data().supports_action(Action::Click));
    assert_eq!(
        text(&items),
        "text_input \"Password\" value=\"•••••••\"\ncheckbox \"Remember me\" checked disabled\n"
    );
}

#[test]
fn requests_become_tree_input() {
    let mut off = button(3, 0, "Off");
    off.flags.disabled = true;
    let mut region = item(4, 0, Role::Group, "Terms");
    region.scroll = Some(Scrolled {
        offset: [0.0, 0.0],
        max: [0.0, 500.0],
    });
    region.bounds.h = 200.0;
    let items = [slider(1), item(2, 0, Role::TextInput, "Name"), off, region];
    let ask = |action, node, data| {
        let request = ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: NodeId(node),
            data,
        };
        super::request(&request, &items)
    };
    assert_eq!(
        ask(Action::Increment, 1, None),
        Some(Input::SetValue(1, 100.0))
    );
    assert_eq!(
        ask(Action::Decrement, 1, None),
        Some(Input::SetValue(1, 93.0))
    );
    assert_eq!(
        ask(Action::SetValue, 2, Some(ActionData::Value("Ada".into()))),
        Some(Input::SetText(2, "Ada".into()))
    );
    assert_eq!(ask(Action::ScrollIntoView, 3, None), Some(Input::Reveal(3)));
    let by = [0.0, 160.0];
    assert_eq!(
        ask(Action::ScrollDown, 4, None),
        Some(Input::Scroll { id: 4, by })
    );
    assert_eq!(ask(Action::ScrollUp, 4, None), None);
    assert_eq!(ask(Action::Click, 3, None), None);
    assert_eq!(ask(Action::Click, 0, None), None);
}

fn run(line: u32, start: usize, end: usize, lengths: &[u8], words: &[u8]) -> TextRun {
    TextRun {
        line,
        start,
        end,
        rtl: false,
        bounds: Rect {
            x: 12.0,
            y: 20.0 + 16.0 * line as f32,
            w: 8.0 * lengths.len() as f32,
            h: 16.0,
        },
        lengths: lengths.to_vec(),
        positions: (0..lengths.len()).map(|k| 8.0 * k as f32).collect(),
        widths: vec![8.0; lengths.len()],
        words: words.to_vec(),
    }
}

/// Screen readers read an input by character, word and line, and move its caret.
#[test]
fn input_text_and_selection_round_trip() {
    let mut input = item(2, 0, Role::TextInput, "Note");
    input.flags.multiline = true;
    input.focused = true;
    input.value = "Hé yo\nok".into();
    input.edit = Some(EditText {
        anchor: 1,
        focus: 8,
        runs: vec![
            run(0, 0, 7, &[1, 2, 1, 1, 1, 1], &[0, 3]),
            run(1, 7, 9, &[1, 1], &[0]),
        ],
    });
    let mut tree = Tree::new(update(&[input.clone()], "Notes", 1.0).unwrap(), true);
    let state = tree.state();
    let field = node(state, 2);
    assert!(field.supports_text_ranges());
    assert_eq!(field.document_range().text(), "Hé yo\nok");
    let selection = field.text_selection().unwrap();
    assert_eq!(selection.text(), "é yo\no");

    let request = ActionRequest {
        action: Action::SetTextSelection,
        target_tree: TreeId::ROOT,
        target_node: NodeId(2),
        data: Some(ActionData::SetTextSelection(selection.to_text_selection())),
    };
    let select = Input::Select {
        id: 2,
        anchor: 1,
        focus: 8,
    };
    assert_eq!(super::request(&request, &[input.clone()]), Some(select));

    // A password exposes bullets only, so a real character drops its runs.
    input.flags.password = true;
    tree.update_and_process_changes(
        update(&[input], "Notes", 1.0).unwrap(),
        &mut Changes(Vec::new()),
    );
    assert!(!node(tree.state(), 2).supports_text_ranges());
}

fn gray(v: f32, a: f32) -> Rgba {
    Rgba([v, v, v, a])
}

#[test]
fn contrast_follows_wcag() {
    let white = gray(1.0, 1.0);
    assert!((audit::contrast_ratio(gray(0.0, 1.0), white) - 21.0).abs() < 1e-9);
    // #767676 is the lightest gray that passes 4.5:1 on white; #777777 fails.
    assert!(audit::contrast_ratio(gray(118.0 / 255.0, 1.0), white) >= 4.5);
    assert!(audit::contrast_ratio(gray(119.0 / 255.0, 1.0), white) < 4.5);
    // Black text at 40% alpha on white is #999999, about 2.85:1.
    assert!((audit::contrast_ratio(gray(0.0, 0.4), white) - 2.85).abs() < 0.01);

    let text = |id, size: f32, weight| {
        let mut t = item(id, 0, Role::Text, "Hello");
        t.colors = Some((gray(119.0 / 255.0, 1.0), white));
        t.text_size = size;
        t.weight = weight;
        t
    };
    let mut disabled = button(5, 0, "Off");
    disabled.flags.disabled = true;
    let mut decorative = item(6, 0, Role::Group, "");
    decorative.flags.decorative = true;
    let mut items = vec![
        text(1, 16.0, 700),
        text(2, 24.0, 400),
        text(3, 56.0 / 3.0, 700),
        text(4, 18.0, 400),
        disabled,
        text(7, 16.0, 400),
        decorative,
        text(8, 16.0, 400),
    ];
    // Text in the disabled button and in the decorative group is exempt.
    items[5].depth = 1;
    items[7].depth = 1;
    let low: Vec<Id> = audit(&items)
        .iter()
        .filter(|i| i.code == "low-contrast")
        .map(|i| i.id)
        .collect();
    assert_eq!(low, [1, 4]);
}

#[test]
fn audit_reports_each_problem_once() {
    let mut first = item(1, 0, Role::Heading, "Settings");
    first.level = 1;
    let mut skipped = item(2, 0, Role::Heading, "");
    skipped.level = 3;
    let mut tiny = button(5, 0, "Close");
    tiny.bounds = Rect {
        x: 0.0,
        y: 0.0,
        w: 16.0,
        h: 16.0,
    };
    let mut near = button(6, 0, "Help");
    near.bounds = Rect {
        x: 18.0,
        y: 0.0,
        w: 40.0,
        h: 40.0,
    };
    let mut hidden = item(7, 0, Role::Group, "");
    hidden.flags.decorative = true;
    let focusable = button(8, 1, "Ghost");
    let mut small_off = tiny.clone();
    small_off.id = 9;
    small_off.flags.disabled = true;
    let mut region = item(11, 0, Role::Group, "");
    region.flags.focus = true;
    let mut search = item(12, 0, Role::TextInput, "");
    search.colors = Some((gray(0.4, 1.0), gray(0.45, 1.0)));
    let items = [
        first,
        skipped,
        button(3, 0, "Delete"),
        button(4, 0, "Delete"),
        tiny,
        near,
        hidden,
        focusable,
        small_off,
        button(10, 0, ""),
        region,
        search,
    ];
    let found: Vec<(&str, Id)> = audit(&items).iter().map(|i| (i.code, i.id)).collect();
    assert_eq!(
        found,
        [
            ("missing-name", 10),
            ("missing-name", 11),
            ("missing-name", 12),
            ("low-contrast", 12),
            ("small-target", 5),
            ("duplicate-name", 3),
            ("empty-heading", 2),
            ("heading-skip", 2),
            ("focusable-hidden", 8),
        ]
    );
}
