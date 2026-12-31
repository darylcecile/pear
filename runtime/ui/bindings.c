// Included only in the runtime of programs that import std.ui.
#include "pear_ui.h"

enum { UI_MAX_TEXT = 1 << 20, UI_MAX_PAINT = 100000, UI_MAX_ACTIONS = 1 << 20 };
typedef enum { UI_STATE, UI_INPUTS, UI_KEY } UiCellKind;
typedef struct {
    uint64_t scope, site, live_scope, id;
    uint32_t hash;
    UiCellKind kind;
    PearValue *value;
    int lent;
} UiCell;
typedef struct {
    uint64_t scope, site, count, first, end;
    double height;
} UiRows;
typedef struct UiWindow {
    Shared *owner;
    struct UiWindow *next;
    PearUi *host;
    int pass, ran;
    uint64_t generation, actions, fired;
    UiCell *cells;
    Index *index;
    size_t count, capacity, pending_key;
    UiRows *rows;
    size_t row_count, row_capacity;
    uint64_t canvas, painter;
    PearUiPaint *paint;
    size_t paints, paint_capacity;
    char *text;
    size_t bytes, text_capacity;
    PearValue *style_source;
    PearUiStyle style;
} UiWindow;

static PearValue *ui_fail(PearContext *c, const char *message) {
    pear_fail(c, message);
    return NULL;
}

static PearValue *ui_error(PearContext *c, PearUi *host, int typed) {
    PearUiText error = pear_ui_error(host);
    char message[512] = "UI host operation failed";
    if (error.data && error.length && error.length <= UI_MAX_TEXT) {
        size_t n = error.length < sizeof(message) ? error.length : sizeof(message) - 1;
        while (n < error.length && ((unsigned char)error.data[n] & 0xc0) == 0x80) --n;
        memcpy(message, error.data, n);
        message[n] = 0;
    }
    if (typed) return error_result(c, "std.ui.UiError", message);
    return ui_fail(c, message);
}

static PearValue *ui_command(PearContext *c, UiWindow *w, int result) {
    if (result != 1) return ui_error(c, w->host, 0);
    return pear_unit();
}

static uint64_t ui_fresh(PearContext *c) {
    static _Atomic uint64_t next = 1;
    uint64_t id = atomic_load(&next);
    while (id < (UINT64_MAX >> 20)) {
        if (atomic_compare_exchange_weak(&next, &id, id + 1)) return id;
    }
    pear_fail(c, "UI identities exhausted");
    return 0;
}

static void ui_destroy(PearContext *c, UiWindow *w) {
    if (w->owner->painter == w) w->owner->painter = NULL;
    pear_ui_close(w->host);
    pear_drop(c, w->style_source);
    for (size_t i = 0; i < w->count; ++i) pear_drop(c, w->cells[i].value);
    free(w->cells);
    free(w->index);
    free(w->rows);
    free(w->paint);
    free(w->text);
    free(w);
}

static void ui_release(PearContext *c, Resource *r) {
    UiWindow *w = r->state;
    if (!w) return;
    r->state = NULL;
    Shared *s = w->owner;
    if (pthread_equal(s->main_thread, pthread_self())) {
        ui_destroy(c, w);
        return;
    }
    // A worker may own the resource, but it cannot release the native window.
    mutex_lock(&s->mutex);
    w->next = s->deferred_ui;
    s->deferred_ui = w;
    mutex_unlock(&s->mutex);
}

static void ui_release_pending(PearContext *c) {
    Shared *s = c->shared;
    mutex_lock(&s->mutex);
    UiWindow *pending = s->deferred_ui;
    s->deferred_ui = NULL;
    mutex_unlock(&s->mutex);
    while (pending) {
        UiWindow *next = pending->next;
        ui_destroy(c, pending);
        pending = next;
    }
}

static PearUiText ui_text(PearContext *c, const PearValue *v) {
    if (!require(c, v, PEAR_STRING)) return (PearUiText){0};
    if (!v->as.text.bytes || v->as.text.size > UI_MAX_TEXT) {
        pear_fail(c, "invalid UI string or length over 1 MiB");
        return (PearUiText){0};
    }
    return (PearUiText){v->as.text.bytes, v->as.text.size};
}

static PearValue *ui_string(PearContext *c, PearUiText s) {
    if (s.length > UI_MAX_TEXT || (s.length && !s.data))
        return ui_fail(c, "invalid UI host string");
    return pear_string(s.data ? s.data : "", s.length);
}

static double ui_number(PearContext *c, const PearValue *v) {
    double n = pear_as_float(c, v);
    if (!isfinite(n) || (is_number(v) && v->tag != PEAR_FLOAT && compare_float(n, v)))
        pear_fail(c, "UI numbers must be finite and exactly representable");
    return n;
}

static float ui_dimension(PearContext *c, const PearValue *v, double min, double max) {
    double n = ui_number(c, v);
    if (!(n >= min && n <= max)) {
        pear_fail(c, "UI dimension out of range");
        return 0;
    }
    return (float)n;
}

static PearValue *ui_open(PearContext *c, PearValue *const *args) {
    PearUiText title = ui_text(c, args[0]);
    uint64_t width = pear_as_nat(c, args[1]), height = pear_as_nat(c, args[2]);
    int headless = pear_as_bool(c, args[3]);
    if (pear_context_failed(c)) return NULL;
    if (!width || !height || width > 16384 || height > 16384 || width * height > 33554432)
        return error_result(c, "std.ui.UiError", "invalid window dimensions");
    if (pear_ui_abi() != PEAR_UI_ABI) return ui_fail(c, "incompatible std.ui host ABI");
    PearValue *owner = resource_value(c, RESOURCE_UI);
    if (!owner) return NULL;
    UiWindow *w = allocate(c, 1, sizeof(*w));
    if (!w) { pear_drop(c, owner); return NULL; }
    w->owner = c->shared;
    w->host = pear_ui_open(title, (float)width, (float)height, headless);
    if (!w->host) {
        free(w);
        pear_drop(c, owner);
        return ui_error(c, NULL, 1);
    }
    owner->as.resource->state = w;
    return primitive_result(c, 1, owner);
}

static void ui_reindex(UiWindow *w) {
    memset(w->index->slots, 0, (w->index->mask + 1) * sizeof(Slot));
    for (size_t i = 0; i < w->count; ++i) index_add(w->index, w->cells[i].hash, i);
}

static int ui_grow_cells(PearContext *c, UiWindow *w) {
    size_t capacity = w->capacity ? w->capacity * 2 : 16;
    if (capacity > UINT32_MAX || capacity > SIZE_MAX / sizeof(UiCell)) {
        pear_fail(c, "too many UI state entries");
        return 0;
    }
    Index *index = index_new(capacity);
    UiCell *cells = index ? realloc(w->cells, capacity * sizeof(*cells)) : NULL;
    if (!cells) { free(index); pear_fail(c, "out of memory"); return 0; }
    w->capacity = capacity;
    w->cells = cells;
    free(w->index);
    w->index = index;
    ui_reindex(w);
    return 1;
}

// The checker reserves these calls and assigns a single concrete type to each
// state site within its root. The index only accelerates an exact identity match.
static UiCell *ui_cell(PearContext *c, UiWindow *w, UiCellKind kind, uint64_t site, PearValue *key) {
    uint64_t scope = pear_ui_scope(w->host);
    if (!scope) { ui_error(c, w->host, 0); return NULL; }
    uint32_t hash = (uint32_t)(scope * 2654435761u + site * 2246822519u + kind);
    if (key) { hash_available(); hash ^= value_hash(key); }
    Index *index = w->index;
    if (index) {
        size_t i = hash & index->mask;
        while (index->slots[i].position) {
            UiCell *cell = &w->cells[index->slots[i].position - 1];
            if (cell->hash == hash && cell->scope == scope && cell->site == site && cell->kind == kind &&
                (!key || pear_equal(cell->value, key))) return cell;
            i = (i + 1) & index->mask;
        }
    }
    if (w->count == w->capacity && !ui_grow_cells(c, w)) return NULL;
    UiCell *cell = &w->cells[w->count];
    *cell = (UiCell){.scope = scope, .live_scope = scope, .site = site, .hash = hash, .kind = kind};
    if (key) {
        cell->id = ui_fresh(c);
        if (!cell->id || !(cell->value = pear_clone(c, key))) return NULL;
    }
    index_add(w->index, hash, w->count++);
    return cell;
}

static void ui_sweep(PearContext *c, UiWindow *w) {
    size_t kept = 0;
    for (size_t i = 0; i < w->count; ++i) {
        UiCell *cell = &w->cells[i];
        int alive = pear_ui_alive(w->host, cell->live_scope);
        if (alive < 0) ui_error(c, w->host, 0);
        if (!alive) pear_drop(c, cell->value);
        else w->cells[kept++] = *cell;
    }
    if (kept != w->count) {
        w->count = kept;
        ui_reindex(w);
    }
}

static PearValue *ui_pass(PearContext *c, UiWindow *w) {
    int next = pear_ui_pass(w->host);
    if (next < PEAR_UI_DONE || next > PEAR_UI_BUILD) return ui_error(c, w->host, 0);
    if (w->pass == PEAR_UI_BUILD) ui_sweep(c, w);
    w->pass = next;
    w->generation = next ? ui_fresh(c) : 0;
    w->actions = w->fired = w->row_count = w->pending_key = 0;
    w->ran = 0;
    return pear_bool(next != PEAR_UI_DONE);
}

static PearValue *ui_key(PearContext *c, UiWindow *w, uint64_t site, PearValue *key) {
    if (key->tag == PEAR_NAT) return pear_nat(key->as.natural);
    if (key->tag == PEAR_INT) return pear_nat((uint64_t)key->as.integer);
    ui_text(c, key);
    if (pear_context_failed(c)) return NULL;
    UiCell *cell = ui_cell(c, w, UI_KEY, site, key);
    if (!cell) return NULL;
    w->pending_key = (size_t)(cell - w->cells) + 1;
    return pear_nat(cell->id);
}

static PearValue *ui_enter(PearContext *c, UiWindow *w, uint64_t site, uint64_t key) {
    if (pear_ui_push(w->host, site, key) != 1) return ui_error(c, w->host, 0);
    if (w->pending_key) {
        UiCell *cell = &w->cells[w->pending_key - 1];
        w->pending_key = 0;
        if (cell->id != key || cell->site != site) return ui_fail(c, "mismatched UI row key");
        cell->live_scope = pear_ui_scope(w->host);
        if (!cell->live_scope) return ui_error(c, w->host, 0);
    }
    return pear_unit();
}

static int ui_same_type(const PearValue *saved, const PearValue *initial) {
    // Nat literals may initialize Int storage.
    if (saved->tag != initial->tag) {
        if (saved->tag == PEAR_INT && initial->tag == PEAR_NAT) return initial->as.natural <= INT64_MAX;
        if (saved->tag == PEAR_NAT && initial->tag == PEAR_INT) return saved->as.natural <= INT64_MAX;
        return 0;
    }
    if (saved->tag == PEAR_OBJECT) return !strcmp(saved->as.object.name, initial->as.object.name);
    if (saved->tag == PEAR_RESOURCE) return saved->as.resource->kind == initial->as.resource->kind;
    if (saved->tag == PEAR_TUPLE) return saved->as.sequence.count == initial->as.sequence.count;
    return 1;
}

static PearValue *ui_state(PearContext *c, UiWindow *w, PearUiOp op, uint64_t site, PearValue *value) {
    UiCell *cell = ui_cell(c, w, UI_STATE, site, NULL);
    if (!cell) return NULL;
    if (op == PEAR_UI_OP_keep) {
        if (!cell->lent) return ui_fail(c, "UI state was not restored");
        cell->lent = 0;
        cell->value = value;
        return pear_unit();
    }
    if (cell->lent) return ui_fail(c, "UI state already restored");
    cell->lent = 1;
    PearValue *saved = cell->value;
    if (saved) {
        if (!ui_same_type(saved, value)) return ui_fail(c, "UI state type mismatch");
        cell->value = NULL;
        pear_assign_owned(c, value, saved);
    }
    return pear_unit();
}

static int ui_action(PearContext *c, UiWindow *w, uint64_t id) {
    if (w->pass && (id >> 20) == w->generation && (id & (UI_MAX_ACTIONS - 1)) < w->actions) return 1;
    pear_fail(c, "stale or foreign UI action");
    return 0;
}

static PearValue *ui_signal(PearContext *c, PearValue *value) {
    const char *names[] = {"value", "version"};
    PearValue *fields[] = {pear_clone(c, value), pear_nat(ui_fresh(c))};
    if (!fields[0] || !fields[1]) {
        pear_drop(c, fields[0]); pear_drop(c, fields[1]);
        return NULL;
    }
    return pear_object_owned(c, "std.ui.Signal", 2, names, fields, NULL);
}

// A type alias can conceal a Signal from the view expansion. Only its
// immutable version belongs in the cache, never a copy of its payload.
static int ui_cache_matches(PearValue *saved, PearValue *value) {
    if (!saved) return 0;
    PearValue *version = signal_version(value);
    if (version) return pear_equal(saved, version);
    if (value->tag != PEAR_TUPLE) return pear_equal(saved, value);
    if (saved->tag != PEAR_TUPLE || saved->as.sequence.count != value->as.sequence.count) return 0;
    for (size_t i = 0; i < value->as.sequence.count; ++i)
        if (!ui_cache_matches(saved->as.sequence.items[i], value->as.sequence.items[i])) return 0;
    return 1;
}

static PearValue *ui_cache_copy(PearContext *c, PearValue *value) {
    PearValue *version = signal_version(value);
    if (version) return pear_clone(c, version);
    if (value->tag != PEAR_TUPLE) return pear_clone(c, value);
    PearValue *tuple = pear_sequence_owned(c, PEAR_TUPLE, 0, NULL);
    if (!tuple) return NULL;
    for (size_t i = 0; i < value->as.sequence.count; ++i) {
        if (!append_owned(c, tuple, ui_cache_copy(c, value->as.sequence.items[i]))) {
            pear_drop(c, tuple);
            return NULL;
        }
    }
    return tuple;
}

static PearValue *ui_reuse(PearContext *c, UiWindow *w, uint64_t site, PearValue *inputs) {
    if (w->pass == PEAR_UI_UPDATE) return pear_bool(0);
    UiCell *cell = ui_cell(c, w, UI_INPUTS, site, NULL);
    if (!cell) return NULL;
    if (ui_cache_matches(cell->value, inputs)) {
        int result = pear_ui_reuse(w->host);
        if (result < 0) return ui_error(c, w->host, 0);
        return pear_bool(result);
    }
    PearValue *snapshot = ui_cache_copy(c, inputs);
    if (!snapshot) return NULL;
    pear_drop(c, cell->value);
    cell->value = snapshot;
    return pear_bool(0);
}

static PearValue *ui_rows(PearContext *c, UiWindow *w, uint64_t site, PearValue *const *args) {
    uint64_t count = pear_as_nat(c, args[2]);
    double height = ui_number(c, args[3]);
    if (pear_context_failed(c)) return NULL;
    if (count > UINT32_MAX || height < 1 || height > 1000000 || w->row_count >= 128)
        return ui_fail(c, "invalid lazy list range, height or depth");
    if (w->row_count == w->row_capacity) {
        size_t cap = w->row_capacity ? w->row_capacity * 2 : 4;
        UiRows *rows = realloc(w->rows, cap * sizeof(*rows));
        if (!rows) return NULL;
        w->rows = rows;
        w->row_capacity = cap;
    }
    UiRows *r = &w->rows[w->row_count++];
    *r = (UiRows){.scope = pear_ui_scope(w->host), .site = site, .count = count, .height = height};
    if (!r->scope || pear_ui_window(w->host, site, count, height, &r->first, &r->end) != 1)
        return ui_error(c, w->host, 0);
    if (r->first > r->end || r->end > count) return ui_fail(c, "invalid visible row range");
    PearValue *items[] = {pear_nat(r->first), pear_nat(r->end)};
    if (!items[0] || !items[1]) { pear_drop(c, items[0]); pear_drop(c, items[1]); return NULL; }
    return pear_sequence_owned(c, PEAR_TUPLE, 2, items);
}

static PearValue *ui_rgb(PearContext *c, PearValue *const *args) {
    uint64_t color = 2u << 8;
    for (size_t i = 0; i < 4; ++i) {
        uint64_t channel = pear_as_nat(c, args[i]);
        if (channel > 255) return ui_fail(c, "RGB channels must be in 0..255");
        color = (color << 8) | channel;
    }
    return pear_nat(color);
}

static uint64_t ui_color_code(PearContext *c, const PearValue *value) {
    uint64_t code = pear_as_nat(c, value);
    if (code && (code >> 32) != (2u << 8) &&
        (code <= (UINT64_C(1) << 40) || code > (UINT64_C(1) << 40) + 12))
        pear_fail(c, "invalid UI color");
    return code;
}

static PearValue **ui_fields(PearContext *c, const PearValue *v, const char *name, size_t count) {
    if (!require(c, v, PEAR_OBJECT)) return NULL;
    if (v->as.object.count != count || strcmp(v->as.object.name, name) || !v->as.object.fields) {
        pear_fail(c, "invalid UI object");
        return NULL;
    }
    return v->as.object.fields;
}

static uint64_t ui_color(PearContext *c, const PearValue *v) {
    PearValue **f = ui_fields(c, v, "std.ui.Color", 1);
    return f ? ui_color_code(c, f[0]) : 0;
}

static float ui_optional(PearContext *c, const PearValue *v, double max) {
    double number = ui_number(c, v);
    if (number != -1 && (number < 0 || number > max)) {
        pear_fail(c, "invalid UI style value");
        return -1;
    }
    return (float)number;
}

static PearUiLook ui_look(PearContext *c, const PearValue *v) {
    PearValue **f = ui_fields(c, v, "std.ui.Look", 4);
    if (!f) return (PearUiLook){0};
    return (PearUiLook){ui_color(c, f[0]), ui_color(c, f[1]), ui_color(c, f[2]), ui_optional(c, f[3], 1)};
}

static void ui_style_int(PearContext *c, const PearValue *value, uint32_t bit, uint32_t max,
                         PearUiStyle *style, uint32_t *field) {
    int64_t n = pear_as_int(c, value);
    if (n == -1) return;
    if (n < 0 || n > max) { pear_fail(c, "UI style integer out of range"); return; }
    *field = (uint32_t)n;
    style->set |= bit;
}

static void ui_style(PearContext *c, UiWindow *w, PearValue *v, PearUiStyle *s) {
    if (w->style_source && v == w->style_source) { *s = w->style; return; }
    // Constructor parameters become fields in declaration order (stdlib/std/ui.pr).
    PearValue **f = ui_fields(c, v, "std.ui.Style", 26);
    if (!f) return;
    float padding = ui_optional(c, f[0], 1000000);
    float *fields[] = {&s->padding_x, &s->padding_y, &s->gap, &s->width, &s->height, &s->min_width,
                       &s->max_width, &s->min_height, &s->max_height, &s->grow, NULL, NULL, &s->radius,
                       &s->border, &s->shadow, &s->opacity, &s->text_size};
    for (size_t i = 0; i < sizeof(fields) / sizeof(*fields); ++i) {
        if (!fields[i]) continue;
        double max = i == 15 ? 1 : i == 16 ? 512 : 1000000;
        float number = ui_optional(c, f[i + 1], max);
        if (number < 0 && i < 2) number = padding;
        if (number < 0) continue;
        *fields[i] = number;
        s->set |= 1u << i;
    }
    ui_style_int(c, f[11], PEAR_UI_SET_ALIGN, PEAR_UI_ALIGN_BETWEEN, s, &s->align);
    ui_style_int(c, f[12], PEAR_UI_SET_JUSTIFY, PEAR_UI_ALIGN_BETWEEN, s, &s->justify);
    ui_style_int(c, f[18], PEAR_UI_SET_WEIGHT, 1000, s, &s->weight);
    ui_style_int(c, f[19], PEAR_UI_SET_ANIMATE, 60000, s, &s->animate_ms);
    s->background = ui_color(c, f[20]);
    s->color = ui_color(c, f[21]);
    s->border_color = ui_color(c, f[22]);
    s->hover = ui_look(c, f[23]);
    s->press = ui_look(c, f[24]);
    s->focus = ui_look(c, f[25]);
    if (v->frozen && !pear_context_failed(c)) {
        pear_drop(c, w->style_source);
        w->style_source = retain_value(v);
        w->style = *s;
    }
}

static int ui_has_style(const PearUiStyle *s) {
    const PearUiLook *looks[] = {&s->hover, &s->press, &s->focus};
    if (s->set || s->background || s->color || s->border_color) return 1;
    for (size_t i = 0; i < 3; ++i) {
        const PearUiLook *l = looks[i];
        if (l->background || l->color || l->border_color || l->opacity >= 0) return 1;
    }
    return 0;
}

static void ui_layout(PearContext *c, UiWindow *w, PearUiOp op, uint64_t site, PearValue *const *a,
                      PearUiNode *node, PearUiStyle *s) {
    switch (op) {
        case PEAR_UI_OP_column: case PEAR_UI_OP_row: {
            node->kind = op == PEAR_UI_OP_row ? PEAR_UI_ROW : PEAR_UI_COLUMN;
            node->content = pear_as_nat(c, a[4]);
            float gap = ui_optional(c, a[2], 1000000);
            if (gap >= 0) { s->gap = gap; s->set |= PEAR_UI_SET_GAP; }
            break;
        }
        case PEAR_UI_OP_stack:
            node->kind = PEAR_UI_STACK;
            node->content = pear_as_nat(c, a[3]);
            break;
        case PEAR_UI_OP_scroll:
            node->kind = PEAR_UI_SCROLL;
            node->label = ui_text(c, a[2]);
            if (node->label.length) node->role = PEAR_UI_ROLE_GROUP;
            node->content = pear_as_nat(c, a[4]);
            break;
        case PEAR_UI_OP_lazy_column: {
            node->kind = PEAR_UI_LAZY;
            node->role = PEAR_UI_ROLE_LIST;
            node->step = ui_number(c, a[2]);
            node->label = ui_text(c, a[3]);
            node->content = pear_as_nat(c, a[5]);
            if (!w->row_count) { pear_fail(c, "missing lazy list range"); return; }
            UiRows r = w->rows[--w->row_count];
            if (r.scope != pear_ui_scope(w->host) || r.site != site || r.height != node->step)
                pear_fail(c, "mismatched lazy list range");
            node->value = (double)r.count;
            node->minimum = (double)r.first;
            node->maximum = (double)r.end;
            break;
        }
        case PEAR_UI_OP_spacer:
            node->kind = PEAR_UI_COLUMN;
            node->flags = PEAR_UI_DECORATIVE;
            if (!(s->set & PEAR_UI_SET_GROW)) { s->grow = 1; s->set |= PEAR_UI_SET_GROW; }
            break;
        case PEAR_UI_OP_divider:
            node->kind = PEAR_UI_CANVAS;
            node->flags = PEAR_UI_DECORATIVE;
            if (!(s->set & PEAR_UI_SET_HEIGHT)) { s->height = 1; s->set |= PEAR_UI_SET_HEIGHT; }
            if (!s->background) s->background = (UINT64_C(1) << 40) | 10;
            break;
        default: pear_fail(c, "unknown UI layout");
    }
}

static void ui_content(PearContext *c, PearUiOp op, PearValue *const *a, PearUiNode *node, PearUiStyle *s) {
    node->kind = PEAR_UI_TEXT;
    if (op == PEAR_UI_OP_canvas) {
        node->kind = PEAR_UI_CANVAS;
        node->role = PEAR_UI_ROLE_IMAGE;
        if (pear_as_bool(c, a[5])) node->flags = PEAR_UI_DECORATIVE;
        node->label = ui_text(c, a[4]);
        s->width = ui_dimension(c, a[2], 0, 1000000);
        s->height = ui_dimension(c, a[3], 0, 1000000);
        s->set |= PEAR_UI_SET_WIDTH | PEAR_UI_SET_HEIGHT;
    } else if (op == PEAR_UI_OP_progress) {
        node->kind = PEAR_UI_CANVAS;
        node->role = PEAR_UI_ROLE_PROGRESS;
        node->value = ui_number(c, a[2]);
        node->maximum = 1;
        node->label = ui_text(c, a[3]);
    } else {
        node->text = ui_text(c, a[2]);
        node->role = op == PEAR_UI_OP_status ? PEAR_UI_ROLE_STATUS : PEAR_UI_ROLE_TEXT;
        if (op == PEAR_UI_OP_heading) {
            node->role = PEAR_UI_ROLE_HEADING;
            uint64_t level = pear_as_nat(c, a[3]);
            if (!level || level > 6) pear_fail(c, "heading level must be 1 through 6");
            else node->level = (uint32_t)level;
        }
    }
}

static uint64_t ui_control(PearContext *c, UiWindow *w, PearUiOp op, PearValue *const *a, PearUiNode *node) {
    node->flags = PEAR_UI_FOCUS;
    uint64_t action = 0;
    if (op == PEAR_UI_OP_input) {
        node->kind = PEAR_UI_INPUT;
        node->role = PEAR_UI_ROLE_TEXT_INPUT;
        node->text = ui_text(c, a[2]);
        node->label = ui_text(c, a[3]);
        node->hint = ui_text(c, a[4]);
        if (pear_as_bool(c, a[6])) node->flags |= PEAR_UI_PASSWORD;
        if (pear_as_bool(c, a[7])) node->flags |= PEAR_UI_MULTILINE;
        action = pear_as_nat(c, a[8]);
    } else if (op == PEAR_UI_OP_slider) {
        node->kind = PEAR_UI_CANVAS;
        node->role = PEAR_UI_ROLE_SLIDER;
        node->flags |= PEAR_UI_DRAG;
        node->value = ui_number(c, a[2]);
        node->label = ui_text(c, a[3]);
        node->minimum = ui_number(c, a[4]);
        node->maximum = ui_number(c, a[5]);
        node->step = ui_number(c, a[6]);
    } else {
        node->kind = PEAR_UI_TEXT;
        node->flags |= PEAR_UI_CLICK;
        if (op == PEAR_UI_OP_button) {
            node->role = PEAR_UI_ROLE_BUTTON;
            node->text = ui_text(c, a[2]);
            node->label = ui_text(c, a[6]);
            action = pear_as_nat(c, a[3]);
            if (pear_as_bool(c, a[5])) node->flags |= PEAR_UI_DISABLED;
        } else {
            node->role = op == PEAR_UI_OP_checkbox ? PEAR_UI_ROLE_CHECKBOX : PEAR_UI_ROLE_SWITCH;
            node->text = ui_text(c, a[3]);
            if (pear_as_bool(c, a[2])) node->flags |= PEAR_UI_CHECKED;
        }
    }
    if (action) ui_action(c, w, action);
    return action;
}

static PearValue *ui_event(PearContext *c, UiWindow *w, uint64_t id, const PearUiNode *node,
                           PearValue *value, uint64_t action) {
    PearUiEvent e = {0};
    int result = pear_ui_event(w->host, id, &e);
    if (result < 0) return ui_error(c, w->host, 0);
    if (!result || (node->flags & PEAR_UI_DISABLED)) return pear_unit();
    if ((node->role == PEAR_UI_ROLE_BUTTON && e.kind == PEAR_UI_CLICKED) ||
        (node->role == PEAR_UI_ROLE_TEXT_INPUT && e.kind == PEAR_UI_SUBMITTED)) {
        w->fired = action;
    } else {
        PearValue *replacement = NULL;
        if (node->role == PEAR_UI_ROLE_TEXT_INPUT && e.kind == PEAR_UI_CHANGED_TEXT)
            replacement = ui_string(c, e.text);
        else if ((node->role == PEAR_UI_ROLE_CHECKBOX || node->role == PEAR_UI_ROLE_SWITCH) &&
                 e.kind == PEAR_UI_CLICKED)
            replacement = pear_bool(!(node->flags & PEAR_UI_CHECKED));
        else if (node->role == PEAR_UI_ROLE_SLIDER && e.kind == PEAR_UI_CHANGED_VALUE &&
                 isfinite(e.value) && e.value >= node->minimum && e.value <= node->maximum)
            replacement = pear_float(e.value);
        else return ui_fail(c, "invalid UI event for control");
        if (!replacement) return NULL;
        pear_assign_owned(c, value, replacement);
    }
    w->ran = 1;
    return pear_unit();
}

static PearValue *ui_widget(PearContext *c, UiWindow *w, PearUiOp op, uint64_t site, PearValue *const *a) {
    static const unsigned style_at[] = {
        [PEAR_UI_OP_column] = 3, [PEAR_UI_OP_row] = 3, [PEAR_UI_OP_stack] = 2, [PEAR_UI_OP_scroll] = 3,
        [PEAR_UI_OP_lazy_column] = 4, [PEAR_UI_OP_spacer] = 2, [PEAR_UI_OP_divider] = 2,
        [PEAR_UI_OP_text] = 3, [PEAR_UI_OP_heading] = 4, [PEAR_UI_OP_status] = 3, [PEAR_UI_OP_progress] = 4,
        [PEAR_UI_OP_button] = 4, [PEAR_UI_OP_input] = 5, [PEAR_UI_OP_checkbox] = 4,
        [PEAR_UI_OP_switch_control] = 4, [PEAR_UI_OP_slider] = 7, [PEAR_UI_OP_canvas] = 6
    };
    PearUiStyle style = {0};
    PearUiNode node = {0};
    uint64_t action = 0;
    ui_style(c, w, a[style_at[op]], &style);
    if (op <= PEAR_UI_OP_divider) ui_layout(c, w, op, site, a, &node, &style);
    else if (op <= PEAR_UI_OP_progress || op == PEAR_UI_OP_canvas) ui_content(c, op, a, &node, &style);
    else action = ui_control(c, w, op, a, &node);
    if (pear_context_failed(c)) return NULL;
    if (ui_has_style(&style)) node.style = &style;
    uint64_t id = pear_ui_node(w->host, site, &node);
    if (!id) return ui_error(c, w->host, 0);
    if (op == PEAR_UI_OP_canvas) {
        if (w->pass != PEAR_UI_BUILD) return pear_nat(0);
        if (w->owner->painter) return ui_fail(c, "nested UI drawing is not supported");
        w->owner->painter = w;
        w->canvas = id;
        w->painter = ui_fresh(c);
        w->paints = w->bytes = 0;
        return pear_nat(w->painter);
    }
    if (w->pass == PEAR_UI_UPDATE && op >= PEAR_UI_OP_button)
        return ui_event(c, w, id, &node, a[2], action);
    return pear_unit();
}

static const char *const ui_roles[] = {
    "none", "group", "text", "heading", "button", "checkbox", "switch", "text_input",
    "slider", "list", "list_item", "image", "link", "progress", "status", "alert"
};

static PearValue *ui_record(PearContext *c, const char *type, size_t count,
                            const char **names, PearValue **fields) {
    for (size_t i = 0; i < count; ++i) {
        if (fields[i]) continue;
        for (size_t j = 0; j < count; ++j) pear_drop(c, fields[j]);
        return NULL;
    }
    return pear_object_owned(c, type, count, names, fields, NULL);
}

static PearValue *ui_accessible(PearContext *c, const PearUiAccessible *item) {
    const char *names[] = {"id", "depth", "role", "flags", "level", "focused", "name", "description",
                           "value", "x", "y", "width", "height"};
    const char *role = ui_roles[item->role];
    PearValue *fields[] = {
        pear_nat(item->id), pear_nat(item->depth), pear_string(role, strlen(role)), pear_nat(item->flags),
        pear_nat(item->level), pear_bool(item->focused), ui_string(c, item->name),
        ui_string(c, item->description), ui_string(c, item->value), pear_float(item->x),
        pear_float(item->y), pear_float(item->w), pear_float(item->h)
    };
    return ui_record(c, "std.ui.Accessible", 13, names, fields);
}

static PearValue *ui_issue(PearContext *c, const PearUiIssue *issue) {
    const char *names[] = {"id", "code", "message", "name"};
    PearValue *fields[] = {pear_nat(issue->id), ui_string(c, issue->code),
                           ui_string(c, issue->message), ui_string(c, issue->name)};
    return ui_record(c, "std.ui.Issue", 4, names, fields);
}

static int ui_matches(PearUiText a, PearUiText b) {
    return a.length == b.length && (!a.length || (a.data && b.data && !memcmp(a.data, b.data, a.length)));
}

static PearValue *ui_snapshot(PearContext *c, UiWindow *w, PearUiOp op, PearValue *const *a) {
    PearUiText role = {0}, name = {0};
    if (op == PEAR_UI_OP_find) {
        role = ui_text(c, a[1]);
        name = ui_text(c, a[2]);
        if (pear_context_failed(c)) return NULL;
    }
    const PearUiAccessible *nodes = NULL;
    const PearUiIssue *issues = NULL;
    size_t count = 0;
    int audit = op == PEAR_UI_OP_audit;
    int ok = audit ? pear_ui_audit(w->host, &issues, &count) : pear_ui_accessible(w->host, &nodes, &count);
    if (ok != 1) return ui_error(c, w->host, 0);
    if (count > 65536u * (audit ? 8u : 1u) || (count && (audit ? !issues : !nodes)))
        return ui_fail(c, "invalid UI snapshot");
    PearValue *list = NULL;
    if (op != PEAR_UI_OP_find && !(list = pear_sequence_owned(c, PEAR_LIST, 0, NULL))) return NULL;
    for (size_t i = 0; i < count; ++i) {
        if (audit) {
            if (!append_owned(c, list, ui_issue(c, &issues[i]))) break;
            continue;
        }
        const PearUiAccessible *item = &nodes[i];
        if (!item->id || item->role > PEAR_UI_ROLE_ALERT || item->flags > 255 ||
            item->focused > 1 || item->level > 6 || !isfinite(item->x) || !isfinite(item->y) ||
            !isfinite(item->w) || !isfinite(item->h) || item->w < 0 || item->h < 0) {
            pear_fail(c, "invalid UI accessibility node");
            break;
        }
        if (op == PEAR_UI_OP_find) {
            const char *r = ui_roles[item->role];
            if (ui_matches(role, (PearUiText){r, strlen(r)}) && ui_matches(name, item->name))
                return pear_nat(item->id);
        } else if (!append_owned(c, list, ui_accessible(c, item))) break;
    }
    return list ? list : pear_nat(0);
}

static PearValue *ui_send(PearContext *c, UiWindow *w, PearUiOp op, PearValue *const *a) {
    PearUiText text = {0};
    uint64_t node = 0;
    PearUiSendKind kind = PEAR_UI_SEND_CLICK;
    if (op == PEAR_UI_OP_press_key) {
        kind = PEAR_UI_SEND_KEY;
        text = ui_text(c, a[1]);
    } else {
        node = pear_as_nat(c, a[1]);
        if (op == PEAR_UI_OP_type_text) {
            kind = PEAR_UI_SEND_TEXT;
            text = ui_text(c, a[2]);
        }
    }
    if (pear_context_failed(c)) return NULL;
    return ui_command(c, w, pear_ui_send(w->host, kind, node, text, 0, 0));
}

static PearValue *ui_paint(PearContext *c, PearUiOp op, PearValue *const *a) {
    UiWindow *w = c->shared->painter;
    uint64_t id = pear_as_nat(c, a[0]);
    if (!w || !id || w->painter != id || w->pass != PEAR_UI_BUILD)
        return ui_fail(c, "stale or foreign UI painter");
    if (w->paints >= UI_MAX_PAINT) return ui_fail(c, "too many Canvas commands");
    int offset = op == PEAR_UI_OP_gpu_draw || op == PEAR_UI_OP_paint_vector;
    PearUiPaint p = {.x = ui_dimension(c, a[1 + offset], -1000000, 1000000),
                     .y = ui_dimension(c, a[2 + offset], -1000000, 1000000)};
    PearUiText text = {0};
    if (op == PEAR_UI_OP_paint_vector) {
        uint64_t kind = pear_as_nat(c, a[1]);
        if (kind < PEAR_UI_BEGIN_PATH || kind > PEAR_UI_GRADIENT_END || kind == PEAR_UI_IMAGE)
            return ui_fail(c, "invalid Canvas vector command");
        p.kind = (PearUiPaintKind)kind;
        p.w = ui_dimension(c, a[4], -1000000, 1000000);
        p.h = ui_dimension(c, a[5], -1000000, 1000000);
        p.radius = ui_dimension(c, a[6], -1000000, 1000000);
        p.stroke = ui_dimension(c, a[7], -1000000, 1000000);
        p.color = ui_color_code(c, a[8]);
    } else if (op == PEAR_UI_OP_paint_image) {
        p.kind = PEAR_UI_IMAGE;
        p.w = ui_dimension(c, a[3], 0, 1000000);
        p.h = ui_dimension(c, a[4], 0, 1000000);
        p.radius = ui_dimension(c, a[5], 1, UI_MAX_TEXT / 4);
        p.stroke = ui_dimension(c, a[6], 1, UI_MAX_TEXT / 4);
        if (!require(c, a[7], PEAR_BYTES)) return NULL;
        text = (PearUiText){a[7]->as.text.bytes, a[7]->as.text.size};
    } else if (op == PEAR_UI_OP_gpu_draw) {
        uint64_t kind = pear_as_nat(c, a[1]);
        if (kind < PEAR_UI_GPU_VERTEX || kind > PEAR_UI_GPU_NATIVE) return ui_fail(c, "invalid GPU command");
        p.kind = (PearUiPaintKind)kind;
        p.w = ui_dimension(c, a[4], -1000000, 1000000);
        p.h = ui_dimension(c, a[5], -1000000, 1000000);
        text = ui_text(c, a[6]);
    } else if (op == PEAR_UI_OP_paint_text) {
        p.kind = PEAR_UI_PAINT_TEXT;
        text = ui_text(c, a[3]);
        p.color = ui_color_code(c, a[4]);
        p.size = ui_dimension(c, a[5], 1, 512);
    } else if (op == PEAR_UI_OP_circle) {
        p.kind = PEAR_UI_PAINT_CIRCLE;
        p.radius = ui_dimension(c, a[3], 0, 1000000);
        p.color = ui_color_code(c, a[4]);
        p.stroke = ui_dimension(c, a[5], 0, 1000000);
    } else {
        int rect = op == PEAR_UI_OP_rect;
        p.kind = rect ? PEAR_UI_PAINT_RECT : PEAR_UI_PAINT_LINE;
        double min = rect ? 0 : -1000000;
        p.w = ui_dimension(c, a[3], min, 1000000);
        p.h = ui_dimension(c, a[4], min, 1000000);
        p.color = ui_color_code(c, a[5]);
        if (rect) p.radius = ui_dimension(c, a[6], 0, 1000000);
        p.stroke = ui_dimension(c, a[rect ? 7 : 6], 0, 1000000);
    }
    if (pear_context_failed(c)) return NULL;
    if (!p.color && p.kind <= PEAR_UI_PAINT_TEXT) return ui_fail(c, "Canvas needs a color");
    if (w->paints == w->paint_capacity) {
        size_t cap = w->paint_capacity ? w->paint_capacity * 2 : 16;
        PearUiPaint *items = realloc(w->paint, cap * sizeof(*items));
        if (!items) return NULL;
        w->paint = items;
        w->paint_capacity = cap;
    }
    if (text.length > UI_MAX_TEXT - w->bytes) return ui_fail(c, "Canvas exceeds 1 MiB of text");
    if (text.length) {
        if (w->bytes + text.length > w->text_capacity) {
            size_t cap = (w->bytes + text.length) * 2;
            char *bytes = realloc(w->text, cap);
            if (!bytes) return NULL;
            w->text = bytes;
            w->text_capacity = cap;
        }
        memcpy(w->text + w->bytes, text.data, text.length);
        w->bytes += text.length;
        p.text.length = text.length;
    }
    w->paint[w->paints++] = p;
    return pear_unit();
}

static PearValue *ui_end_canvas(PearContext *c, UiWindow *w, uint64_t id) {
    if (!id || w->painter != id || c->shared->painter != w)
        return ui_fail(c, "stale or foreign UI painter");
    size_t offset = 0;
    // Assign pointers only now: appending text can move the buffer.
    for (size_t i = 0; i < w->paints; ++i) {
        PearUiText *text = &w->paint[i].text;
        if (text->length) text->data = w->text + offset;
        offset += text->length;
    }
    c->shared->painter = NULL;
    w->painter = 0;
    return ui_command(c, w, pear_ui_paint(w->host, w->canvas, w->paint, w->paints));
}

static PearValue *ui_build(PearContext *c, UiWindow *w, PearUiOp op, PearValue *const *a, int *taken) {
    if (!w->pass) return ui_fail(c, "no active UI pass");
    if (op == PEAR_UI_OP_leave) return ui_command(c, w, pear_ui_pop(w->host));
    if (op == PEAR_UI_OP_end_slot) return ui_command(c, w, pear_ui_end_slot(w->host));
    if (op == PEAR_UI_OP_end_row) {
        int single = pear_ui_end_row(w->host);
        return single < 0 ? ui_error(c, w->host, 0) : pear_bool(single);
    }
    if (op == PEAR_UI_OP_ran) return pear_bool(w->ran);
    uint64_t site = pear_as_nat(c, a[1]);
    if (pear_context_failed(c)) return NULL;
    if (op >= PEAR_UI_OP_column && op <= PEAR_UI_OP_canvas) return ui_widget(c, w, op, site, a);
    switch (op) {
        case PEAR_UI_OP_enter: {
            uint64_t key = pear_as_nat(c, a[2]);
            if (pear_context_failed(c)) return NULL;
            return ui_enter(c, w, site, key);
        }
        case PEAR_UI_OP_slot: {
            uint64_t id = pear_ui_slot(w->host, site);
            if (!id) return ui_error(c, w->host, 0);
            return pear_nat(id);
        }
        case PEAR_UI_OP_place: return ui_command(c, w, pear_ui_place(w->host, site));
        case PEAR_UI_OP_action:
            if (w->actions == UI_MAX_ACTIONS) return ui_fail(c, "too many UI actions");
            return pear_nat((w->generation << 20) | w->actions++);
        case PEAR_UI_OP_fired:
            if (!ui_action(c, w, site)) return NULL;
            return pear_bool(w->fired == site);
        case PEAR_UI_OP_fire:
            if (!ui_action(c, w, site)) return NULL;
            if (!w->ran || w->pass != PEAR_UI_UPDATE) return ui_fail(c, "UI action outside an update");
            w->fired = site;
            return pear_unit();
        case PEAR_UI_OP_keep: case PEAR_UI_OP_restore: {
            PearValue *result = ui_state(c, w, op, site, a[2]);
            *taken = op == PEAR_UI_OP_keep && !pear_context_failed(c);
            return result;
        }
        case PEAR_UI_OP_reuse: return ui_reuse(c, w, site, a[2]);
        case PEAR_UI_OP_key: return ui_key(c, w, site, a[2]);
        case PEAR_UI_OP_rows: return ui_rows(c, w, site, a);
        case PEAR_UI_OP_end_canvas: return ui_end_canvas(c, w, site);
        default: return ui_fail(c, "unknown UI operation");
    }
}

static PearValue *ui_dispatch(PearContext *c, PearUiOp op, PearValue *const *a, int *taken) {
    if (op == PEAR_UI_OP_open) return ui_open(c, a);
    if (op == PEAR_UI_OP_root_required) return ui_fail(c, "supply a view block to ui.run, ui.draw or ui.test");
    if (op == PEAR_UI_OP_rgb) return ui_rgb(c, a);
    if (op == PEAR_UI_OP_signal) return ui_signal(c, a[0]);
    if (op == PEAR_UI_OP_read_signal) return pear_clone(c, a[0]);
    if (op == PEAR_UI_OP_gpu_draw || op == PEAR_UI_OP_paint_vector || op == PEAR_UI_OP_paint_image)
        return ui_paint(c, op, a);
    if (op >= PEAR_UI_OP_rect && op <= PEAR_UI_OP_paint_text) return ui_paint(c, op, a);
    Resource *r = get_resource(c, a[0], RESOURCE_UI);
    if (!r) return NULL;
    UiWindow *w = r->state;
    // next(false) already released the native window. Accept the matching
    // close emitted by ui.run, but reject every subsequent operation.
    if (!w && op == PEAR_UI_OP_close && r->position) {
        r->position = 0;
        return pear_unit();
    }
    if (!w) return ui_fail(c, "UI window already closed");
    if (w->owner != c->shared) return ui_fail(c, "foreign UI window");
    if (c->shared->painter && op != PEAR_UI_OP_end_canvas)
        return ui_fail(c, "finish the Canvas before using a window");
    switch (op) {
        case PEAR_UI_OP_close: ui_release(c, r); return pear_unit();
        case PEAR_UI_OP_next: {
            int next = pear_ui_next(w->host);
            if (next < 0) return ui_error(c, w->host, 1);
            if (!next) {
                ui_release(c, r);
                r->position = 1;
            }
            return primitive_result(c, 1, pear_bool(next));
        }
        case PEAR_UI_OP_pass: return ui_pass(c, w);
        case PEAR_UI_OP_tree: case PEAR_UI_OP_audit: case PEAR_UI_OP_find:
            return ui_snapshot(c, w, op, a);
        case PEAR_UI_OP_click: case PEAR_UI_OP_type_text: case PEAR_UI_OP_press_key:
            return ui_send(c, w, op, a);
        case PEAR_UI_OP_screenshot: {
            PearUiText path = ui_text(c, a[1]);
            if (pear_context_failed(c)) return NULL;
            if (pear_ui_screenshot(w->host, path) != 1) return ui_error(c, w->host, 1);
            return primitive_result(c, 1, pear_unit());
        }
        default: return ui_build(c, w, op, a, taken);
    }
}

PearValue *pear_ui_op(PearContext *c, PearUiOp op, size_t count, PearValue *const *args) {
#define UI_ARITY(name,n) [PEAR_UI_OP_##name] = n,
    static const unsigned arities[] = {PEAR_UI_OPS(UI_ARITY)};
#undef UI_ARITY
    if ((unsigned)op >= PEAR_UI_OP_COUNT) return ui_fail(c, "unknown UI operation");
    if (!arity(c, count, arities[op]) || (count && !args)) return ui_fail(c, "invalid UI arguments");
    for (size_t i = 0; i < count; ++i) if (!args[i]) pear_fail(c, "missing UI argument");
    int taken = 0;
    PearValue *out = NULL;
    if (!c->primary || !pthread_equal(pthread_self(), c->shared->main_thread))
        pear_fail(c, "UI operations require the main task and thread");
    else if (c->shared->ui_busy) pear_fail(c, "reentrant UI operation");
    else if (pear_ready(c)) {
        c->shared->ui_busy = 1;
        out = ui_dispatch(c, op, args, &taken);
        c->shared->ui_busy = 0;
    }
    if (op == PEAR_UI_OP_keep && !taken) pear_drop(c, args[2]);
    return primitive_value(c, out);
}

PearValue *pear_ui_args(PearContext *c, PearUiOp op, size_t count, const PearUiArg *args) {
    PearValue values[9], *refs[9];
    if (!args || count > 9 || op == PEAR_UI_OP_keep) return ui_fail(c, "invalid UI argument list");
    for (size_t i = 0; i < count; ++i) {
        refs[i] = args[i].value;
        if (refs[i]) continue;
        if (!is_scalar(args[i].scalar.tag)) return ui_fail(c, "invalid UI scalar");
        refs[i] = &values[i];
        scalar_fill(refs[i], args[i].scalar);
        refs[i]->frozen = 1;
    }
    return pear_ui_op(c, op, count, refs);
}
