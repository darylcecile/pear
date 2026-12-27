/* Included by pear_runtime.c. Only scalar pages can cross an ownership boundary.
   Each linear handle has its own directory, including for unaligned slices. */
enum { PACKED_PAGE = 256 };
typedef union PackedNumber { int64_t integer; uint64_t natural; } PackedNumber;
typedef struct PackedPage {
    atomic_size_t references;
    PackedNumber items[PACKED_PAGE];
} PackedPage;
typedef struct Packed {
    size_t offset, length, count, capacity;
    PackedPage **pages;
} Packed;

static void packed_drop(void *state) {
    Packed *p = state;
    if (!p) return;
    for (size_t i = 0; i < p->count; ++i)
        if (release(&p->pages[i]->references)) free(p->pages[i]);
    free(p->pages);
    free(p);
}

static PearValue *packed_new(PearContext *c, enum ResourceKind kind) {
    PearValue *v = resource_value(c, kind);
    if (!v) return NULL;
    v->as.resource->state = allocate(c, 1, sizeof(Packed));
    if (!v->as.resource->state) { pear_drop(c, v); return NULL; }
    return v;
}

static PearValue *packed_slice(PearContext *c, const Packed *src, enum ResourceKind kind,
                               size_t begin, size_t length) {
    PearValue *v = packed_new(c, kind);
    if (!v || !length) return v;
    Packed *p = v->as.resource->state;
    size_t first = src->offset + begin;
    p->offset = first % PACKED_PAGE;
    p->length = length;
    p->capacity = (p->offset + length - 1) / PACKED_PAGE + 1;
    p->pages = allocate(c, p->capacity, sizeof(*p->pages));
    if (!p->pages) { pear_drop(c, v); return NULL; }
    for (size_t i = 0; i < p->capacity; ++i) {
        PackedPage *page = src->pages[first / PACKED_PAGE + i];
        atomic_fetch_add_explicit(&page->references, 1, memory_order_relaxed);
        p->pages[p->count++] = page;
    }
    return v;
}

static int packed_write(PearContext *c, Packed *p, size_t index, PackedNumber value) {
    size_t at = p->offset + index, slot = at / PACKED_PAGE;
    if (at == SIZE_MAX) { pear_fail(c, "packed collection too large"); return 0; }
    if (slot == p->count) {
        if (slot == p->capacity) {
            size_t capacity = slot ? slot * 2 : 1;
            PackedPage **pages = realloc(p->pages, capacity * sizeof(*pages));
            if (!pages) { pear_fail(c, "out of memory"); return 0; }
            p->pages = pages; p->capacity = capacity;
        }
        PackedPage *page = allocate(c, 1, sizeof(*page));
        if (!page) return 0;
        atomic_init(&page->references, 1);
        p->pages[p->count++] = page;
    } else if (atomic_load_explicit(&p->pages[slot]->references, memory_order_acquire) != 1) {
        PackedPage *old = p->pages[slot], *page = allocate(c, 1, sizeof(*page));
        if (!page) return 0;
        atomic_init(&page->references, 1);
        memcpy(page->items, old->items, sizeof(page->items));
        p->pages[slot] = page;
        if (release(&old->references)) free(old);
    }
    p->pages[slot]->items[at % PACKED_PAGE] = value;
    if (index == p->length) ++p->length;
    return 1;
}

static PearValue *packed_get(PearContext *c, int natural, PearValue *const *args) {
    Resource *r = get_resource(c, args[0], natural ? RESOURCE_PACKED_NATS : RESOURCE_PACKED_INTS);
    if (!r) return NULL;
    const Packed *p = r->state;
    uint64_t index = pear_as_nat(c, args[1]);
    if (pear_context_failed(c)) return NULL;
    if (index >= p->length) return primitive_data_error(c, "packed index out of bounds");
    size_t at = p->offset + (size_t)index;
    PackedNumber n = p->pages[at / PACKED_PAGE]->items[at % PACKED_PAGE];
    return primitive_result(c, 1, natural ? pear_nat(n.natural) : pear_int(n.integer));
}

static PearValue *packed_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    int natural = !strncmp(op, "nats", 4);
    if (!natural && strncmp(op, "ints", 4)) { pear_fail(c, "unknown packed type"); return NULL; }
    enum ResourceKind kind = natural ? RESOURCE_PACKED_NATS : RESOURCE_PACKED_INTS;
    op += 4;
    if (!*op) return arity(c, count, 0) ? packed_new(c, kind) : NULL;
    if (!strcmp(op, "_get"))
        return pear_data_op(c, natural ? PEAR_DATA_PACKED_NAT : PEAR_DATA_PACKED_INT, count, args);
    int size = !strcmp(op, "_size"), slice = !strcmp(op, "_slice");
    int push = !strcmp(op, "_push"), set = !strcmp(op, "_set");
    if (!size && !slice && !push && !set) { pear_fail(c, "unknown packed operation"); return NULL; }
    if (!arity(c, count, size ? 1 : push ? 2 : 3)) return NULL;
    Resource *r = get_resource(c, args[0], kind);
    if (!r) return NULL;
    Packed *p = r->state;
    if (size) return primitive_value(c, pear_nat(p->length));
    uint64_t index = push ? p->length : pear_as_nat(c, args[1]);
    if (pear_context_failed(c)) return NULL;
    if (slice) {
        uint64_t length = pear_as_nat(c, args[2]);
        if (pear_context_failed(c)) return NULL;
        if (index > p->length || length > p->length - index)
            return primitive_data_error(c, "packed slice out of bounds");
        return primitive_result(c, 1, packed_slice(c, p, kind, (size_t)index, (size_t)length));
    }
    if (!push && index >= p->length) return primitive_data_error(c, "packed index out of bounds");
    if (!mutable(c, args[0])) return NULL;
    PackedNumber n;
    if (natural) n.natural = pear_as_nat(c, args[count - 1]);
    else n.integer = pear_as_int(c, args[count - 1]);
    if (pear_context_failed(c) || !packed_write(c, p, (size_t)index, n)) return NULL;
    return push ? primitive_value(c, pear_unit()) : primitive_result(c, 1, pear_unit());
}
