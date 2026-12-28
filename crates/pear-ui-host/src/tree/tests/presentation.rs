use super::*;
use crate::model::{Align, Color, Look, Paint};

#[test]
fn a_resized_editor_reflows_text_without_losing_the_selection() {
    let words = "a long field with enough words to wrap when the window narrows";
    let area = input(2, words).flags(|f| f.multiline = true).style(Style {
        justify: Some(Align::End),
        ..Style::default()
    });
    let mut tree = open(column(vec![area]));
    tree.input(Input::Focus(2));
    tree.input(Input::Select {
        id: 2,
        anchor: 2,
        focus: 6,
    });
    let lines = |tree: &Tree| node(tree, 2).edit.unwrap().runs.last().unwrap().line + 1;
    let wide = lines(&tree);
    tree.input(Input::Resize {
        width: 100.0,
        height: 300.0,
        scale: 1.0,
    });
    let scene = tree.tick(Duration::ZERO).scene.unwrap();
    assert_eq!((scene.width, scene.height), (100, 300));
    assert!(lines(&tree) > wide);
    assert_eq!(selection(&tree, 2), (2, 6));
    key(&mut tree, Key::Copy);
    assert_eq!(tree.take_copied().as_deref(), Some("long"));
    tree.input(Input::Resize {
        width: 400.0,
        height: 300.0,
        scale: 1.0,
    });
    tree.tick(Duration::ZERO);
    assert_eq!(lines(&tree), wide);
}

#[test]
fn changing_the_display_preferences_preserves_range_and_updates_the_scene() {
    let mut progress = part(3, Kind::Canvas, Role::Progress, "", Flags::default());
    progress.spec.range = Range {
        maximum: 1.0,
        value: 0.5,
        ..Range::default()
    };
    let mut tree = open(column(vec![slider(2, 0.5), progress]));
    tree.input(Input::DarkMode(true));
    let dark = tree.tick(Duration::ZERO).scene.unwrap();
    tree.input(Input::HighContrast(true));
    let contrast = tree.tick(Duration::ZERO).scene.unwrap();
    assert_ne!(dark, contrast);
    tree.input(Input::HighContrast(true));
    assert!(tree.tick(Duration::ZERO).scene.is_none());
    tree.input(Input::DarkMode(false));
    let light = tree.tick(Duration::ZERO).scene.unwrap();
    assert_ne!(light.background, dark.background);
    assert_eq!(node(&tree, 2).range.value, 0.5);
    assert_eq!(node(&tree, 3).range.value, 0.5);
}

#[test]
fn character_runs_preserve_long_text_and_multibyte_graphemes() {
    let long_cluster = format!("e{}", "\u{301}".repeat(140));
    let value = format!("{}{long_cluster}!", "x".repeat(260));
    let tree = open(column(vec![input(2, &value)]));
    let runs = node(&tree, 2).edit.unwrap().runs;
    let mut at = 0;
    for run in runs {
        assert_eq!(run.start, at);
        assert!(run.lengths.len() <= 255);
        for bytes in run.lengths {
            assert!(bytes > 0);
            at += usize::from(bytes);
            assert!(value.is_char_boundary(at));
        }
        assert_eq!(run.end, at);
    }
    assert_eq!(at, value.len());
}

#[test]
fn a_reader_sees_the_color_behind_a_stacked_label_and_skips_empty_text() {
    let bg = Rgba([0.25, 0.5, 0.75, 1.0]);
    let bounds = Style {
        width: Some(120.0),
        height: Some(40.0),
        ..Style::default()
    };
    let back = group(3, Kind::Column, vec![]).style(Style {
        look: Look {
            background: Some(Color::Fixed(bg)),
            ..Look::default()
        },
        ..bounds.clone()
    });
    let label = part(4, Kind::Text, Role::None, "Title", Flags::default()).style(bounds);
    // A small layer does not hide the one behind it.
    let dot = part(7, Kind::Canvas, Role::Image, "", Flags::default())
        .flags(|flags| flags.decorative = true)
        .style(Style {
            width: Some(8.0),
            height: Some(8.0),
            look: Look {
                background: Some(Color::Fixed(Rgba([1.0; 4]))),
                ..Look::default()
            },
            ..Style::default()
        });
    let stack = group(2, Kind::Stack, vec![back, dot, label]);
    let field = part(5, Kind::Input, Role::None, "value", FOCUS);
    let tree = open(column(vec![stack, field, text(6, "")]));
    let items = tree.accessible();
    assert_eq!(items.iter().map(|n| n.id).collect::<Vec<_>>(), [4, 5]);
    assert_eq!(
        (items[0].role, items[1].role),
        (Role::Text, Role::TextInput)
    );
    assert_eq!(items[0].colors.unwrap().1, bg);
}

#[test]
fn a_chart_label_scales_with_its_canvas_and_custom_slider_uses_the_full_width() {
    let mut chart = part(2, Kind::Canvas, Role::Slider, "", FOCUS)
        .flags(|f| f.drag = true)
        .style(Style {
            width: Some(200.0),
            height: Some(32.0),
            ..Style::default()
        });
    let color = Color::Theme(Token::Text);
    chart.spec.paint = [
        Paint::Line {
            from: [0.0; 2],
            to: [200.0, 0.0],
            width: 1.0,
            color,
        },
        Paint::Text {
            at: [2.0, 2.0],
            text: "Volume".into(),
            size: 12.0,
            color,
        },
    ]
    .into();
    chart.spec.range = Range {
        value: 0.0,
        minimum: 0.0,
        maximum: 200_000.0,
        step: 100.0,
    };
    let mut tree = open(column(vec![chart.clone()]));
    let area = rect(&tree, 2);
    tree.input(Input::PointerMove {
        x: area.x + 150.0,
        y: area.y + 8.0,
    });
    assert_eq!(
        tree.input(Input::PointerDown),
        [Event {
            node: 2,
            kind: EventKind::Value(150_000.0)
        }]
    );
    tree.input(Input::PointerUp);
    for scale in [1.0, 2.0] {
        tree.input(Input::Resize {
            width: 400.0,
            height: 300.0,
            scale,
        });
        let scene = tree.tick(Duration::ZERO).scene.unwrap();
        let sizes: Vec<_> = scene
            .items
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Glyphs(run) => Some(run.size),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, [12.0 * scale]);
    }
    // A custom range without a step moves by one percent with the keyboard.
    chart.spec.role = Role::Image;
    chart.spec.range.step = 0.0;
    tree.commit(frame(column(vec![chart])));
    tree.input(Input::Focus(2));
    assert_eq!(values(&key(&mut tree, Key::Right)), [2000.0]);
}

#[test]
fn a_translucent_background_gets_text_that_the_audit_accepts() {
    let gray = Rgba([0.9, 0.9, 0.9, 0.5]);
    let shade = Rgba([0.0, 0.0, 0.0, 0.6]);
    let mid = Rgba([150.0 / 255.0, 150.0 / 255.0, 150.0 / 255.0, 192.0 / 255.0]);
    let faint = Rgba([1.0, 1.0, 1.0, 10.0 / 255.0]);
    let clear = Rgba([0.0; 4]);
    let slate = Rgba([119.0 / 255.0, 119.0 / 255.0, 119.0 / 255.0, 1.0]);
    let filled = |color| Style {
        look: Look {
            background: Some(Color::Fixed(color)),
            ..Look::default()
        },
        ..Style::default()
    };
    let cases = [
        (true, gray, clear),
        (false, shade, clear),
        (true, mid, clear),
        (false, faint, slate),
    ];
    for (dark, background, page) in cases {
        let button = button(2, "Save").style(filled(background));
        let mut tree = Tree::new(400.0, 300.0, 2.0);
        tree.input(Input::DarkMode(dark));
        let page = group(3, Kind::Column, vec![button]).style(filled(page));
        tree.commit(frame(column(vec![page])));
        let scene = tree.tick(Duration::ZERO).scene.unwrap();
        let painted = scene.items.iter().find_map(|item| match &item.shape {
            Shape::Glyphs(run) => Some(run.color),
            _ => None,
        });
        let items = tree.accessible();
        let (color, behind) = items[0].colors.unwrap();
        assert_eq!(painted, Some(color));
        assert!(contrast(color, behind) >= 4.5);
        assert!(crate::a11y::audit(&items).is_empty());
        // The hover and press shades keep the text readable.
        point(&mut tree, 2);
        tree.tick(Duration::ZERO);
        assert!(crate::a11y::audit(&tree.accessible()).is_empty());
        tree.input(Input::PointerDown);
        tree.tick(Duration::ZERO);
        assert!(crate::a11y::audit(&tree.accessible()).is_empty());
    }
}

#[test]
fn a_stacked_label_follows_the_layer_that_covers_it_after_a_resize_or_a_move() {
    let black = Rgba([0.0, 0.0, 0.0, 1.0]);
    let glass = Rgba([1.0, 1.0, 1.0, 0.2]);
    let filled = |color| Look {
        background: Some(Color::Fixed(color)),
        ..Look::default()
    };
    let page = |width| {
        let back = group(3, Kind::Column, vec![]).style(Style {
            width: Some(width),
            height: Some(40.0),
            animate_ms: Some(100),
            look: filled(black),
            ..Style::default()
        });
        let label = text(4, "Title").style(Style {
            look: filled(glass),
            ..Style::default()
        });
        column(vec![group(2, Kind::Stack, vec![back, label])])
    };
    let behind = |tree: &Tree| node(tree, 4).colors.unwrap().1;
    let mut tree = open(page(200.0));
    let page_color = behind(&tree);
    let on_black = crate::tree::theme::over(glass, black);
    let resize = |tree: &mut Tree, width| {
        tree.input(Input::Resize {
            width,
            height: 300.0,
            scale: 2.0,
        });
        tree.tick(Duration::ZERO);
        behind(tree)
    };
    assert_eq!(resize(&mut tree, 200.0), on_black);
    assert_eq!(resize(&mut tree, 400.0), page_color);
    tree.commit(frame(page(400.0)));
    tree.tick(Duration::ZERO);
    tree.tick(Duration::from_millis(100));
    assert_eq!(behind(&tree), on_black);
}

#[test]
fn a_stacked_label_reads_on_the_top_layer_that_covers_it() {
    let glass = Rgba([1.0, 1.0, 1.0, 0.2]);
    let filled = |color| Look {
        background: Some(color),
        ..Look::default()
    };
    let layer = |id, width, color| {
        group(id, Kind::Column, vec![]).style(Style {
            width: Some(width),
            height: Some(40.0),
            look: filled(color),
            ..Style::default()
        })
    };
    let black = layer(3, 200.0, Color::Fixed(Rgba([0.0, 0.0, 0.0, 1.0])));
    // This layer has the color of the page, but it still hides the black layer.
    let page = layer(4, 400.0, Color::Theme(Token::Background));
    let label = text(5, "Title").style(Style {
        width: Some(120.0),
        look: filled(Color::Fixed(glass)),
        ..Style::default()
    });
    let stack = group(2, Kind::Stack, vec![black, page, label]);
    let tree = open(column(vec![stack]));
    let background = crate::tree::theme::Theme::default().token(Token::Background);
    let behind = crate::tree::theme::over(glass, background);
    assert_eq!(node(&tree, 5).colors.unwrap().1, behind);
}

#[test]
fn a_stacked_label_uses_its_parent_when_the_covering_layer_is_too_deep() {
    let filled = |color| Look {
        background: Some(Color::Fixed(color)),
        ..Look::default()
    };
    let layer = |id, size, color| {
        group(id, Kind::Column, vec![]).style(Style {
            width: Some(size),
            height: Some(size),
            look: filled(color),
            ..Style::default()
        })
    };
    let mut inside = vec![layer(3, 200.0, Rgba([0.0, 0.0, 0.0, 1.0]))];
    // Small dots above the black layer that do not cover the label.
    let dots = (0..crate::tree::hover::LAYERS as Id)
        .map(|n| layer(10 + n, 4.0, Rgba([1.0, 0.0, 0.0, 1.0])));
    inside.extend(dots);
    inside.push(text(5, "Title").style(Style {
        width: Some(120.0),
        look: filled(Rgba([1.0, 1.0, 1.0, 0.2])),
        ..Style::default()
    }));
    let tree = open(column(vec![group(2, Kind::Stack, inside)]));
    let background = crate::tree::theme::Theme::default().token(Token::Background);
    let behind = crate::tree::theme::over(Rgba([1.0, 1.0, 1.0, 0.2]), background);
    assert_eq!(node(&tree, 5).colors.unwrap().1, behind);
}
