// Included by pear_runtime.c only for programs that import std.desktop.
static PearValue *desktop_error(PearContext *c, const char *message) {
    return error_result(c, "std.desktop.DesktopError", message);
}

static int desktop_string(const PearValue *v) {
    return v && v->tag == PEAR_STRING && !memchr(v->as.text.bytes, 0, v->as.text.size);
}

static PearControl *desktop_control(PearContext *c, PearWindow *w, PearControlKind kind) {
    if (w->count == w->capacity) {
        size_t capacity = w->capacity ? w->capacity * 2 : 16;
        PearControl **list = realloc(w->controls, capacity * sizeof(*list));
        if (!list) { pear_fail(c, "out of memory"); return NULL; }
        w->controls = list;
        w->capacity = capacity;
    }
    PearControl *control = allocate(c, 1, sizeof(*control));
    if (!control) return NULL;
    control->window = w;
    control->kind = kind;
    control->id = w->count;
    w->controls[w->count++] = control;
    return control;
}

static PearValue *desktop_add(PearContext *c, PearWindow *w, PearControl *parent, PearValue *const *args) {
    if (parent->kind > UI_SCROLL || (parent->kind == UI_SCROLL && parent->children))
        return desktop_error(c, "invalid layout parent");
    if (w->count >= INT_MAX) return desktop_error(c, "too many controls");
    if (!desktop_string(args[2]) || !desktop_string(args[3]) || !require(c, args[7], PEAR_LIST))
        return desktop_error(c, "control text cannot contain NUL");
    static const char *const kinds[] = {
        "column", "row", "grid", "scroll", "label", "button", "text_field", "checkbox", "slider", "dropdown"
    };
    int kind = 0;
    while (kind <= UI_DROPDOWN && strcmp(args[2]->as.text.bytes, kinds[kind])) kind++;
    if (kind > UI_DROPDOWN) return desktop_error(c, "unknown control");
    uint64_t a = pear_as_nat(c, args[4]), b = pear_as_nat(c, args[5]), value = pear_as_nat(c, args[6]);
    size_t n = args[7]->as.sequence.count;
    if (a > INT_MAX || b > INT_MAX || value > INT_MAX || n > INT_MAX)
        return desktop_error(c, "control value exceeds the native range");
    if (kind <= UI_GRID && (a > 32767 || b > 32767 || (kind == UI_GRID && (!value || value > 32767))))
        return desktop_error(c, "invalid layout dimensions");
    if (kind == UI_SLIDER && (a >= b || value < a || value > b))
        return desktop_error(c, "invalid slider range or value");
    if (kind == UI_DROPDOWN && value >= n) return desktop_error(c, "invalid drop-down selection");
    const char **items = n ? allocate(c, n, sizeof(*items)) : NULL;
    if (n && !items) return NULL;
    for (size_t i = 0; i < n; i++) {
        PearValue *item = args[7]->as.sequence.items[i];
        if (!desktop_string(item)) { free(items); return desktop_error(c, "item cannot contain NUL"); }
        items[i] = item->as.text.bytes;
    }
    PearControl *control = desktop_control(c, w, kind);
    if (!control) { free(items); return NULL; }
    control->first = kind == UI_DROPDOWN ? (int)n : (int)a;
    control->second = (int)b;
    control->value = (int)value;
    w->updating = 1;
    pear_window_add(parent, control, args[3]->as.text.bytes, items);
    w->updating = 0;
    free(items);
    parent->children++;
    return primitive_result(c, 1, pear_nat(control->id));
}

static PearValue *desktop_event(PearContext *c, PearWindow *w) {
    pear_window_wait(w);
    if (w->failed) { pear_fail(c, "out of memory queuing desktop event"); return NULL; }
    PearInput *event = w->closed ? NULL : w->head;
    if (!event && !w->closed) return desktop_error(c, "desktop event loop stopped");
    const char *names[] = {"control", "text", "value"};
    const char *text = event ? event->text : "";
    PearValue *fields[] = {pear_nat(event ? event->control : 0), pear_string(text, strlen(text)),
                           pear_nat(event ? event->value : 0)};
    PearValue *result = pear_object(c, "std.desktop.Event", 3, names, fields, NULL);
    for (size_t i = 0; i < 3; i++) pear_drop(c, fields[i]);
    if (event) {
        w->head = event->next;
        if (!w->head) w->tail = NULL;
        free(event);
    }
    return primitive_result(c, 1, result);
}

static PearValue *desktop_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    if (!c->primary) return desktop_error(c, "desktop operations require the main task");
    if (!strcmp(op, "open")) {
        if (!arity(c, count, 3)) return NULL;
        if (!desktop_string(args[0])) return desktop_error(c, "window title cannot contain NUL");
        uint64_t width = pear_as_nat(c, args[1]), height = pear_as_nat(c, args[2]);
        if (!width || !height || width > 32767 || height > 32767)
            return desktop_error(c, "invalid window dimensions");
        PearValue *owner = resource_value(c, RESOURCE_WINDOW);
        if (!owner) return NULL;
        owner->as.resource->window_owner = c->shared;
        PearWindow *w = owner->as.resource->window = allocate(c, 1, sizeof(*w));
        if (!w || !desktop_control(c, w, UI_COLUMN)) { pear_drop(c, owner); return NULL; }
        if (!pear_window_open(w, args[0]->as.text.bytes, (int)width, (int)height)) {
            pear_drop(c, owner);
            return desktop_error(c, "no native display or not on the main thread");
        }
        return primitive_result(c, 1, owner);
    }
    int add = !strcmp(op, "add"), update = !strcmp(op, "set_text"), number = !strcmp(op, "set_value");
    if (!arity(c, count, add ? 8 : update || number ? 3 : 1)) return NULL;
    Resource *resource = get_resource(c, args[0], RESOURCE_WINDOW);
    if (!resource) return NULL;
    PearWindow *w = resource->window;
    if (!w) return desktop_error(c, "window already released");
    if (!strcmp(op, "close")) {
        pear_window_free(w);
        resource->window = NULL;
        return primitive_result(c, 1, pear_unit());
    }
    if (w->closed) return desktop_error(c, "window closed");
    if (!strcmp(op, "next_event")) return desktop_event(c, w);
    if (!add && !update && !number) return desktop_error(c, "unknown desktop operation");
    uint64_t id = pear_as_nat(c, args[1]);
    if (id >= w->count) return desktop_error(c, "unknown control");
    PearControl *control = w->controls[id];
    if (add) return desktop_add(c, w, control, args);
    if (update) {
        if (control->kind < UI_LABEL || control->kind > UI_CHECK || !desktop_string(args[2]))
            return desktop_error(c, "invalid control or text");
        w->updating = 1;
        pear_window_set_text(control, args[2]->as.text.bytes);
    } else {
        uint64_t value = pear_as_nat(c, args[2]);
        if (control->kind < UI_CHECK ||
            (control->kind == UI_CHECK && value > 1) ||
            (control->kind == UI_SLIDER && (value < (uint64_t)control->first || value > (uint64_t)control->second)) ||
            (control->kind == UI_DROPDOWN && value >= (uint64_t)control->first))
            return desktop_error(c, "invalid control or value");
        w->updating = 1;
        pear_window_set_value(control, (int)value);
    }
    w->updating = 0;
    return primitive_result(c, 1, pear_unit());
}
