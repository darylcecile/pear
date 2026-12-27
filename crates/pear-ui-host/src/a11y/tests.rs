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

#[test]
fn each_role_and_state_reaches_assistive_technology_and_the_text_tool() {
    use accesskit::{Live, Role as Platform};
    let cases = [
        (Role::Group, Platform::Group, "group \"Name\"\n"),
        (Role::Text, Platform::Label, "text \"Name\"\n"),
        (
            Role::Heading,
            Platform::Heading,
            "heading \"Name\" level=1\n",
        ),
        (Role::Button, Platform::Button, "button \"Name\"\n"),
        (
            Role::Checkbox,
            Platform::CheckBox,
            "checkbox \"Name\" unchecked\n",
        ),
        (
            Role::Switch,
            Platform::Switch,
            "switch \"Name\" unchecked\n",
        ),
        (
            Role::TextInput,
            Platform::TextInput,
            "text_input \"Name\" value=\"\"\n",
        ),
        (
            Role::Slider,
            Platform::Slider,
            "slider \"Name\" now=0 min=0 max=10 step=1\n",
        ),
        (Role::List, Platform::List, "list \"Name\" size=0\n"),
        (Role::ListItem, Platform::ListItem, "list_item \"Name\"\n"),
        (Role::Image, Platform::Image, "image \"Name\"\n"),
        (Role::Link, Platform::Link, "link \"Name\"\n"),
        (
            Role::Progress,
            Platform::ProgressIndicator,
            "progress \"Name\" now=0 min=0 max=10 step=1\n",
        ),
        (Role::Status, Platform::Status, "status \"Name\"\n"),
        (Role::Alert, Platform::Alert, "alert \"Name\"\n"),
    ];
    for (role, platform, expected) in cases {
        let mut item = item(1, 0, role, "Name");
        item.range.maximum = 10.;
        item.range.step = 1.;
        let items = [item];
        let tree = Tree::new(update(&items, "Title", 1.).unwrap(), true);
        assert_eq!(node(tree.state(), 1).role(), platform);
        assert_eq!(text(&items), expected);
    }
    let mut switch = button(1, 0, "Wifi");
    switch.role = Role::Switch;
    switch.flags.checked = true;
    switch.focused = true;
    switch.description = "Wireless connection".into();
    let mut status = item(2, 0, Role::Status, "Saved");
    status.value = "Now".into();
    let alert = item(3, 0, Role::Alert, "Lost connection");
    let mut password = item(4, 0, Role::TextInput, "Password");
    password.flags.password = true;
    password.value = "é🔑".into();
    let items = [switch, status, alert, password];
    let tree = Tree::new(update(&items, "", f32::NAN).unwrap(), true);
    let state = tree.state();
    assert_eq!(node(state, 1).toggled(), Some(Toggled::True));
    assert_eq!(
        node(state, 1).description().as_deref(),
        Some("Wireless connection")
    );
    assert_eq!(state.focus().unwrap().locate().0, NodeId(1));
    assert_eq!(node(state, 2).data().live(), Some(Live::Polite));
    assert_eq!(node(state, 3).data().live(), Some(Live::Assertive));
    assert_eq!(node(state, 4).role(), Platform::PasswordInput);
    assert_eq!(node(state, 4).value().as_deref(), Some("••"));
    assert_eq!(
        text(&items),
        "switch \"Wifi\" checked description=\"Wireless connection\" focused\nstatus \"Saved\" value=\"Now\"\nalert \"Lost connection\"\ntext_input \"Password\" value=\"••\"\n"
    );
}

fn ask(items: &[Accessible], id: Id, action: Action, data: Option<ActionData>) -> Option<Input> {
    super::request(
        &ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: NodeId(id),
            data,
        },
        items,
    )
}

#[test]
fn advertised_actions_produce_input_and_reject_unavailable_requests() {
    let mut region = item(3, 0, Role::Group, "Document");
    region.bounds.w = 200.;
    region.bounds.h = 200.;
    region.scroll = Some(Scrolled {
        offset: [80., 80.],
        max: [500., 500.],
    });
    let mut input = item(4, 0, Role::TextInput, "Name");
    input.flags.focus = true;
    let mut inactive = button(5, 0, "Inactive");
    inactive.flags.disabled = true;
    let items = [button(1, 0, "Save"), slider(2), region, input, inactive];
    let tree = Tree::new(update(&items, "", 1.).unwrap(), true);
    let cases = [
        (1, Action::Click, None, Some(Input::Click(1))),
        (1, Action::Focus, None, Some(Input::Focus(1))),
        (4, Action::Focus, None, Some(Input::Focus(4))),
        (
            2,
            Action::SetValue,
            Some(ActionData::NumericValue(7.)),
            Some(Input::SetValue(2, 7.)),
        ),
        (
            2,
            Action::SetValue,
            Some(ActionData::Value(" 8.5 ".into())),
            Some(Input::SetValue(2, 8.5)),
        ),
        (
            4,
            Action::SetValue,
            Some(ActionData::Value("Ada".into())),
            Some(Input::SetText(4, "Ada".into())),
        ),
        (
            3,
            Action::ScrollLeft,
            None,
            Some(Input::Scroll {
                id: 3,
                by: [-160., 0.],
            }),
        ),
        (
            3,
            Action::ScrollRight,
            Some(ActionData::ScrollUnit(accesskit::ScrollUnit::Item)),
            Some(Input::Scroll {
                id: 3,
                by: [40., 0.],
            }),
        ),
        (
            3,
            Action::ScrollUp,
            None,
            Some(Input::Scroll {
                id: 3,
                by: [0., -160.],
            }),
        ),
        (
            3,
            Action::ScrollDown,
            None,
            Some(Input::Scroll {
                id: 3,
                by: [0., 160.],
            }),
        ),
    ];
    for (id, action, data, expected) in cases {
        assert!(node(tree.state(), id).data().supports_action(action));
        assert_eq!(ask(&items, id, action, data), expected);
    }
    let rejected = [
        (99, Action::Focus, None),
        (1, Action::Increment, None),
        (1, Action::SetValue, Some(ActionData::Value("x".into()))),
        (4, Action::SetValue, Some(ActionData::NumericValue(1.))),
        (2, Action::SetValue, None),
        (
            2,
            Action::SetValue,
            Some(ActionData::Value("not a number".into())),
        ),
        (
            2,
            Action::SetValue,
            Some(ActionData::NumericValue(f64::INFINITY)),
        ),
        (2, Action::SetValue, Some(ActionData::Value("NaN".into()))),
        (3, Action::Click, None),
        (3, Action::Focus, None),
        (5, Action::Click, None),
        (5, Action::Focus, None),
        (4, Action::SetTextSelection, None),
    ];
    for (id, action, data) in rejected {
        assert_eq!(ask(&items, id, action, data), None);
    }
    assert_eq!(
        super::request(
            &ActionRequest {
                action: Action::Focus,
                target_tree: TreeId(accesskit::Uuid::from_u128(1)),
                target_node: NodeId(1),
                data: None,
            },
            &items
        ),
        None
    );
    let tree = Tree::new(update(&items, "", 1.).unwrap(), true);
    assert_eq!(node(tree.state(), 3).data().scroll_x(), Some(80.));
    assert_eq!(node(tree.state(), 3).data().scroll_x_min(), Some(0.));
    assert_eq!(node(tree.state(), 3).data().scroll_y_max(), Some(500.));
}

#[test]
fn slider_steps_clamp_and_missing_or_invalid_ranges_do_not_leak_numbers() {
    let mut volume = slider(1);
    volume.range = Range {
        value: 5.,
        minimum: 0.,
        maximum: 10.,
        step: 0.,
    };
    for (step, action, expected) in [
        (0., Action::Increment, 5.1),
        (f64::NAN, Action::Decrement, 4.9),
        (100., Action::Increment, 10.),
        (100., Action::Decrement, 0.),
    ] {
        volume.range.step = step;
        assert_eq!(
            ask(&[volume.clone()], 1, action, None),
            Some(Input::SetValue(1, expected))
        );
    }
    for range in [
        Range {
            value: f64::NAN,
            minimum: 0.,
            maximum: 10.,
            step: 1.,
        },
        Range {
            value: 1.,
            minimum: 10.,
            maximum: 0.,
            step: 1.,
        },
    ] {
        volume.range = range;
        assert_eq!(ask(&[volume.clone()], 1, Action::Increment, None), None);
    }
    volume.range = Range {
        value: f64::NAN,
        minimum: f64::NEG_INFINITY,
        maximum: f64::INFINITY,
        step: f64::NAN,
    };
    volume.bounds.x = f32::NAN;
    let tree = Tree::new(update(&[volume], "", 0.).unwrap(), true);
    let data = node(tree.state(), 1);
    assert_eq!(data.data().numeric_value(), None);
    assert_eq!(data.data().min_numeric_value(), None);
    assert_eq!(data.data().max_numeric_value(), None);
    assert_eq!(data.data().numeric_value_step(), None);
    assert_eq!(data.bounding_box(), None);
    let mut progress = slider(2);
    progress.role = Role::Progress;
    let tree = Tree::new(update(&[progress], "", 1.).unwrap(), true);
    let data = node(tree.state(), 2);
    assert_eq!(data.data().numeric_value(), Some(98.));
    assert_eq!(data.data().min_numeric_value(), Some(0.));
    assert_eq!(data.data().max_numeric_value(), Some(100.));
    assert_eq!(data.data().numeric_value_step(), Some(5.));
    assert!(!data.data().supports_action(Action::Increment));
}

#[test]
fn graphemes_words_bidi_lines_and_selection_are_consumer_text_ranges() {
    use accesskit::{TextDirection, TextPosition, TextSelection};
    let mut input = item(2, 0, Role::TextInput, "Note");
    input.flags.multiline = true;
    input.value = "a\u{301} 👩‍💻\nאב z".into();
    let mut rtl = run(1, 16, 20, &[2, 2], &[0]);
    rtl.rtl = true;
    input.edit = Some(EditText {
        anchor: 0,
        focus: 22,
        runs: vec![
            run(0, 0, 4, &[3, 1], &[0]),
            run(0, 4, 16, &[11, 1], &[0]),
            rtl,
            run(1, 20, 22, &[1, 1], &[1]),
        ],
    });
    let tree = Tree::new(update(&[input.clone()], "", 1.).unwrap(), true);
    let field = node(tree.state(), 2);
    let ids = children(tree.state(), 2);
    assert_eq!(ids.len(), 4);
    let document = field.document_range();
    assert_eq!(document.text(), input.value);
    assert_eq!(field.text_selection().unwrap().text(), input.value);
    let first = document.start().forward_to_character_end();
    assert_eq!(first.to_raw().character_index, 1);
    let mut character = document;
    character.set_end(first);
    assert_eq!(character.text(), "a\u{301}");
    let second = first.forward_to_character_end().forward_to_character_end();
    character.set_start(first.forward_to_character_end());
    character.set_end(second);
    assert_eq!(character.text(), "👩‍💻");
    assert_eq!(second.to_global_utf16_index(), 8);
    let next_word = document.start().forward_to_word_start();
    assert_eq!(next_word.to_raw().node, NodeId(ids[1]));
    assert_eq!(next_word.to_raw().character_index, 0);
    let next_line = document.start().forward_to_line_start();
    assert_eq!(next_line.to_raw().node, NodeId(ids[2]));
    assert_eq!(next_line.text_direction(), Some(TextDirection::RightToLeft));
    assert_eq!(next_line.to_line_index(), 1);
    assert_eq!(
        node(tree.state(), ids[0]).data().next_on_line(),
        Some(NodeId(ids[1]))
    );
    assert_eq!(
        node(tree.state(), ids[1]).data().previous_on_line(),
        Some(NodeId(ids[0]))
    );
    assert_eq!(node(tree.state(), ids[2]).data().previous_on_line(), None);
    assert_eq!(
        node(tree.state(), ids[2]).data().character_lengths(),
        &[2, 2]
    );
    assert_eq!(
        node(tree.state(), ids[2])
            .data()
            .character_positions()
            .unwrap(),
        &[0., 8.]
    );
    assert_eq!(
        node(tree.state(), ids[2])
            .data()
            .character_widths()
            .unwrap(),
        &[8., 8.]
    );
    assert_eq!(node(tree.state(), ids[3]).data().word_starts(), &[1]);
    let selection = TextSelection {
        anchor: TextPosition {
            node: NodeId(ids[3]),
            character_index: 2,
        },
        focus: TextPosition {
            node: NodeId(ids[0]),
            character_index: 1,
        },
    };
    assert_eq!(
        ask(
            &[input.clone()],
            2,
            Action::SetTextSelection,
            Some(ActionData::SetTextSelection(selection))
        ),
        Some(Input::Select {
            id: 2,
            anchor: 22,
            focus: 3
        })
    );
    for bad in [
        TextPosition {
            node: NodeId(999),
            character_index: 0,
        },
        TextPosition {
            node: NodeId(ids[0]),
            character_index: 3,
        },
    ] {
        assert_eq!(
            ask(
                &[input.clone()],
                2,
                Action::SetTextSelection,
                Some(ActionData::SetTextSelection(TextSelection {
                    anchor: bad,
                    focus: selection.focus
                }))
            ),
            None
        );
    }
    input.edit.as_mut().unwrap().anchor = 16;
    input.edit.as_mut().unwrap().focus = 22;
    let tree = Tree::new(update(&[input], "", 1.).unwrap(), true);
    assert_eq!(children(tree.state(), 2), ids);
    assert_eq!(
        node(tree.state(), 2).text_selection().unwrap().text(),
        "אב z"
    );
}

#[test]
fn incomplete_text_geometry_and_invalid_runs_fall_back_to_the_value() {
    let mut input = item(2, 0, Role::TextInput, "Note");
    input.value = "é".into();
    input.edit = Some(EditText {
        anchor: 1,
        focus: 2,
        runs: vec![run(0, 0, 2, &[2], &[0])],
    });
    let mut incomplete = input.clone();
    let edit = incomplete.edit.as_mut().unwrap();
    edit.runs[0].positions.clear();
    edit.runs[0].words = vec![1, 0];
    edit.runs[0].bounds.x = f32::NAN;
    let tree = Tree::new(update(&[incomplete.clone()], "", 1.).unwrap(), true);
    let field = node(tree.state(), 2);
    assert_eq!(field.document_range().text(), "é");
    assert!(field.text_selection().is_none());
    let run_id = children(tree.state(), 2)[0];
    let data = node(tree.state(), run_id);
    assert!(data.data().character_positions().is_none());
    assert!(data.data().character_widths().is_none());
    assert!(data.data().word_starts().is_empty());
    assert_eq!(data.bounding_box(), None);
    let taken = item(run_id, 0, Role::Text, "Taken");
    let tree = Tree::new(update(&[input.clone(), taken], "", 1.).unwrap(), true);
    assert!(!node(tree.state(), 2).supports_text_ranges());
    assert_eq!(node(tree.state(), 2).value().as_deref(), Some("é"));
    for runs in [
        Vec::new(),
        vec![run(0, 0, 2, &[1], &[0])],
        vec![run(0, 1, 2, &[1], &[0])],
        vec![run(0, 0, 2, &[0, 2], &[0])],
        vec![run(0, 3, 2, &[2], &[0])],
    ] {
        input.edit.as_mut().unwrap().runs = runs;
        let tree = Tree::new(update(&[input.clone()], "", 1.).unwrap(), true);
        assert_eq!(node(tree.state(), 2).value().as_deref(), Some("é"));
        assert!(!node(tree.state(), 2).supports_text_ranges());
    }
    input.value.clear();
    input.edit = Some(EditText {
        anchor: 0,
        focus: 0,
        runs: vec![run(0, 0, 0, &[], &[])],
    });
    let tree = Tree::new(update(&[input], "", 1.).unwrap(), true);
    assert!(
        node(tree.state(), 2)
            .text_selection()
            .unwrap()
            .is_degenerate()
    );
}

#[test]
fn audit_messages_explain_repairs_and_do_not_count_nested_targets_as_neighbors() {
    let mut image = item(1, 0, Role::Image, "");
    image.bounds.w = 0.;
    let mut scroll = item(2, 0, Role::Group, "");
    scroll.flags.focus = true;
    scroll.scroll = Some(Scrolled::default());
    let mut control = item(3, 0, Role::None, "");
    control.flags.focus = true;
    control.bounds.h = 0.;
    let mut hidden = button(4, 0, "Hidden");
    hidden.flags.decorative = true;
    let mut heading = item(5, 0, Role::Heading, "");
    heading.level = 3;
    let mut first = item(6, 0, Role::Heading, "Start");
    first.level = 1;
    let mut text = item(7, 0, Role::Text, "Low");
    text.colors = Some((gray(1., 1.), gray(1., 1.)));
    let mut one = button(8, 0, "Repeat");
    one.bounds = Rect {
        x: 0.,
        y: 0.,
        w: 8.,
        h: 8.,
    };
    let mut two = button(9, 0, "Repeat");
    two.bounds = Rect {
        x: 16.,
        y: 0.,
        w: 8.,
        h: 8.,
    };
    let items = [
        image, scroll, control, hidden, first, heading, text, one, two,
    ];
    let issues = audit(&items);
    let messages: Vec<_> = issues
        .iter()
        .map(|i| (i.id, i.code, i.message.as_str(), i.name.as_str()))
        .collect();
    assert_eq!(
        messages,
        [
            (
                1,
                "missing-name",
                "This image has no name. Add a label, or mark it decorative.",
                ""
            ),
            (
                2,
                "missing-name",
                "This scroll region has no name. Add a label.",
                ""
            ),
            (
                7,
                "low-contrast",
                "Text contrast is 1.00:1. Make it at least 4.5:1.",
                "Low"
            ),
            (
                8,
                "small-target",
                "This button is 8x8 px. Make it at least 24x24 px, or leave more space around it.",
                "Repeat"
            ),
            (
                9,
                "small-target",
                "This button is 8x8 px. Make it at least 24x24 px, or leave more space around it.",
                "Repeat"
            ),
            (
                8,
                "duplicate-name",
                "2 controls here have the name \"Repeat\". Give each one a different name or description.",
                "Repeat"
            ),
            (
                5,
                "empty-heading",
                "This heading has no text. Add text, or remove the heading.",
                ""
            ),
            (
                5,
                "heading-skip",
                "This heading is level 3 after level 1. Use level 2, or add the missing level.",
                ""
            ),
            (
                3,
                "focusable-hidden",
                "This control can get keyboard focus, but it has no size on screen. Remove it from focus, or show it.",
                ""
            ),
            (
                4,
                "focusable-hidden",
                "This button can get keyboard focus, but screen readers cannot find it. Remove it from focus, or do not mark it decorative.",
                "Hidden"
            ),
        ]
    );
    let mut parent = button(10, 0, "Parent");
    parent.bounds = Rect {
        x: 0.,
        y: 0.,
        w: 8.,
        h: 8.,
    };
    let mut child = button(11, 2, "Child");
    child.bounds = parent.bounds;
    let group = item(12, 1, Role::Group, "Inside");
    assert!(audit(&[parent, group, child]).is_empty());
    let mut value_only = item(13, 0, Role::Group, "");
    value_only.value = "Value".into();
    value_only.colors = Some((gray(1., 1.), gray(1., 1.)));
    assert_eq!(
        audit(&[value_only])[0].message,
        "Text contrast is 1.00:1. Make it at least 4.5:1."
    );
    let mut control = button(14, 0, "Large");
    control.text_size = 24.;
    control.colors = Some((gray(1., 1.), gray(1., 1.)));
    assert_eq!(
        audit(&[control])[0].message,
        "Text contrast is 1.00:1. Make it at least 3:1."
    );
}

#[test]
fn absorbed_label_fragments_and_disabled_text_runs_remain_a_valid_tree() {
    let mut input = item(5, 0, Role::TextInput, "Off");
    input.flags.disabled = true;
    input.value = "x".into();
    input.edit = Some(EditText {
        anchor: 0,
        focus: 1,
        runs: vec![run(0, 0, 1, &[1], &[0])],
    });
    let items = [
        button(1, 0, ""),
        item(2, 1, Role::Text, " Save "),
        item(3, 1, Role::Text, ""),
        item(4, 1, Role::Text, "file"),
        input,
    ];
    let tree = Tree::new(update(&items, "", 1.).unwrap(), true);
    assert_eq!(node(tree.state(), 1).label().as_deref(), Some("Save file"));
    assert_eq!(
        text(&items),
        "button \"Save file\"\ntext_input \"Off\" value=\"x\" disabled\n"
    );
    assert!(node(tree.state(), 5).supports_text_ranges());
    assert!(
        !node(tree.state(), 5)
            .data()
            .supports_action(Action::SetTextSelection)
    );
}
