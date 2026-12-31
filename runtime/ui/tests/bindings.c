/* Included by runtime_test.c to share its test frame and assertions. */
static PearValue *ui_test_call(PearUiOp op, size_t count, PearValue *const *args) {
    PearValue *result = pear_ui_op(c, op, count, args);
    CHECK(result && !pear_context_failed(c));
    return O(result);
}
#define UI(op, ...) ui_test_call(PEAR_UI_OP_##op, sizeof((PearValue *[]){__VA_ARGS__}) / sizeof(PearValue *), (PearValue *[]){__VA_ARGS__})
#define UI_ERROR(op, message, ...) do { \
    PearValue *args[] = {__VA_ARGS__}; \
    CHECK(!pear_ui_op(c, PEAR_UI_OP_##op, sizeof(args) / sizeof(*args), args)); \
    CHECK(strstr(pear_context_error(c), message)); \
    clear_error(); \
} while (0)

static PearValue *ui_test_window(void) {
    PearValue *result = UI(open, S("Reading list"), N(320), N(480), O(pear_bool(1)));
    CHECK(pear_result_is_ok(c, result));
    return O(pear_result_take(c, result));
}

static PearValue *ui_test_style(int painted) {
    const char *color_names[] = {"code"};
    PearValue *code = painted ? UI(rgb, N(33), N(66), N(99), N(255)) : N(0);
    PearValue *color = O(pear_object(c, "std.ui.Color", 1, color_names, &code, NULL));
    PearValue *unset = I(-1);
    const char *look_names[] = {"background", "color", "border_color", "opacity"};
    PearValue *look_args[] = {color, color, color, unset};
    PearValue *look = O(pear_object(c, "std.ui.Look", 4, look_names, look_args, NULL));
    const char *names[] = {"padding", "padding_x", "padding_y", "gap", "width", "height",
        "min_width", "max_width", "min_height", "max_height", "grow", "align", "justify",
        "radius", "border", "shadow", "opacity", "text_size", "weight", "animate_ms",
        "background", "color", "border_color", "hover", "press", "focus"};
    PearValue *fields[26];
    for (size_t i = 0; i < 20; ++i) fields[i] = unset;
    if (painted) {
        fields[0] = I(6);
        fields[5] = I(48);
        fields[11] = I(1);
        fields[13] = I(4);
        fields[16] = O(pear_float(0.9));
    }
    for (size_t i = 20; i < 23; ++i) fields[i] = color;
    for (size_t i = 23; i < 26; ++i) fields[i] = look;
    PearValue *style = O(pear_object(c, "std.ui.Style", 26, names, fields, NULL));
    pear_freeze(style);
    return style;
}

static int ui_test_pass(PearValue *window) {
    return pear_as_bool(c, UI(pass, window));
}

static PearValue *ui_test_find(PearValue *window, const char *role, const char *name) {
    PearValue *id = UI(find, window, S(role), S(name));
    CHECK(pear_as_nat(c, id));
    return id;
}

static const PearValue *ui_test_node(const PearValue *tree, const PearValue *id) {
    for (size_t i = 0; i < pear_length(c, tree); ++i) {
        const PearValue *node = pear_item(c, tree, i);
        if (pear_equal(pear_field(c, node, "id"), id)) return node;
    }
    CHECK(0);
    return NULL;
}

#define UI_NODE(window, tree, role, name) ui_test_node(tree, ui_test_find(window, role, name))
#define UI_NUMBER(node, name) pear_as_float(c, pear_field(c, node, name))
#define UI_NAT(node, name) pear_as_nat(c, pear_field(c, node, name))

static void ui_test_paint_cover(PearValue *window, PearValue *style, PearValue *decorative, PearValue *zero) {
    PearValue *picture = UI(canvas, window, N(7), N(80), N(50), S("Book cover"), decorative, style);
    PearValue *ink = UI(rgb, N(30), N(60), N(120), N(255));
    UI(gpu_draw, picture, N(21), N(1), zero, zero, N(1), S(""));
    UI(gpu_draw, picture, N(23), zero, zero, zero, zero,
       S("fn shade(uv: vec2f) -> vec4f { return frame.params; }"));
    UI(rect, picture, N(2), N(3), N(40), N(20), ink, N(3), zero);
    UI(circle, picture, N(50), N(10), N(4), ink, N(1));
    UI(line, picture, N(1), N(1), N(70), N(1), ink, N(1));
    UI(paint_text, picture, N(5), N(4), S("Pear"), ink, N(15));
    UI(paint_text, picture, N(5), N(22), S("Book"), ink, N(15));
    UI(paint_vector, picture, N(PEAR_UI_MOVE_TO), N(55), N(32), zero, zero, zero, zero, zero);
    UI(paint_vector, picture, N(PEAR_UI_CUBIC_TO), N(55), N(16), N(70), N(16), N(70), N(32), zero);
    UI(paint_vector, picture, N(PEAR_UI_DRAW_PATH), zero, zero, zero, zero, zero, N(2), ink);
    const uint8_t pixel[] = {255, 120, 0, 255};
    UI(paint_image, picture, N(55), N(38), N(15), N(4), N(1), N(1), O(pear_bytes(pixel, sizeof(pixel))));
    UI(end_canvas, window, picture);
}

static void ui_test_layout_and_paint(void) {
    start();
    PearValue *window = ui_test_window(), *style = ui_test_style(0), *painted = ui_test_style(1);
    PearValue *zero = N(0), *yes = O(pear_bool(1)), *no = O(pear_bool(0));
    CHECK(pear_as_bool(c, ok(UI(next, window))));
    CHECK(ui_test_pass(window));
    PearValue *content = UI(slot, window, N(1));
    UI(heading, window, N(2), S("My books"), N(2), style);
    UI(status, window, N(3), S("Two books"), style);
    UI(progress, window, N(4), O(pear_float(0.5)), S("Reading progress"), style);
    UI(spacer, window, N(5), style);
    UI(divider, window, N(6), style);
    PearValue *list_site = N(9), *row_height = N(24);
    PearValue *range = UI(rows, window, list_site, N(2), row_height);
    CHECK(pear_as_nat(c, pear_item(c, range, 0)) == 0);
    CHECK(pear_as_nat(c, pear_item(c, range, 1)) == 2);
    PearValue *rows = UI(slot, window, N(10));
    for (uint64_t i = 0; i < 2; ++i) {
        UI(enter, window, N(11), N(i));
        UI(slot, window, N(12));
        UI(text, window, N(13), S(i ? "Plum" : "Pear"), style);
        CHECK(pear_as_bool(c, UI(end_row, window)));
        UI(leave, window);
    }
    UI(end_slot, window);
    UI(lazy_column, window, list_site, row_height, S("Books"), style, rows);
    UI(end_slot, window);
    PearValue *row_slot = UI(slot, window, N(14));
    UI(stack, window, N(15), style, content);
    ui_test_paint_cover(window, painted, no, zero);
    UI(text, window, N(24), S("Shelf"), painted);
    PearValue *decoration = UI(canvas, window, N(8), N(8), N(8), S(""), yes, style);
    UI(end_canvas, window, decoration);
    UI(end_slot, window);
    PearValue *scroll_slot = UI(slot, window, N(16));
    UI(row, window, N(17), N(3), style, row_slot);
    UI(end_slot, window);
    PearValue *root_slot = UI(slot, window, N(18));
    UI(scroll, window, N(19), S("Reading list"), style, scroll_slot);
    UI(end_slot, window);
    PearValue *outer = UI(slot, window, N(20));
    UI(column, window, N(21), I(-1), style, root_slot);
    PearValue *extra = UI(slot, window, N(22));
    UI(text, window, N(23), S("Choose a book"), style);
    UI(end_slot, window);
    UI(place, window, extra);
    UI(end_slot, window);
    UI(place, window, outer);
    CHECK(!ui_test_pass(window));
    const PearValue *tree = UI(tree, window);
    CHECK(UI_NAT(UI_NODE(window, tree, "heading", "My books"), "level") == 2);
    const PearValue *cover = UI_NODE(window, tree, "image", "Book cover");
    CHECK(UI_NUMBER(cover, "width") == 80 && UI_NUMBER(cover, "height") == 50);
    const PearValue *shelf = UI_NODE(window, tree, "text", "Shelf");
    CHECK(UI_NUMBER(shelf, "x") >= UI_NUMBER(cover, "x") + UI_NUMBER(cover, "width"));
    CHECK(UI_NUMBER(shelf, "height") == 48);
    text(pear_field(c, UI_NODE(window, tree, "progress", "Reading progress"), "value"), "0.5");
    CHECK(pear_as_nat(c, UI(find, window, S("button"), S("My books"))) == 0);
    ui_test_find(window, "list", "Books");
    ui_test_find(window, "text", "Choose a book");
    finish();
}

typedef struct {
    PearValue *window, *style, *name, *checked, *enabled, *rating, *empty, *no, *zero;
    unsigned submits, clicks;
} UiForm;

static void ui_test_form_pass(UiForm *form) {
    PearValue *w = form->window, *s = form->style;
    PearValue *submit = UI(action, w, N(1)), *add = UI(action, w, N(2));
    UI(input, w, N(3), form->name, S("Name"), S("Enter a name"), s, form->no, form->no, submit);
    UI(checkbox, w, N(4), form->checked, S("Read"), s);
    UI(switch_control, w, N(5), form->enabled, S("Share"), s);
    UI(slider, w, N(6), form->rating, S("Rating"), form->zero, N(10), N(1), s);
    UI(button, w, N(7), S("Add"), add, s, form->no, form->empty);
    UI(button, w, N(8), form->empty, form->zero, s, form->no, form->empty);
    UI(button, w, N(9), S("Disabled"), form->zero, s, O(pear_bool(1)), form->empty);
    UI(input, w, N(10), form->empty, S("Password"), form->empty, s, O(pear_bool(1)), form->no, form->zero);
    UI(input, w, N(11), form->empty, S("Notes"), form->empty, s, form->no, O(pear_bool(1)), form->zero);
    if (pear_as_bool(c, UI(fired, w, submit))) ++form->submits;
    if (pear_as_bool(c, UI(ran, w)) && pear_as_bool(c, UI(fired, w, add))) {
        UI(fire, w, submit);
        CHECK(pear_as_bool(c, UI(fired, w, submit)));
        ++form->clicks;
    }
}

static void ui_test_form(void) {
    start();
    UiForm form = { .window = ui_test_window(), .style = ui_test_style(0), .name = S(""),
        .checked = O(pear_bool(0)), .enabled = O(pear_bool(0)), .rating = O(pear_float(3)),
        .empty = S(""), .no = O(pear_bool(0)), .zero = N(0) };
    PearValue *w = form.window;
    while (ui_test_pass(w)) ui_test_form_pass(&form);
    PearValue *add = ui_test_find(w, "button", "Add"), *name = ui_test_find(w, "text_input", "Name");
    PearValue *read = ui_test_find(w, "checkbox", "Read"), *share = ui_test_find(w, "switch", "Share");
    CHECK(pear_as_nat(c, UI(find, w, S("button"), S("Not present"))) == 0);
    UI(type_text, w, name, S("Pèar"));
    while (ui_test_pass(w)) ui_test_form_pass(&form);
    text(form.name, "Pèar");
    UI(press_key, w, S("Enter"));
    UI(click, w, add);
    UI(click, w, read);
    UI(click, w, share);
    while (ui_test_pass(w)) ui_test_form_pass(&form);
    CHECK(form.submits == 1 && form.clicks == 1);
    CHECK(pear_as_bool(c, form.checked) && pear_as_bool(c, form.enabled));
    UI(press_key, w, S("Tab"));
    UI(press_key, w, S("Right"));
    while (ui_test_pass(w)) ui_test_form_pass(&form);
    CHECK(pear_as_float(c, form.rating) == 4);
    const PearValue *tree = UI(tree, w);
    text(pear_field(c, ui_test_node(tree, name), "value"), "Pèar");
    CHECK(UI_NAT(UI_NODE(w, tree, "button", "Disabled"), "flags") & PEAR_UI_DISABLED);
    CHECK(UI_NAT(UI_NODE(w, tree, "text_input", "Password"), "flags") & PEAR_UI_PASSWORD);
    CHECK(UI_NAT(UI_NODE(w, tree, "text_input", "Notes"), "flags") & PEAR_UI_MULTILINE);
    CHECK(pear_as_bool(c, pear_field(c, UI_NODE(w, tree, "slider", "Rating"), "focused")));
    PearValue *audit = UI(audit, w), *missing = S("missing-name");
    const PearValue *missing_name = NULL;
    for (size_t i = 0; i < pear_length(c, audit); ++i) {
        const PearValue *issue = pear_item(c, audit, i);
        if (!pear_equal(pear_field(c, issue, "code"), missing)) continue;
        missing_name = issue;
        break;
    }
    PearValue *message = S("This button has no name. Add a label.");
    CHECK(missing_name && pear_equal(pear_field(c, missing_name, "message"), message)
        && pear_equal(pear_field(c, missing_name, "name"), form.empty));
    finish();
}

static void ui_test_cache(void) {
    start();
    PearValue *w = ui_test_window(), *site = N(1), *key = S("pear"), *style = ui_test_style(0);
    PearValue *version = UI(signal, S("Pèar"));
    CHECK(pear_equal(version, UI(read_signal, version)));
    PearValue *map = O(pear_map(c, 1, &version, &key));
    text(pear_index(c, map, version), "pear");
    PearValue *items[] = {version, N(2)};
    PearValue *tuple = O(pear_sequence(c, PEAR_TUPLE, 2, items));
    PearValue *id = NULL;
    for (int build = 0; build < 3; ++build) {
        CHECK(ui_test_pass(w));
        PearValue *identity = UI(key, w, site, key);
        if (id) CHECK(pear_equal(id, identity));
        id = identity;
        UI(enter, w, site, id);
        int reused = pear_as_bool(c, UI(reuse, w, site, tuple));
        CHECK(reused == (build == 1));
        if (!reused) UI(text, w, N(2), S(build ? "New" : "Retained"), style);
        UI(leave, w);
        CHECK(!ui_test_pass(w));
        ui_test_find(w, "text", build == 2 ? "New" : "Retained");
        if (build == 1) {
            items[0] = UI(signal, S("Pèar"));
            tuple = O(pear_sequence(c, PEAR_TUPLE, 2, items));
        }
    }
    CHECK(ui_test_pass(w));
    CHECK(pear_as_nat(c, UI(key, w, site, I(-1))) == UINT64_MAX);
    CHECK(pear_as_nat(c, UI(key, w, site, N(8))) == 8);
    finish();
}

static void ui_test_validation(void) {
    start();
    PearValue *w = ui_test_window(), *site = N(1), *zero = N(0), *no = O(pear_bool(0));
    PearValue *style = ui_test_style(0);
    PearUiArg rgb[] = {{.scalar = pear_scalar_nat(1)}, {.scalar = pear_scalar_nat(2)},
                       {.scalar = pear_scalar_nat(3)}, {.value = N(255)}};
    PearValue *color = O(pear_ui_args(c, PEAR_UI_OP_rgb, 4, rgb));
    CHECK(pear_as_nat(c, color) == UINT64_C(0x200010203ff));
    CHECK(!pear_ui_args(c, PEAR_UI_OP_keep, 4, rgb));
    CHECK(strstr(pear_context_error(c), "invalid UI argument list"));
    clear_error();
    rgb[0].scalar = pear_no_scalar();
    CHECK(!pear_ui_args(c, PEAR_UI_OP_rgb, 4, rgb));
    CHECK(strstr(pear_context_error(c), "invalid UI scalar"));
    clear_error();
    CHECK(!pear_ui_op(c, PEAR_UI_OP_COUNT, 0, NULL));
    CHECK(strstr(pear_context_error(c), "unknown UI operation"));
    clear_error();
    CHECK(!pear_ui_op(c, PEAR_UI_OP_root_required, 0, NULL));
    CHECK(strstr(pear_context_error(c), "supply a view block"));
    clear_error();
    UI_ERROR(pass, "argument count mismatch", w, site);
    UI_ERROR(pass, "missing UI argument", NULL);
    UI_ERROR(next, "type mismatch", no);
    UI_ERROR(text, "no active UI pass", w, site, S("text"), style);
    UI_ERROR(rgb, "RGB channels", N(256), zero, zero, zero);
    UI_ERROR(open, "type mismatch", zero, N(100), N(100), no);
    PearValue *invalid = UI(open, S("Too wide"), N(16385), N(48), no);
    err(invalid);
    text(pear_field(c, pear_result_value(c, invalid), "message"), "invalid window dimensions");
    invalid = UI(open, O(pear_string("x\0y", 3)), N(100), N(100), O(pear_bool(1)));
    err(invalid);
    text(pear_field(c, pear_result_value(c, invalid), "message"), "window title cannot contain NUL");
    char *oversize = malloc(UI_MAX_TEXT + 1);
    CHECK(oversize);
    memset(oversize, 'x', UI_MAX_TEXT + 1);
    PearValue *too_long = O(pear_string(oversize, UI_MAX_TEXT + 1));
    free(oversize);
    UI_ERROR(open, "length over 1 MiB", too_long, N(100), N(100), no);
    UI_ERROR(circle, "stale or foreign UI painter", zero, zero, zero, zero, zero, zero);
    UI_ERROR(find, "type mismatch", w, no, S("name"));
    UI_ERROR(press_key, "unknown UI key", w, S("Not a key"));
    UI_ERROR(type_text, "type mismatch", w, zero, no);
    UI_ERROR(click, "stale UI input target", w, N(99));
    UI_ERROR(screenshot, "type mismatch", w, no);
    PearValue *shot = UI(screenshot, w, S("reading-list.png"));
    err(shot);
    text(pear_field(c, pear_result_value(c, shot), "message"), "build a UI frame before taking a screenshot");
    CHECK(ui_test_pass(w));
    err(UI(next, w));
    UI(slot, w, site);
    UI(end_slot, w);
    UI_ERROR(slot, "duplicate UI scope", w, site);
    UI_ERROR(enter, "type mismatch", w, site, no);
    UI_ERROR(text, "type mismatch", w, no, S("text"), style);
    UI_ERROR(heading, "heading level", w, site, S("Heading"), N(7), style);
    UI_ERROR(progress, "finite and exactly representable", w, site, N(UINT64_MAX), S("progress"), style);
    UI_ERROR(canvas, "dimension out of range", w, site, I(-1), N(8), S(""), no, style);
    UI_ERROR(text, "invalid UI object", w, site, S("text"), O(pear_object(c, "Other", 0, NULL, NULL, NULL)));
    UI_ERROR(rows, "invalid lazy list range", w, site, N(5), zero);
    UI_ERROR(rows, "type mismatch", w, site, no, N(10));
    UI_ERROR(lazy_column, "missing lazy list range", w, site, N(10), S("list"), style, zero);
    UI(rows, w, site, N(1), N(10));
    UI_ERROR(lazy_column, "mismatched lazy list range", w, N(2), N(10), S("list"), style, zero);
    UI_ERROR(end_row, "no open lazy row slot", w);
    PearValue *action = UI(action, w, site);
    UI_ERROR(fire, "outside an update", w, action);
    UI_ERROR(keep, "not restored", w, site, pear_nat(3));
    UI(restore, w, site, N(1));
    UI_ERROR(restore, "already restored", w, site, N(1));
    UI(keep, w, site, pear_nat(3));
    UI_ERROR(end_canvas, "stale or foreign UI painter", w, zero);
    PearValue *painter = UI(canvas, w, site, N(8), N(8), S(""), no, style);
    UI_ERROR(tree, "finish the Canvas", w);
    UI_ERROR(circle, "stale or foreign UI painter", N(123), zero, zero, N(1), color, zero);
    UI_ERROR(circle, "Canvas needs a color", painter, zero, zero, N(1), zero, zero);
    UI_ERROR(circle, "invalid UI color", painter, zero, zero, N(1), N(123), zero);
    UI_ERROR(gpu_draw, "invalid GPU command", painter, N(25), zero, zero, zero, zero, S(""));
    UI(end_canvas, w, painter);
    CHECK(!ui_test_pass(w));
    CHECK(ui_test_pass(w));
    UI_ERROR(restore, "UI state type mismatch", w, site, S("wrong type"));
    PearValue *key = UI(key, w, site, S("pear"));
    UI_ERROR(enter, "mismatched UI row key", w, N(2), key);
    UI(leave, w);
    PearContext *foreign = pear_context_new();
    CHECK(!pear_ui_op(foreign, PEAR_UI_OP_pass, 1, &w));
    CHECK(strstr(pear_context_error(foreign), "foreign UI window"));
    pear_context_free(foreign);
    finish();
}

static void ui_binding_tests(void) {
    ui_test_layout_and_paint();
    ui_test_form();
    ui_test_cache();
    ui_test_validation();
}

#undef UI_ERROR
#undef UI
#undef UI_NODE
#undef UI_NUMBER
#undef UI_NAT
